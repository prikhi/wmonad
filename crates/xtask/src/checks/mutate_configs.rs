//! `mutate-configs`: a mutation run over the lint settings. It turns off
//! one ban or deny at a time and confirms `checks/test-checks` goes red. A
//! setting whose mutant survives is one no table case depends on, so the
//! case that would catch its loss is missing.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use regex::Regex;
use thiserror::Error;

use crate::files::{self, ReadError};
use crate::refusal::Refusal;

/// Settings outside `checks/` that the table tests read from the root.
const ROOT_FILES: [&str; 4] = ["Cargo.toml", "clippy.toml", ".hlint.yaml", "deny.toml"];
/// The edits made to `deny.toml`, each one a mutant.
const DENY_EDITS: [(&str, &str); 3] = [
    ("exclude-dev = true", "exclude-dev = false"),
    (", wrappers = [\"wmonad-comp\"]", ""),
    ("  \"MIT\",               # Expat\n", ""),
];
/// Clippy's groups that warn, each turned off by a mutant of its own: the
/// deny pattern does not find them.
const WARN_GROUPS: [&str; 2] = ["pedantic", "nursery"];
static CARGO_DENY: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?m)^(\w+) = "deny"$"#));
static CLIPPY_ON: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^([\w-]+) = true$"));

/// A pattern written in this file, which the tests compile.
fn pattern(text: &str) -> Regex {
    Regex::new(text).unwrap_or_else(|err| unreachable!("a fixed pattern compiles: {err}"))
}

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

impl Refusal for Survived {
    const CHECK: &'static str = "mutate-configs";

    fn place(&self) -> String {
        self.0.clone()
    }

    fn what(&self) -> String {
        "the table tests pass with this setting changed.".to_owned()
    }

    fn fix(&self) -> String {
        "Add a case to checks/test-checks that this setting decides (docs/agents/testing.md)."
            .to_owned()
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
    /// A worker running mutants panicked, so some mutants have no result.
    #[error("a worker running mutants panicked, so the run is incomplete")]
    Panicked,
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
    for file in [".hlint.yaml", "checks/hlint-core.yaml"] {
        let text = files::read(&root.join(file))?;
        for line in text.split_inclusive('\n') {
            if line.trim_start().starts_with("- {name:") {
                let label: String = line.trim().chars().take(40).collect();
                push(
                    file,
                    format!("{file}: drop {label}"),
                    text.replacen(line, "", 1),
                );
            }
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
pub(crate) fn run(root: &Path) -> Result<Vec<Survived>, MutateError> {
    let mutants = mutants(root)?;
    if !passes(root, None)? {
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
                        done.push((index, passes(root, Some(mutant))));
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
/// root settings, with `mutant` written into it.
fn passes(root: &Path, mutant: Option<&Mutant>) -> Result<bool, MutateError> {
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
        Command::new("bash")
            .arg("test-checks")
            .current_dir(scratch.join("checks"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    })();
    fs::remove_dir_all(&scratch).unwrap_or_default();
    Ok(result.map_err(MutateError::Run)?.success())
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
    use super::*;

    /// A root with every settings file, and a `checks/test-checks` that
    /// passes only while `Cargo.toml` denies `unwrap_used`.
    fn root() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let file = dir.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        write(
            ".hlint.yaml",
            "- modules:\n  - {name: [A.Internal], within: [A]}\n- ignore: {}\n",
        );
        write(
            "checks/hlint-core.yaml",
            "- functions:\n  - {name: getCurrentTime, within: []}\n",
        );
        write(
            "Cargo.toml",
            "[lints]\npedantic = { level = \"warn\", priority = -1 }\nnursery = { level = \"warn\", priority = -1 }\nunwrap_used = \"deny\"\ntodo = \"deny\"\nother = \"warn\"\n",
        );
        write(
            "deny.toml",
            "exclude-dev = true\ndeny = [{ crate = \"smithay\", wrappers = [\"wmonad-comp\"] }]\nallow = [\n  \"MIT\",               # Expat\n]\n",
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
                "checks/hlint-core.yaml: drop - {name: getCurrentTime, within: []}",
                "Cargo.toml: unwrap_used allowed",
                "Cargo.toml: todo allowed",
                "Cargo.toml: pedantic off",
                "Cargo.toml: nursery off",
                "deny.toml: exclude-dev = true -> exclude-dev = false",
                "deny.toml: , wrappers = [\"wmonad-comp\"] -> ",
                "deny.toml: \"MIT\",               # Expat -> ",
                "clippy.toml: std::io::stdout allowed",
                "clippy.toml: allow-unwrap-in-tests off",
            ]
        );
    }

    #[test]
    fn a_mutant_changes_only_its_setting() {
        let found = mutants(root().path()).unwrap();
        let allowed = found
            .iter()
            .find(|m| m.name == "Cargo.toml: todo allowed")
            .unwrap();
        assert_eq!(
            allowed.text,
            "[lints]\npedantic = { level = \"warn\", priority = -1 }\nnursery = { level = \"warn\", priority = -1 }\nunwrap_used = \"deny\"\ntodo = \"allow\"\nother = \"warn\"\n"
        );
        let dropped = &found[0];
        assert_eq!(dropped.text, "- modules:\n- ignore: {}\n");
    }

    #[test]
    fn a_stale_deny_edit_is_an_error() {
        let dir = root();
        fs::write(dir.path().join("deny.toml"), "exclude-dev = false\n").unwrap();
        assert!(matches!(mutants(dir.path()), Err(MutateError::Stale(_))));
    }

    #[test]
    fn a_group_that_no_longer_warns_is_an_error() {
        let dir = root();
        fs::write(
            dir.path().join("Cargo.toml"),
            "[lints]\nunwrap_used = \"deny\"\n",
        )
        .unwrap();
        assert!(matches!(
            mutants(dir.path()),
            Err(MutateError::StaleGroup("pedantic"))
        ));
    }

    #[test]
    fn a_survivor_names_its_setting_and_the_fix() {
        assert_eq!(
            crate::refusal::report(&[Survived(
                "clippy.toml: allow-unwrap-in-tests off".to_owned()
            )]),
            "\nmutate-configs: clippy.toml: allow-unwrap-in-tests off: the table tests pass with this setting changed.\n    Add a case to checks/test-checks that this setting decides (docs/agents/testing.md)."
        );
    }

    #[test]
    fn waits_only_the_setting_the_tests_depend_on_is_killed() {
        let survivors = run(root().path()).unwrap();
        let names: Vec<&str> = survivors.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(names.len(), 10, "{names:?}");
        assert!(
            !names.contains(&"Cargo.toml: unwrap_used allowed"),
            "{names:?}"
        );
    }

    #[test]
    fn waits_read_only_settings_can_still_be_mutated() {
        use std::os::unix::fs::PermissionsExt;
        let dir = root();
        let cargo = dir.path().join("Cargo.toml");
        fs::set_permissions(&cargo, fs::Permissions::from_mode(0o444)).unwrap();
        assert_eq!(run(dir.path()).unwrap().len(), 10);
    }

    #[test]
    fn waits_tests_that_fail_unmutated_are_an_error() {
        let dir = root();
        fs::write(dir.path().join("checks/test-checks"), "exit 1\n").unwrap();
        assert!(matches!(run(dir.path()), Err(MutateError::Baseline)));
    }
}
