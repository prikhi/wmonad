//! `mutate-configs`: a mutation run over the lint settings. It turns off
//! one ban or deny at a time and confirms `checks/test-checks` goes red. A
//! setting whose mutant survives is one no table case depends on, so the
//! case that would catch its loss is missing.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use regex::Regex;
use saphyr_parser::{Event, Marker, Parser, ScanError};
use serde_json::Value;
use thiserror::Error;

use crate::files::{self, ReadError};
use crate::regexes::pattern;
use check_engine::{Place, Program, Refusal, Runner};

/// Settings outside `checks/` that the table tests read from the root.
const ROOT_FILES: [&str; 5] = [
    "Cargo.toml",
    "clippy.toml",
    ".hlint.yaml",
    "deny.toml",
    ".jscpd.json",
];
/// What else a change must touch, besides [`ROOT_FILES`], for the table
/// tests and the mutants to run: `checks/`, the code that makes the
/// mutants, the Nix code that builds them and the toolchain. A path that
/// ends in `/` is a folder.
const OTHER_TRIGGERS: [&str; 6] = [
    "checks/",
    "crates/xtask/src/checks/mutate_configs.rs",
    "flake.nix",
    "nix/",
    "flake.lock",
    "rust-toolchain.toml",
];
/// The edits made to `deny.toml`, each one a mutant.
const DENY_EDITS: [(&str, &str); 4] = [
    ("exclude-dev = true", "exclude-dev = false"),
    (", wrappers = [\"wmonad-comp\"]", ""),
    (", wrappers = [\"wmonad-compositor\"]", ""),
    ("  \"MIT\",               # Expat\n", ""),
];
/// Clippy's groups that warn, each turned off by a mutant of its own: the
/// deny pattern does not find them.
const WARN_GROUPS: [&str; 2] = ["pedantic", "nursery"];
static CARGO_DENY: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?m)^(\w+) = "deny"$"#));
static CLIPPY_ON: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^([\w-]+) = true$"));

/// One changed setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mutant {
    /// What it changes, in words.
    pub(crate) name: String,
    /// The settings file, from the root.
    pub(crate) file: PathBuf,
    /// The file's changed text.
    pub(crate) text: String,
}

/// A mutant the table tests did not catch.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Survived(pub(crate) String);

impl From<Survived> for Refusal {
    fn from(Survived(setting): Survived) -> Self {
        Self::new(
            Place::Nowhere,
            format!("the table tests pass with this setting changed: {setting}."),
            "Add a case to checks/test-checks that this setting decides.",
        )
    }
}

/// Why `mutate-configs` could not run.
#[derive(Debug, Error)]
pub(crate) enum MutateError {
    /// A settings file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// A `deny.toml` edit no longer matches exactly once.
    #[error("deny.toml no longer holds {0:?} exactly once; update the mutants")]
    Stale(&'static str),
    /// A clippy group no longer warns in one line of `Cargo.toml`.
    #[error("Cargo.toml no longer sets {0} to warn in one line; update the mutants")]
    StaleGroup(&'static str),
    /// The scratch copy could not be made, or bash could not run.
    #[error("could not run the table tests: {0}")]
    Run(io::Error),
    /// The table tests fail with no mutant, so every mutant would look
    /// killed.
    #[error("checks/test-checks fails before any mutation; fix it first")]
    Baseline,
    /// A YAML settings file is not YAML.
    #[error("{file} is not YAML: {source}")]
    Yaml {
        /// The file, from the root.
        file: String,
        /// What the parser refused.
        source: ScanError,
    },
    /// A JSON settings file is not JSON.
    #[error("{file} is not JSON: {source}")]
    Json {
        /// The file, from the root.
        file: String,
        /// What the parser refused.
        source: serde_json::Error,
    },
    /// Two entries of a YAML settings file share a line, so neither can
    /// be dropped alone.
    #[error("{file}:{line}: an entry shares its line with another; put each on its own line")]
    SharedLine {
        /// The file, from the root.
        file: String,
        /// The line, from 1, where the second entry starts.
        line: usize,
    },
    /// A worker running mutants panicked, so some mutants have no result.
    #[error("a worker running mutants panicked, so the run is incomplete")]
    Panicked,
}

/// Whether the branch checked out in `dir`, with its uncommitted and
/// untracked files, changes anything the lint settings' tests and mutants
/// depend on since it left `base`: a file of [`ROOT_FILES`] or of
/// [`OTHER_TRIGGERS`]. `just check-fast` and CI's pull request runs ask
/// this before they run them.
///
/// # Errors
///
/// Fails when git cannot find where the branch left `base` or list the
/// changes.
pub(crate) fn settings_changed(dir: &Path, base: &str) -> Result<bool, files::ChangedError> {
    let changed = files::changed_since(dir, base)?;
    Ok(changed.iter().any(|path| {
        ROOT_FILES.iter().chain(&OTHER_TRIGGERS).any(|trigger| {
            if trigger.ends_with('/') {
                path.starts_with(trigger)
            } else {
                path == trigger
            }
        })
    }))
}

/// The settings written as YAML lists under `root`: `.hlint.yaml`, then
/// every `checks/ast-grep-*.yaml` and `checks/hlint-*.yaml`, sorted, as
/// paths from `root`.
fn yaml_files(root: &Path) -> Result<Vec<String>, ReadError> {
    let mut scoped: Vec<String> = files::entries(&root.join("checks"))?
        .into_iter()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            let path = Path::new(name);
            (name.starts_with("hlint-") || name.starts_with("ast-grep-"))
                && path.extension().is_some_and(|ext| ext == "yaml")
        })
        .map(|name| format!("checks/{name}"))
        .collect();
    scoped.sort();
    let mut found = vec![".hlint.yaml".to_owned()];
    found.append(&mut scoped);
    Ok(found)
}

/// The lines, counted from 0, of each entry of a YAML settings file: a
/// ban, a module fence or a hint of hlint's, or a condition of an
/// ast-grep rule. An entry is a mapping that is an item of a list and
/// holds no such item itself, so a hint (`- warn: {..}`) is one entry and
/// `- functions:` is the list of its bans. Each entry must sit on lines of
/// its own.
fn entries(file: &str, text: &str) -> Result<Vec<Range<usize>>, MutateError> {
    /// An open list, or an open mapping with where it starts, where the
    /// last thing in it ends, whether it is a list's item, and whether it
    /// holds an entry.
    enum Open {
        List,
        Map {
            start: Marker,
            last: Marker,
            item: bool,
            holds: bool,
        },
    }
    let yaml = |source| MutateError::Yaml {
        file: file.to_owned(),
        source,
    };
    let mut open: Vec<Open> = Vec::new();
    let mut found: Vec<Range<usize>> = Vec::new();
    for event in Parser::new_from_str(text) {
        let (event, span) = event.map_err(yaml)?;
        // A block list or mapping ends with an empty span at the next
        // token, which may sit on a later entry's line: only text that is
        // there moves an entry's end.
        if !span.is_empty() {
            for node in &mut open {
                if let Open::Map { last, .. } = node {
                    *last = span.end;
                }
            }
        }
        match event {
            Event::SequenceStart(..) => open.push(Open::List),
            Event::MappingStart(..) => {
                let item = matches!(open.last(), Some(Open::List));
                open.push(Open::Map {
                    start: span.start,
                    last: span.end,
                    item,
                    holds: false,
                });
            }
            Event::SequenceEnd => {
                open.pop();
            }
            Event::MappingEnd => {
                let Some(Open::Map {
                    start,
                    last,
                    item,
                    holds,
                }) = open.pop()
                else {
                    continue;
                };
                if item && !holds {
                    // Markers count lines from 1, and an end at a line's
                    // first column belongs to the line before.
                    let end = if last.col() == 0 {
                        last.line() - 1
                    } else {
                        last.line()
                    };
                    let lines = start.line() - 1..end;
                    if found.last().is_some_and(|before| before.end > lines.start) {
                        return Err(MutateError::SharedLine {
                            file: file.to_owned(),
                            line: start.line(),
                        });
                    }
                    found.push(lines);
                }
                if item || holds {
                    let parent = open.iter_mut().rev().find_map(|node| match node {
                        Open::Map { holds: above, .. } => Some(above),
                        Open::List => None,
                    });
                    if let Some(parent) = parent {
                        *parent = true;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(found)
}

/// The mutants of a JSON settings file, each with what it changes: one
/// for each item of a list, which drops it, and one for each number,
/// which is ten times as large.
fn json_mutants(file: &str, text: &str) -> Result<Vec<(String, String)>, MutateError> {
    /// Every place in `value` that a mutant changes, as the path to it.
    fn places(value: &Value, path: &mut Vec<Step>, found: &mut Vec<Vec<Step>>) {
        match value {
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    path.push(Step::Index(index));
                    found.push(path.clone());
                    places(item, path, found);
                    path.pop();
                }
            }
            Value::Object(fields) => {
                for (key, field) in fields {
                    path.push(Step::Key(key.clone()));
                    if field.is_number() {
                        found.push(path.clone());
                    }
                    places(field, path, found);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    let parsed: Value = serde_json::from_str(text).map_err(|source| MutateError::Json {
        file: file.to_owned(),
        source,
    })?;
    let mut found = Vec::new();
    places(&parsed, &mut Vec::new(), &mut found);
    let mut mutants = Vec::new();
    for place in found {
        let mut changed = parsed.clone();
        let Some((last, parents)) = place.split_last() else {
            continue;
        };
        let mut at = &mut changed;
        for step in parents {
            at = match step {
                Step::Index(index) => &mut at[*index],
                Step::Key(key) => &mut at[key.as_str()],
            };
        }
        let name = match last {
            Step::Index(index) => {
                let Value::Array(items) = at else { continue };
                let dropped = items.remove(*index);
                format!("drop {dropped}")
            }
            Step::Key(key) => {
                let number = &mut at[key.as_str()];
                let (old, new) = if let Some(whole) = number.as_i64() {
                    (whole.to_string(), Value::from(whole.saturating_mul(10)))
                } else if let Some(real) = number.as_f64() {
                    (real.to_string(), Value::from(real * 10.0))
                } else {
                    continue;
                };
                let name = format!("{key} {old} -> {new}");
                *number = new;
                name
            }
        };
        mutants.push((name, format!("{changed:#}\n")));
    }
    Ok(mutants)
}

/// One step on the way into a JSON value.
#[derive(Debug, Clone)]
enum Step {
    /// An item of a list.
    Index(usize),
    /// A field of an object.
    Key(String),
}

/// Every mutant of the lint settings under `root`.
///
/// # Errors
///
/// Fails when a settings file cannot be read or a `deny.toml` edit is
/// stale, or a clippy group no longer warns in one line of `Cargo.toml`.
pub(crate) fn mutants(root: &Path) -> Result<Vec<Mutant>, MutateError> {
    let mut found = Vec::new();
    let mut push = |file: &str, name: String, text: String| {
        found.push(Mutant {
            name,
            file: PathBuf::from(file),
            text,
        });
    };
    for file in yaml_files(root)? {
        let file = file.as_str();
        let text = files::read(&root.join(file))?;
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        for entry in entries(file, &text)? {
            let label: String = lines[entry.start].trim().chars().take(40).collect();
            let kept: String = lines
                .iter()
                .enumerate()
                .filter(|(index, _)| !entry.contains(index))
                .map(|(_, line)| *line)
                .collect();
            push(file, format!("{file}: drop {label}"), kept);
        }
    }
    let cargo = files::read(&root.join("Cargo.toml"))?;
    for lint in CARGO_DENY.captures_iter(&cargo).filter_map(|c| c.get(1)) {
        let lint = lint.as_str();
        push(
            "Cargo.toml",
            format!("Cargo.toml: {lint} allowed"),
            cargo.replacen(
                &format!("{lint} = \"deny\""),
                &format!("{lint} = \"allow\""),
                1,
            ),
        );
    }
    for group in WARN_GROUPS {
        let on = format!("{group} = {{ level = \"warn\", priority = -1 }}");
        if cargo.matches(&on).count() != 1 {
            return Err(MutateError::StaleGroup(group));
        }
        push(
            "Cargo.toml",
            format!("Cargo.toml: {group} off"),
            cargo.replacen(
                &on,
                &format!("{group} = {{ level = \"allow\", priority = -1 }}"),
                1,
            ),
        );
    }
    let deny = files::read(&root.join("deny.toml"))?;
    for (old, new) in DENY_EDITS {
        if deny.matches(old).count() != 1 {
            return Err(MutateError::Stale(old));
        }
        let from: String = old.trim().chars().take(30).collect();
        let to: String = new.trim().chars().take(20).collect();
        push(
            "deny.toml",
            format!("deny.toml: {from} -> {to}"),
            deny.replacen(old, new, 1),
        );
    }
    let jscpd = files::read(&root.join(".jscpd.json"))?;
    for (name, text) in json_mutants(".jscpd.json", &jscpd)? {
        push(".jscpd.json", format!(".jscpd.json: {name}"), text);
    }
    let clippy = files::read(&root.join("clippy.toml"))?;
    for line in clippy.split_inclusive('\n') {
        if let Some(path) = line.trim_start().strip_prefix("{ path = \"") {
            let path = path.split('"').next().unwrap_or_default();
            push(
                "clippy.toml",
                format!("clippy.toml: {path} allowed"),
                clippy.replacen(line, "", 1),
            );
        }
    }
    for key in CLIPPY_ON.captures_iter(&clippy).filter_map(|c| c.get(1)) {
        let key = key.as_str();
        push(
            "clippy.toml",
            format!("clippy.toml: {key} off"),
            clippy.replacen(&format!("{key} = true"), &format!("{key} = false"), 1),
        );
    }
    Ok(found)
}

/// Run the table tests against every mutant, one per CPU at once, after a
/// run with none. Prints each mutant's fate on stdout as it is known.
///
/// # Errors
///
/// Fails when the mutants cannot be made, the tests cannot run, or they
/// fail with no mutant.
pub(crate) fn run(root: &Path, runner: &dyn Runner) -> Result<Vec<Survived>, MutateError> {
    let mutants = mutants(root)?;
    if !passes(root, runner, None)? {
        return Err(MutateError::Baseline);
    }
    let next = AtomicUsize::new(0);
    let workers = thread::available_parallelism().map_or(1, usize::from);
    let results: Vec<(usize, bool)> = thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(mutant) = mutants.get(index) else {
                            break;
                        };
                        done.push((index, passes(root, runner, Some(mutant))));
                    }
                    done
                })
            })
            .collect();
        // A worker that panicked ran mutants it never reported, so the run
        // fails rather than count them as killed.
        let mut all = Vec::new();
        for handle in handles {
            for (index, result) in handle.join().map_err(|_panic| MutateError::Panicked)? {
                all.push((index, result?));
            }
        }
        Ok::<_, MutateError>(all)
    })?;
    let mut ordered = results;
    ordered.sort_unstable();
    let mut report = String::new();
    let mut survivors = Vec::new();
    for (index, survived) in ordered {
        let Some(mutant) = mutants.get(index) else {
            continue;
        };
        if survived {
            writeln!(report, "SURVIVED {}", mutant.name).unwrap_or_default();
            survivors.push(Survived(mutant.name.clone()));
        } else {
            writeln!(report, "killed   {}", mutant.name).unwrap_or_default();
        }
    }
    writeln!(
        report,
        "\n{} killed, {} survived",
        mutants.len() - survivors.len(),
        survivors.len()
    )
    .unwrap_or_default();
    crate::console::tally(&report).map_err(MutateError::Run)?;
    Ok(survivors)
}

/// Whether the table tests pass on a scratch copy of `checks/` and the
/// root settings, with `mutant` written into it. `runner` runs them.
fn passes(root: &Path, runner: &dyn Runner, mutant: Option<&Mutant>) -> Result<bool, MutateError> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let scratch = std::env::temp_dir().join(format!(
        "xtask-mutate-{}-{}",
        process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        copy_dir(&root.join("checks"), &scratch.join("checks"))?;
        for file in ROOT_FILES {
            copy_file(&root.join(file), &scratch.join(file))?;
        }
        if let Some(mutant) = mutant {
            fs::write(scratch.join(&mutant.file), &mutant.text)?;
        }
        let table = Program::new("bash", scratch.join("checks")).args(["test-checks"]);
        let table = match mutant {
            Some(mutant) => table.env("TEST_CHECKS_ONLY", tool_of(&mutant.file)),
            None => table,
        };
        runner.run(&table).map_err(|err| err.source)
    })();
    fs::remove_dir_all(&scratch).unwrap_or_default();
    Ok(result.map_err(MutateError::Run)?.code == Some(0))
}

/// The tool that reads a settings file, as `checks/test-checks` names its
/// cases: a mutant of the file needs only that tool's cases. Empty, so
/// that every case runs, for a file no tool here is named for.
fn tool_of(file: &Path) -> &'static str {
    match file.to_str() {
        Some("Cargo.toml" | "clippy.toml") => "clippy",
        Some("deny.toml") => "deny",
        Some(".jscpd.json") => "jscpd",
        Some(".hlint.yaml") => "hlint",
        Some(name) if name.starts_with("checks/hlint-") => "hlint",
        Some(name) if name.starts_with("checks/ast-grep-") => "ast-grep",
        _ => "",
    }
}

/// Copy a file's contents only, so the copy is writable even when the
/// original is not, as in a Nix build.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    fs::write(to, fs::read(from)?)
}

/// Copy a folder and everything in it.
fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            copy_file(&entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_err, assert_len, assert_matches, assert_not_elem, assert_some};

    use super::*;
    use crate::support::{Repo, write_file};

    /// A root with every settings file, and a `checks/test-checks` that
    /// passes only while `Cargo.toml` denies `unwrap_used`.
    #[track_caller]
    fn root() -> tempfile::TempDir {
        let dir = crate::support::tree(&[]);
        let write = |path: &str, text: &str| write_file(&dir.path().join(path), text);
        write(
            ".hlint.yaml",
            "- modules:\n  - {name: [A.Internal], within: [A]}\n- functions:\n  - name: f\n    within: []\n  - name: g\n    within:\n      - B\n    message: |\n      a long reason\n- warn: {name: Use b, lhs: \"a\", rhs: \"b\"}\n",
        );
        write(
            "checks/hlint-core.yaml",
            "- functions:\n  - {name: getCurrentTime, within: []}\n",
        );
        write(
            "checks/hlint-runtime.yaml",
            "- functions:\n  - {name: Control.Concurrent.forkIO, within: []}\n",
        );
        write(
            "checks/ast-grep-x.yaml",
            "rule:\n  any:\n    - kind: a\n    - has:\n        kind: b\n",
        );
        write(
            "checks/not-hlint.yaml",
            "- functions:\n  - {name: ignored, within: []}\n",
        );
        write(
            "Cargo.toml",
            "[lints]\npedantic = { level = \"warn\", priority = -1 }\nnursery = { level = \"warn\", priority = -1 }\nunwrap_used = \"deny\"\ntodo = \"deny\"\nother = \"warn\"\n",
        );
        write(
            "deny.toml",
            "exclude-dev = true\ndeny = [{ crate = \"smithay\", wrappers = [\"wmonad-comp\"] }, { crate = \"wmonad-backend\", wrappers = [\"wmonad-compositor\"] }]\nallow = [\n  \"MIT\",               # Expat\n]\n",
        );
        write(
            ".jscpd.json",
            "{\"path\": [\"crates\"], \"minTokens\": 50, \"mode\": \"weak\", \"threshold\": 1.5}\n",
        );
        write(
            "clippy.toml",
            "allow-unwrap-in-tests = true\nother = false\ndisallowed-methods = [\n    { path = \"std::io::stdout\", reason = \"r\" },\n]\n",
        );
        write(
            "checks/test-checks",
            "grep -q 'unwrap_used = \"deny\"' ../Cargo.toml\n",
        );
        dir
    }

    #[test]
    fn every_setting_becomes_one_mutant() {
        let names: Vec<String> = mutants(root().path())
            .unwrap()
            .into_iter()
            .map(|m| m.name)
            .collect();
        assert_eq!(
            names,
            [
                ".hlint.yaml: drop - {name: [A.Internal], within: [A]}",
                ".hlint.yaml: drop - name: f",
                ".hlint.yaml: drop - name: g",
                ".hlint.yaml: drop - warn: {name: Use b, lhs: \"a\", rhs: \"b\"",
                "checks/ast-grep-x.yaml: drop - kind: a",
                "checks/ast-grep-x.yaml: drop - has:",
                "checks/hlint-core.yaml: drop - {name: getCurrentTime, within: []}",
                "checks/hlint-runtime.yaml: drop - {name: Control.Concurrent.forkIO, with",
                "Cargo.toml: unwrap_used allowed",
                "Cargo.toml: todo allowed",
                "Cargo.toml: pedantic off",
                "Cargo.toml: nursery off",
                "deny.toml: exclude-dev = true -> exclude-dev = false",
                "deny.toml: , wrappers = [\"wmonad-comp\"] -> ",
                "deny.toml: , wrappers = [\"wmonad-composit -> ",
                "deny.toml: \"MIT\",               # Expat -> ",
                ".jscpd.json: minTokens 50 -> 500",
                ".jscpd.json: drop \"crates\"",
                ".jscpd.json: threshold 1.5 -> 15.0",
                "clippy.toml: std::io::stdout allowed",
                "clippy.toml: allow-unwrap-in-tests off",
            ]
        );
    }

    #[test]
    fn a_mutant_changes_only_its_setting() {
        let found = mutants(root().path()).unwrap();
        let allowed = assert_some!(
            "the mutant that allows todo",
            found.iter().find(|m| m.name == "Cargo.toml: todo allowed")
        );
        assert_eq!(
            allowed.text,
            "[lints]\npedantic = { level = \"warn\", priority = -1 }\nnursery = { level = \"warn\", priority = -1 }\nunwrap_used = \"deny\"\ntodo = \"allow\"\nother = \"warn\"\n"
        );
        let dropped = assert_some!("the first mutant", found.first());
        assert_eq!(
            dropped.text,
            "- modules:\n- functions:\n  - name: f\n    within: []\n  - name: g\n    within:\n      - B\n    message: |\n      a long reason\n- warn: {name: Use b, lhs: \"a\", rhs: \"b\"}\n"
        );
        let block = assert_some!(
            "the mutant that drops the ban written as a block",
            found
                .iter()
                .find(|m| m.name == ".hlint.yaml: drop - name: f")
        );
        assert_eq!(
            block.text,
            "- modules:\n  - {name: [A.Internal], within: [A]}\n- functions:\n  - name: g\n    within:\n      - B\n    message: |\n      a long reason\n- warn: {name: Use b, lhs: \"a\", rhs: \"b\"}\n"
        );
        let last_block = assert_some!(
            "the mutant that drops the block ban that ends in a list",
            found
                .iter()
                .find(|m| m.name == ".hlint.yaml: drop - name: g")
        );
        assert_eq!(
            last_block.text,
            "- modules:\n  - {name: [A.Internal], within: [A]}\n- functions:\n  - name: f\n    within: []\n- warn: {name: Use b, lhs: \"a\", rhs: \"b\"}\n"
        );
    }

    #[test]
    fn two_entries_on_one_line_are_an_error() {
        let dir = root();
        write_file(
            &dir.path().join(".hlint.yaml"),
            "- functions: [{name: a, within: []}, {name: b, within: []}]\n",
        );
        assert_matches!(
            "the mutants of a settings file with two bans on one line",
            mutants(dir.path()),
            Err(MutateError::SharedLine { file, line: 1 }) if file == ".hlint.yaml"
        );
    }

    #[test]
    fn a_settings_file_that_is_not_yaml_is_an_error() {
        let dir = root();
        write_file(&dir.path().join(".hlint.yaml"), "- {name: [a\n");
        assert_matches!(
            "the mutants of a settings file that is not YAML",
            mutants(dir.path()),
            Err(MutateError::Yaml { file, .. }) if file == ".hlint.yaml"
        );
    }

    #[test]
    fn a_json_mutant_drops_one_item_or_raises_one_number() {
        let found = mutants(root().path()).unwrap();
        let text = |name: &str| {
            let mutant = assert_some!(
                "the mutant of the copy detector's settings",
                found.iter().find(|m| m.name == name)
            );
            serde_json::from_str::<Value>(&mutant.text).ok()
        };
        assert_eq!(
            text(".jscpd.json: drop \"crates\""),
            Some(
                serde_json::json!({"path": [], "minTokens": 50, "mode": "weak", "threshold": 1.5})
            )
        );
        assert_eq!(
            text(".jscpd.json: minTokens 50 -> 500"),
            Some(
                serde_json::json!({"path": ["crates"], "minTokens": 500, "mode": "weak", "threshold": 1.5})
            )
        );
        assert_eq!(
            text(".jscpd.json: threshold 1.5 -> 15.0"),
            Some(
                serde_json::json!({"path": ["crates"], "minTokens": 50, "mode": "weak", "threshold": 15.0})
            )
        );
    }

    #[test]
    fn a_settings_file_that_is_not_json_is_an_error() {
        let dir = root();
        write_file(&dir.path().join(".jscpd.json"), "{\"path\": [\n");
        assert_matches!(
            "the mutants of a JSON settings file that is not JSON",
            mutants(dir.path()),
            Err(MutateError::Json { file, .. }) if file == ".jscpd.json"
        );
    }

    #[test]
    fn a_mutant_runs_the_cases_of_the_tool_that_reads_its_file() {
        let tools: Vec<&str> = [
            "Cargo.toml",
            "clippy.toml",
            "deny.toml",
            ".jscpd.json",
            ".hlint.yaml",
            "checks/hlint-core.yaml",
            "checks/ast-grep-call-stack.yaml",
            "checks/other.yaml",
        ]
        .iter()
        .map(|file| tool_of(Path::new(file)))
        .collect();
        assert_eq!(
            tools,
            [
                "clippy", "clippy", "deny", "jscpd", "hlint", "hlint", "ast-grep", ""
            ]
        );
    }

    #[test]
    fn a_stale_deny_edit_is_an_error() {
        let dir = root();
        fs::write(dir.path().join("deny.toml"), "exclude-dev = false\n").unwrap();
        assert_matches!(
            "the mutants of a deny file without the edited text",
            mutants(dir.path()),
            Err(MutateError::Stale(_))
        );
    }

    #[test]
    fn a_group_that_no_longer_warns_is_an_error() {
        let dir = root();
        fs::write(
            dir.path().join("Cargo.toml"),
            "[lints]\nunwrap_used = \"deny\"\n",
        )
        .unwrap();
        assert_matches!(
            "the mutants of a manifest without the lint groups",
            mutants(dir.path()),
            Err(MutateError::StaleGroup("pedantic"))
        );
    }

    #[test]
    fn a_survivor_names_its_setting_and_the_fix() {
        assert_eq!(
            Refusal::from(Survived(
                "clippy.toml: allow-unwrap-in-tests off".to_owned()
            )),
            Refusal::new(
                Place::Nowhere,
                "the table tests pass with this setting changed: clippy.toml: allow-unwrap-in-tests off.",
                "Add a case to checks/test-checks that this setting decides."
            )
        );
    }

    #[test]
    fn waits_only_the_setting_the_tests_depend_on_is_killed() {
        let survivors = run(root().path(), &check_engine::System).unwrap();
        let names: Vec<&str> = survivors.iter().map(|s| s.0.as_str()).collect();
        assert_len!("the names of the mutants that survived", 20, &names);
        assert_not_elem!(
            "the names of the mutants that survived",
            &"Cargo.toml: unwrap_used allowed",
            &names
        );
    }

    #[test]
    fn waits_read_only_settings_can_still_be_mutated() {
        use std::os::unix::fs::PermissionsExt;
        let dir = root();
        let cargo = dir.path().join("Cargo.toml");
        fs::set_permissions(&cargo, fs::Permissions::from_mode(0o444)).unwrap();
        assert_len!(
            "the mutants that survived with a read-only manifest",
            20,
            &run(dir.path(), &check_engine::System).unwrap()
        );
    }

    #[test]
    fn waits_tests_that_fail_unmutated_are_an_error() {
        let dir = root();
        fs::write(dir.path().join("checks/test-checks"), "exit 1\n").unwrap();
        assert_matches!(
            "the run with table tests that fail unmutated",
            run(dir.path(), &check_engine::System),
            Err(MutateError::Baseline)
        );
    }

    /// A file that `trigger` covers: the file itself, or `name` in the
    /// folder.
    fn file_for(trigger: &str, name: &str) -> String {
        if trigger.ends_with('/') {
            format!("{trigger}{name}")
        } else {
            trigger.to_owned()
        }
    }

    /// A repository whose `topic` branch leaves `master` after a commit
    /// that holds a file for every trigger, so a branch may change or
    /// remove each.
    #[track_caller]
    fn topic() -> Repo {
        let repo = Repo::init();
        let mut paths: Vec<String> = EXPECTED_TRIGGERS
            .iter()
            .map(|trigger| file_for(trigger, "test-checks"))
            .collect();
        paths.extend(["README.md".to_owned(), "crates/xtask/Cargo.toml".to_owned()]);
        let base: Vec<(&str, &str)> = paths.iter().map(|path| (path.as_str(), "x\n")).collect();
        repo.commit(&base, "base");
        repo.git(&["checkout", "-q", "-b", "topic"]);
        repo
    }

    /// The trigger list, written out here so a change to it shows.
    const EXPECTED_TRIGGERS: [&str; 11] = [
        "Cargo.toml",
        "clippy.toml",
        ".hlint.yaml",
        "deny.toml",
        ".jscpd.json",
        "checks/",
        "crates/xtask/src/checks/mutate_configs.rs",
        "flake.nix",
        "nix/",
        "flake.lock",
        "rust-toolchain.toml",
    ];

    #[test]
    fn the_triggers_are_the_ones_written_out() {
        let all: Vec<&str> = ROOT_FILES.iter().chain(&OTHER_TRIGGERS).copied().collect();
        assert_eq!(all, EXPECTED_TRIGGERS);
    }

    #[test]
    fn waits_a_branch_that_changes_no_setting_runs_nothing() {
        let repo = topic();
        repo.commit(
            &[("README.md", "y\n"), ("crates/xtask/Cargo.toml", "y\n")],
            "docs",
        );
        write_file(&repo.path().join("Cargo.toml.orig"), "y\n");
        assert!(!settings_changed(repo.path(), "master").unwrap());
    }

    #[test]
    fn waits_a_commit_to_each_trigger_runs_the_mutants() {
        for trigger in EXPECTED_TRIGGERS {
            let repo = topic();
            let path = file_for(trigger, "new-case");
            repo.commit(&[(&path, "changed\n")], "change");
            assert!(settings_changed(repo.path(), "master").unwrap(), "{path}");
        }
    }

    #[test]
    fn waits_uncommitted_and_untracked_changes_count() {
        let edited = topic();
        write_file(&edited.path().join("clippy.toml"), "changed\n");
        assert!(settings_changed(edited.path(), "master").unwrap());
        let added = topic();
        write_file(&added.path().join("checks/new-case"), "new\n");
        assert!(settings_changed(added.path(), "master").unwrap());
        // Asked from a folder below the root, it still sees the whole tree.
        assert!(settings_changed(&added.path().join("crates/xtask"), "master").unwrap());
    }

    #[test]
    fn waits_moving_a_setting_away_counts() {
        let repo = topic();
        repo.git(&["mv", "deny.toml", "elsewhere.toml"]);
        repo.commit(&[], "move");
        assert!(settings_changed(repo.path(), "master").unwrap());
    }

    #[test]
    fn waits_master_itself_changes_nothing() {
        let repo = topic();
        repo.git(&["checkout", "-q", "master"]);
        repo.commit(&[("clippy.toml", "on master\n")], "master moves on");
        repo.git(&["checkout", "-q", "topic"]);
        // Positive control: the same change on the branch counts.
        let mine = topic();
        mine.commit(&[("clippy.toml", "on topic\n")], "topic");
        assert!(settings_changed(mine.path(), "master").unwrap());
        assert!(!settings_changed(repo.path(), "master").unwrap());
    }

    #[test]
    fn waits_an_unknown_base_is_an_error() {
        let repo = topic();
        assert_err!(
            "the answer against a base that is not there",
            settings_changed(repo.path(), "no-such-branch")
        );
        // Positive control: the same repository answers for a real base.
        settings_changed(repo.path(), "master").unwrap();
    }
}
