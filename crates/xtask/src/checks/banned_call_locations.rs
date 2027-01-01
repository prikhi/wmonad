//! `banned-call-locations`: the files that may make an exception to a
//! banned call, and only those.
//!
//! `clippy.toml` bans calls by method path, with a reason naming the ban
//! it belongs to, as `checks/banned-call-locations.toml` spells it
//! (`reason = "real time: ..."`). That data file names each ban and the
//! files allowed to make an exception to it, each with its reason. A file
//! that must make such a call carries an outer `#[expect]` of clippy's
//! disallowed-methods lint, whose reason starts with the ban's name.
//! This check reads the bans from the data file and the banned paths
//! from `clippy.toml`, and refuses an exception in a file the data file
//! does not list for its ban, a listed file that no longer makes the
//! exception, a `clippy.toml` entry whose reason names no ban, a ban no
//! entry names, and every other form that names the lint or a group
//! holding it, so the two files never drift and no exception escapes.
//!
//! It reads the whole tree, not just the files a hook staged: a stale
//! entry is a fact about a file this run may not have been given, so a
//! subset run must never refuse it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use check_engine::{Place, Refusal};
use regex::Regex;
use serde::Deserialize;
use thiserror::Error;

use crate::files::{self, ReadError};
use crate::regexes::pattern;

/// The data file that holds the bans and their allowed files.
pub(crate) const DATA_FILE: &str = "checks/banned-call-locations.toml";
/// Clippy's settings, which hold the banned method paths.
const CLIPPY_FILE: &str = "clippy.toml";

/// The first segment of the lint every exception to a ban names.
const CLIPPY: &str = "clippy";

/// The second segment of that lint, in pieces so this file does not
/// hold the lint's path.
const DISALLOWED: &str = concat!("disallowed_m", "ethods");

/// The second segments of the clippy groups that hold the lint.
const GROUPS: [&str; 3] = [
    concat!("a", "ll"),
    concat!("st", "yle"),
    concat!("def", "ault"),
];

/// A ban: its name, the line its header stands on in [`DATA_FILE`], and
/// the files allowed to make an exception to it, each at its own line.
#[derive(Debug, PartialEq, Eq)]
struct Ban {
    name: String,
    line: usize,
    /// Each allowed file's path, and the line its entry stands on.
    files: Vec<(String, usize)>,
}

/// What `banned-call-locations` refuses.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BannedCallLocations {
    /// An exception for a ban in a file the data file does not list
    /// for it.
    Unlisted {
        /// The file, from the root.
        path: PathBuf,
        /// The line of the exception, from 1.
        line: usize,
        /// The ban the reason names.
        ban: String,
    },
    /// An exception whose reason names a ban the data file does not
    /// list.
    UnknownBan {
        /// The file, from the root.
        path: PathBuf,
        /// The line of the exception, from 1.
        line: usize,
        /// The ban the reason names.
        ban: String,
    },
    /// A place that names the lint, or a group holding it, in a form
    /// other than an outer `#[expect]` with a reason.
    BadForm {
        /// The file, from the root.
        path: PathBuf,
        /// The line of the place, from 1.
        line: usize,
        /// The form, as an inner expect, an allow, a `cfg_attr`, a group.
        form: String,
    },
    /// A file listed for a ban that no longer makes an exception for
    /// it.
    Stale {
        /// The file, from the root.
        path: String,
        /// The ban that lists it.
        ban: String,
        /// The line of the entry in the data file, from 1.
        line: usize,
    },
    /// A `clippy.toml` entry whose reason names a ban the data file
    /// does not list.
    UnnamedBan {
        /// The banned method path.
        path: String,
        /// The line of the entry in `clippy.toml`, from 1.
        line: usize,
        /// The ban the reason names.
        ban: String,
    },
    /// A ban no `clippy.toml` entry names.
    BanWithNoEntry {
        /// The ban.
        ban: String,
        /// The line of the ban in the data file, from 1.
        line: usize,
    },
}

impl From<BannedCallLocations> for Refusal {
    fn from(found: BannedCallLocations) -> Self {
        Self::new(found.place(), found.what(), found.fix())
    }
}

impl BannedCallLocations {
    /// Where it is.
    fn place(&self) -> Place {
        match self {
            Self::Unlisted { path, line, .. }
            | Self::UnknownBan { path, line, .. }
            | Self::BadForm { path, line, .. } => Place::Line(path.clone(), *line),
            Self::Stale { line, .. } | Self::BanWithNoEntry { line, .. } => {
                Place::Line(PathBuf::from(DATA_FILE), *line)
            }
            Self::UnnamedBan { line, .. } => Place::Line(PathBuf::from(CLIPPY_FILE), *line),
        }
    }

    /// What is wrong, as a sentence.
    fn what(&self) -> String {
        match self {
            Self::Unlisted { path, ban, .. } => format!(
                "{} makes an exception for the {ban} ban, which {DATA_FILE} does not list for it.",
                path.display()
            ),
            Self::UnknownBan { path, ban, .. } => format!(
                "{} makes an exception for the {ban} ban, which {DATA_FILE} does not list.",
                path.display()
            ),
            Self::BadForm { path, form, .. } => format!(
                "{} names the disallowed-methods lint as {form}, which is not an outer #[expect] with a reason.",
                path.display()
            ),
            Self::Stale { path, ban, .. } => format!(
                "{path} is listed for the {ban} ban in {DATA_FILE}, but no longer makes an exception for it."
            ),
            Self::UnnamedBan { path, ban, .. } => format!(
                "clippy.toml bans {path} with a reason naming the {ban} ban, which {DATA_FILE} does not list."
            ),
            Self::BanWithNoEntry { ban, .. } => {
                format!("the {ban} ban in {DATA_FILE} is named by no clippy.toml entry.")
            }
        }
    }

    /// How to fix it, as a sentence.
    fn fix(&self) -> String {
        match self {
            Self::Unlisted { ban, .. } => format!(
                "Remove the exception and use what the {ban} ban says to use instead, or list the file with its reason in {DATA_FILE}."
            ),
            Self::UnknownBan { .. } => {
                format!("Name a ban {DATA_FILE} lists in the reason, or add the ban there.")
            }
            Self::BadForm { .. } => {
                "Use an outer #[expect] of the lint with a reason naming the ban, in a file the data file lists for that ban, or drop the attribute.".to_owned()
            }
            Self::Stale { .. } => {
                format!("Remove the file from {DATA_FILE}, or restore its exception.")
            }
            Self::UnnamedBan { .. } => {
                format!("Name a ban {DATA_FILE} lists in the entry's reason, or add the ban there.")
            }
            Self::BanWithNoEntry { .. } => {
                format!("Ban a path for it in clippy.toml, with its reason naming the ban, or drop the ban from {DATA_FILE}.")
            }
        }
    }
}

/// Why `banned-call-locations` could not run.
#[derive(Debug, Error)]
pub(crate) enum BannedCallLocationsError {
    /// A file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// A file is not TOML, or not in the shape this check reads.
    #[error("{path} is not TOML: {source}", path = .path.display())]
    Toml {
        /// The file.
        path: PathBuf,
        /// What the parser said.
        source: toml::de::Error,
    },
    /// The data file holds no ban.
    #[error("{DATA_FILE} has no ban")]
    EmptyBans,
    /// A ban's name, or a file entry's path or reason, is empty.
    #[error("{DATA_FILE} has an empty name, path or reason, at line {line}")]
    EmptyValue {
        /// The line of the ban or entry, from 1.
        line: usize,
    },
    /// Two bans share a name.
    #[error("{DATA_FILE} has two bans named {name}")]
    DuplicateBan {
        /// The name.
        name: String,
    },
    /// One ban lists a file twice.
    #[error("{DATA_FILE} lists {path} for the {ban} ban twice, at line {line}")]
    DuplicateFile {
        /// The file.
        path: String,
        /// The ban.
        ban: String,
        /// The line of the second listing, from 1.
        line: usize,
    },
    /// A `clippy.toml` entry has no path or no reason.
    #[error(
        "{CLIPPY_FILE} has a disallowed-methods entry with no path or no reason, at line {line}"
    )]
    BadEntry {
        /// The line of the entry, from 1.
        line: usize,
    },
}

/// The data file, as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DataFile {
    ban: Vec<toml::Spanned<BanRaw>>,
}

/// One ban, as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BanRaw {
    name: toml::Spanned<String>,
    #[serde(default)]
    files: Vec<toml::Spanned<EntryRaw>>,
}

/// One file allowed to make an exception, as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryRaw {
    path: toml::Spanned<String>,
    reason: toml::Spanned<String>,
}

/// One `clippy.toml` entry, as far as this check reads it: clippy owns
/// the rest of its keys, such as `allow-invalid`.
#[derive(Debug, Deserialize)]
struct ClippyEntryRaw {
    path: toml::Spanned<String>,
    reason: toml::Spanned<String>,
}

/// `clippy.toml`, as far as this check reads it.
#[derive(Debug, Deserialize)]
struct ClippyFile {
    #[serde(rename = "disallowed-methods")]
    methods: Vec<toml::Spanned<ClippyEntryRaw>>,
    #[serde(flatten)]
    _other: std::collections::BTreeMap<String, toml::Value>,
}

/// One `clippy.toml` entry, with its line.
struct ClippyBan {
    path: String,
    reason: String,
    line: usize,
}

/// Check the whole tree under `root`.
///
/// # Errors
///
/// Fails when `clippy.toml` or the data file cannot be read or is not
/// TOML in the shape this check reads, or a Rust file cannot be read.
/// A Rust file that does not lex is a refusal, not an error.
pub(crate) fn run(root: &Path) -> Result<Vec<BannedCallLocations>, BannedCallLocationsError> {
    let clippy_text = check_engine::files::read(root, Path::new(CLIPPY_FILE))?;
    let entries = parse_clippy(&clippy_text)?;
    let data_text = check_engine::files::read(root, Path::new(DATA_FILE))?;
    let bans = parse_bans(&data_text)?;
    let mut refusals = cross_check(&bans, &entries);
    let rust_files = files::under(root, Path::new("crates"), "rs")?;
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    for path in &rust_files {
        let text = check_engine::files::read(root, path)?;
        for exception in exceptions(&text) {
            match exception {
                Exception::Known(ban, line) => {
                    if bans.iter().any(|listed| listed.name == ban) {
                        let file = path.to_string_lossy().into_owned();
                        if bans
                            .iter()
                            .find(|listed| listed.name == ban)
                            .is_some_and(|listed| {
                                listed
                                    .files
                                    .iter()
                                    .any(|(listed_file, _)| *listed_file == file)
                            })
                        {
                            seen.insert((ban, file));
                        } else {
                            refusals.push(BannedCallLocations::Unlisted {
                                path: path.clone(),
                                line,
                                ban,
                            });
                        }
                    } else {
                        refusals.push(BannedCallLocations::UnknownBan {
                            path: path.clone(),
                            line,
                            ban,
                        });
                    }
                }
                Exception::BadForm { line, form } => {
                    refusals.push(BannedCallLocations::BadForm {
                        path: path.clone(),
                        line,
                        form,
                    });
                }
            }
        }
    }
    for ban in &bans {
        for (path, line) in &ban.files {
            if !seen.contains(&(ban.name.clone(), path.clone())) {
                refusals.push(BannedCallLocations::Stale {
                    path: path.clone(),
                    ban: ban.name.clone(),
                    line: *line,
                });
            }
        }
    }
    Ok(refusals)
}

/// The bans of the data file, with each file's line in it.
fn parse_bans(text: &str) -> Result<Vec<Ban>, BannedCallLocationsError> {
    let parsed: DataFile =
        toml::from_str(text).map_err(|source| BannedCallLocationsError::Toml {
            path: PathBuf::from(DATA_FILE),
            source,
        })?;
    if parsed.ban.is_empty() {
        return Err(BannedCallLocationsError::EmptyBans);
    }
    let mut bans: Vec<Ban> = Vec::new();
    for spanned in parsed.ban {
        let line = line_of(text, spanned.span().start);
        let raw = spanned.into_inner();
        let name = raw.name.into_inner();
        if name.is_empty() {
            return Err(BannedCallLocationsError::EmptyValue { line });
        }
        if bans.iter().any(|ban| ban.name == name) {
            return Err(BannedCallLocationsError::DuplicateBan { name });
        }
        let mut files: Vec<(String, usize)> = Vec::new();
        for entry in raw.files {
            let file_line = line_of(text, entry.span().start);
            let entry = entry.into_inner();
            let path = entry.path.into_inner();
            let reason = entry.reason.into_inner();
            if path.is_empty() || reason.is_empty() {
                return Err(BannedCallLocationsError::EmptyValue { line: file_line });
            }
            if files.iter().any(|(file, _)| *file == path) {
                return Err(BannedCallLocationsError::DuplicateFile {
                    path,
                    ban: name,
                    line: file_line,
                });
            }
            files.push((path, file_line));
        }
        bans.push(Ban { name, line, files });
    }
    Ok(bans)
}

/// The `disallowed-methods` entries of `clippy.toml`, with each line.
fn parse_clippy(text: &str) -> Result<Vec<ClippyBan>, BannedCallLocationsError> {
    let parsed: ClippyFile =
        toml::from_str(text).map_err(|source| BannedCallLocationsError::Toml {
            path: PathBuf::from(CLIPPY_FILE),
            source,
        })?;
    let mut entries = Vec::new();
    for spanned in parsed.methods {
        let line = line_of(text, spanned.span().start);
        let raw = spanned.into_inner();
        let path = raw.path.into_inner();
        let reason = raw.reason.into_inner();
        if path.is_empty() || reason.is_empty() {
            return Err(BannedCallLocationsError::BadEntry { line });
        }
        entries.push(ClippyBan { path, reason, line });
    }
    Ok(entries)
}

/// The line, from 1, of byte `byte` in `text`.
fn line_of(text: &str, byte: usize) -> usize {
    text.get(..byte.min(text.len())).map_or(1, |prefix| {
        prefix.bytes().filter(|b| *b == b'\n').count() + 1
    })
}

/// The drift between the bans and `clippy.toml`: an entry whose reason
/// names no ban, and a ban no entry names.
fn cross_check(bans: &[Ban], entries: &[ClippyBan]) -> Vec<BannedCallLocations> {
    let mut refusals = Vec::new();
    let mut named: BTreeSet<&str> = BTreeSet::new();
    for entry in entries {
        let ban = entry
            .reason
            .split_once(": ")
            .map_or(entry.reason.as_str(), |(ban, _)| ban);
        named.insert(ban);
        if !bans.iter().any(|listed| listed.name == ban) {
            refusals.push(BannedCallLocations::UnnamedBan {
                path: entry.path.clone(),
                line: entry.line,
                ban: ban.to_owned(),
            });
        }
    }
    for ban in bans {
        if !named.contains(ban.name.as_str()) {
            refusals.push(BannedCallLocations::BanWithNoEntry {
                ban: ban.name.clone(),
                line: ban.line,
            });
        }
    }
    refusals
}

/// One place that names the lint in a file.
#[derive(Debug, PartialEq, Eq)]
enum Exception {
    /// An outer `#[expect]` with a reason naming a ban.
    Known(String, usize),
    /// A place in another form, with the form named.
    BadForm {
        /// The line of the place, from 1.
        line: usize,
        /// The form, as an inner expect, an allow, a `cfg_attr`, a group.
        form: String,
    },
}

/// A line that names the lint or a group holding it, with spaces
/// allowed around the `::`.
static NAMES_LINT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&format!(
        r"\b{CLIPPY}\s*::\s*({DISALLOWED}|{})\b",
        GROUPS.join("|")
    ))
});

/// The name of an attribute, outer or inner, as `expect` or `cfg_attr`.
static ATTRIBUTE_NAME: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*#\s*!?\s*\[\s*(\w+)"));

/// An attribute's reason, as a plain string literal.
static REASON: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\breason\s*=\s*"((?:[^"\\]|\\.)*)""#));

/// Each place that names the lint or a group holding it in `text`, at
/// the first line of its attribute, or the line that names it when no
/// attribute holds it.
///
/// The check reads lines, not Rust. clippy applies an exception only
/// where an attribute names the lint, so every exception has a line
/// that names it, in any spelling, and none is missed; a string or a
/// comment that names the lint is read as one too, which is a loud
/// false refusal, never a quiet pass. rustfmt, whose check CI runs,
/// writes every attribute from a line that starts with `#[` or `#![`
/// to the line that ends it with `]`, so those lines are the
/// attribute. The one form accepted is an outer `expect` of the lint
/// alone, with a reason naming a ban.
fn exceptions(text: &str) -> Vec<Exception> {
    let lines: Vec<&str> = text.lines().collect();
    lines
        .iter()
        .enumerate()
        .filter_map(|(at, line)| {
            NAMES_LINT
                .captures(line)
                .map(|named| classify(&lines, at, &named[1]))
        })
        .collect()
}

/// What the attribute holding line `at`, which names `named`, is.
fn classify(lines: &[&str], at: usize, named: &str) -> Exception {
    let ends = |i: &usize| lines.get(*i).is_some_and(|l| l.trim_end().ends_with(']'));
    let open = (0..=at)
        .rev()
        .take_while(|i| *i == at || !ends(i))
        .find(|i| lines.get(*i).is_some_and(|l| is_opener(l)));
    let line = open.unwrap_or(at) + 1;
    let bad = |form: &str| Exception::BadForm {
        line,
        form: form.to_owned(),
    };
    let Some(open) = open else {
        return bad("the lint named outside an attribute");
    };
    let close = (at..lines.len()).find(|i| ends(i)).unwrap_or(at);
    let attribute = lines.get(open..=close).unwrap_or_default().join("\n");
    let reason = REASON.captures(&attribute).map(|found| found[1].to_owned());
    let rest: String = REASON
        .replace(&attribute, "")
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect();
    let name = ATTRIBUTE_NAME
        .captures(&attribute)
        .map_or_else(String::new, |found| found[1].to_owned());
    if attribute.trim_start().starts_with("#!") {
        bad(&format!("inner {name}"))
    } else if named != DISALLOWED {
        bad(&format!("{name} naming {CLIPPY}::{named}"))
    } else if name != "expect" {
        bad(&name)
    } else if rest != format!("#[expect({CLIPPY}::{DISALLOWED})]") {
        bad("expect with a lint list other than the lint alone")
    } else {
        match reason.as_deref().and_then(|r| r.split_once(": ")) {
            Some((ban, _)) => Exception::Known(ban.to_owned(), line),
            None => bad("expect without a reason naming a ban"),
        }
    }
}

/// Whether `line` opens an attribute, outer or inner.
fn is_opener(line: &str) -> bool {
    let code = line.trim_start();
    code.starts_with("#[") || code.starts_with("#![")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use test_assert::{assert_contains, assert_err, assert_matches, assert_ok};

    use super::*;
    use crate::support::{hide, tree};

    /// The sleep path, spelled in pieces so no-sleep does not see it.
    const SLEEP: &str = concat!("std::thread::", "sle", "ep");

    fn clippy() -> String {
        hide(
            "disallowed-methods = [\n    { path = \"std::io::stdout\", reason = \"console output: r\" },\n    { path = \"std::time::Instant::now\", reason = \"real time: r\" },\n    { path = \"{sleep}\", reason = \"sleep: r\" },\n]\n",
            &[("sleep", SLEEP)],
        )
    }

    fn data() -> String {
        "[[ban]]\nname = \"console output\"\nfiles = [\n    { path = \"crates/a/src/console.rs\", reason = \"the console module\" },\n]\n\n[[ban]]\nname = \"real time\"\nfiles = [\n    { path = \"crates/a/src/clock.rs\", reason = \"the one home for time\" },\n]\n\n[[ban]]\nname = \"sleep\"\nfiles = []\n"
            .to_owned()
    }

    /// An `expect` of the lint, built here so this file never holds
    /// it, on one line or, when `multi`, over three.
    #[expect(
        clippy::literal_string_with_formatting_args,
        reason = "the fixture's reason is built by hide, not by formatting"
    )]
    fn exception(ban: &str, multi: bool) -> String {
        if multi {
            hide(
                "#[expect(\n    {lint},\n    reason = \"{ban}: the reason\"\n)]\n",
                &[("lint", "clippy::disallowed_m\u{65}thods"), ("ban", ban)],
            )
        } else {
            hide(
                "#[expect({lint}, reason = \"{ban}: the reason\")]\n",
                &[("lint", "clippy::disallowed_m\u{65}thods"), ("ban", ban)],
            )
        }
    }

    /// Run the check on a scratch root with `clippy`, `data` and the
    /// given Rust files.
    #[track_caller]
    fn refusals(
        clippy: &str,
        data: &str,
        files: &[(&str, &str)],
    ) -> Result<Vec<BannedCallLocations>, BannedCallLocationsError> {
        let mut all: Vec<(&str, &str)> = vec![(CLIPPY_FILE, clippy), (DATA_FILE, data)];
        all.extend_from_slice(files);
        let dir = tree(&all);
        run(dir.path())
    }

    /// The listed files' exceptions, as a passing baseline.
    fn baseline() -> Vec<(&'static str, String)> {
        vec![
            ("crates/a/src/console.rs", exception("console output", true)),
            ("crates/a/src/clock.rs", exception("real time", false)),
        ]
    }

    /// The baseline files, as borrowed text.
    fn leaked_baseline() -> Vec<(&'static str, &'static str)> {
        baseline()
            .into_iter()
            .map(|(name, text)| (name, &*Box::leak(text.into_boxed_str())))
            .collect()
    }

    /// The exceptions in `text`.
    fn exceptions_of(text: &str) -> Vec<Exception> {
        exceptions(text)
    }

    /// Run with the console baseline and `text` as the listed clock
    /// file.
    #[track_caller]
    fn in_clock(text: &str) -> Vec<BannedCallLocations> {
        assert_ok!(
            "the run with the text as the listed clock file",
            refusals(
                &clippy(),
                &data(),
                &[
                    (
                        "crates/a/src/console.rs",
                        &exception("console output", false)
                    ),
                    ("crates/a/src/clock.rs", text),
                ]
            )
        )
    }

    /// Run with the baseline files plus `extra` in `crates/a/src/main.rs`.
    #[track_caller]
    fn with_extra(extra: &str) -> Vec<BannedCallLocations> {
        let mut files = leaked_baseline();
        files.push(("crates/a/src/main.rs", extra));
        assert_ok!(
            "the run with the extra file",
            refusals(&clippy(), &data(), &files)
        )
    }

    #[test]
    fn listed_files_with_exceptions_pass() {
        let files = leaked_baseline();
        assert_eq!(
            assert_ok!(
                "the run with listed exceptions",
                refusals(&clippy(), &data(), &files)
            ),
            []
        );
    }

    #[test]
    fn an_exception_in_an_unlisted_file_is_refused() {
        let found = with_extra(&exception("real time", true));
        assert_eq!(
            found,
            [BannedCallLocations::Unlisted {
                path: PathBuf::from("crates/a/src/main.rs"),
                line: 1,
                ban: "real time".to_owned(),
            }]
        );
    }

    #[test]
    fn a_listed_file_that_no_longer_makes_the_exception_is_refused_at_its_data_line() {
        let found = assert_ok!(
            "the run with a listed file that lost its exception",
            refusals(
                &clippy(),
                &data(),
                &[(
                    "crates/a/src/console.rs",
                    &exception("console output", false)
                )]
            )
        );
        // The clock entry stands on line 10 of DATA.
        assert_eq!(
            found,
            [BannedCallLocations::Stale {
                path: "crates/a/src/clock.rs".to_owned(),
                ban: "real time".to_owned(),
                line: 10,
            }]
        );
    }

    #[test]
    fn a_sleep_exception_is_refused_wherever_it_is() {
        let found = with_extra(&exception("sleep", false));
        assert_matches!(
            "the refusal of a sleep exception",
            found.as_slice(),
            [BannedCallLocations::Unlisted { ban, .. }] if ban == "sleep"
        );
    }

    #[test]
    fn an_exception_for_a_ban_the_data_file_does_not_list_is_refused() {
        let found = with_extra(&exception("made up", false));
        assert_matches!(
            "the refusal of an exception for an unlisted ban",
            found.as_slice(),
            [BannedCallLocations::UnknownBan { ban, .. }] if ban == "made up"
        );
    }

    #[test]
    fn an_exception_for_the_wrong_ban_is_refused_and_stales_its_own() {
        let found = assert_ok!(
            "the run with a console exception in the clock file",
            refusals(
                &clippy(),
                &data(),
                &[
                    (
                        "crates/a/src/console.rs",
                        &exception("console output", false)
                    ),
                    ("crates/a/src/clock.rs", &exception("console output", false)),
                ]
            )
        );
        assert_matches!(
            "the refusals of an exception for the wrong ban",
            found.as_slice(),
            [
                BannedCallLocations::Unlisted { .. },
                BannedCallLocations::Stale { .. }
            ]
        );
    }

    #[test]
    fn a_clippy_entry_naming_no_ban_is_refused_at_its_line() {
        let data = data()
            .split("\n\n[[ban]]\nname = \"sleep\"")
            .next()
            .unwrap()
            .to_owned();
        let found = assert_ok!(
            "the run with a clippy entry naming no ban",
            refusals(&clippy(), &data, &[])
        );
        // The sleep entry stands on line 4 of clippy.toml, and the
        // data file lost its sleep ban, so the run also names that
        // ban nowhere; the entry refusal comes first.
        assert_matches!(
            "the first refusal",
            found.first(),
            Some(BannedCallLocations::UnnamedBan { path, line, ban })
                if path == SLEEP && *line == 4 && ban == "sleep"
        );
    }

    #[test]
    fn a_ban_no_clippy_entry_names_is_refused_at_its_line() {
        let clippy = clippy()
            .lines()
            .filter(|line| !line.contains(SLEEP))
            .collect::<Vec<_>>()
            .join("\n");
        let found = assert_ok!(
            "the run with a ban no entry names",
            refusals(&clippy, &data(), &[])
        );
        assert_matches!(
            "the first refusal, before the stale listed files",
            found.first(),
            Some(BannedCallLocations::BanWithNoEntry { ban, line })
                if ban == "sleep" && *line == 13
        );
    }

    #[test]
    fn a_file_listed_for_two_bans_that_loses_one_exception_is_refused_at_its_second_bans_line() {
        let data = data().replace(
            "{ path = \"crates/a/src/clock.rs\", reason = \"the one home for time\" },",
            "{ path = \"crates/a/src/clock.rs\", reason = \"the one home for time\" },\n    { path = \"crates/a/src/console.rs\", reason = \"also reads time\" },",
        );
        let found = assert_ok!(
            "the run with a file listed for two bans that lost one exception",
            refusals(
                &clippy(),
                &data,
                &[
                    (
                        "crates/a/src/console.rs",
                        &exception("console output", false)
                    ),
                    ("crates/a/src/clock.rs", &exception("real time", false)),
                ]
            )
        );
        // The real time entry for console.rs stands on line 11.
        assert_eq!(
            found,
            [BannedCallLocations::Stale {
                path: "crates/a/src/console.rs".to_owned(),
                ban: "real time".to_owned(),
                line: 11,
            }]
        );
    }

    #[test]
    fn a_file_listed_for_two_bans_passes_when_it_makes_both_exceptions() {
        let data = data().replace(
            "{ path = \"crates/a/src/clock.rs\", reason = \"the one home for time\" },",
            "{ path = \"crates/a/src/clock.rs\", reason = \"the one home for time\" },\n    { path = \"crates/a/src/console.rs\", reason = \"also reads time\" },",
        );
        let both = format!(
            "{}{}",
            exception("console output", false),
            exception("real time", false)
        );
        assert_eq!(
            assert_ok!(
                "the run with a file making both exceptions",
                refusals(
                    &clippy(),
                    &data,
                    &[
                        ("crates/a/src/console.rs", &both),
                        ("crates/a/src/clock.rs", &exception("real time", false))
                    ]
                )
            ),
            []
        );
    }

    /// Each form that names the lint, other than the accepted outer
    /// `#[expect]` with a reason, built so this file never holds the
    /// lint's name.
    fn bad_form(text: &str) -> String {
        hide(
            text,
            &[
                ("lint", "clippy::disallowed_m\u{65}thods"),
                ("all", "clippy::a\u{6c}l"),
                ("style", "clippy::st\u{79}le"),
            ],
        )
    }

    #[test]
    fn an_inner_expect_is_refused() {
        let found = with_extra(&bad_form("#![expect({lint}, reason = \"real time: x\")]\n"));
        assert_matches!(
            "the refusal of an inner expect",
            found.as_slice(),
            [BannedCallLocations::BadForm { line, form, .. }] if *line == 1 && form == "inner expect"
        );
    }

    #[test]
    fn an_inner_allow_is_refused() {
        let found = with_extra(&bad_form("#![allow({lint})]\n"));
        assert_matches!(
            "the refusal of an inner allow",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form == "inner allow"
        );
    }

    #[test]
    fn an_allow_is_refused() {
        let found = with_extra(&bad_form("#[allow({lint}, reason = \"real time: x\")]\n"));
        assert_matches!(
            "the refusal of an allow",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form == "allow"
        );
    }

    #[test]
    fn a_cfg_attr_wrapping_an_expect_is_refused() {
        let found = with_extra(&bad_form(
            "#[cfg_attr(all(), expect({lint}, reason = \"real time: x\"))]\n",
        ));
        assert_matches!(
            "the refusal of a cfg_attr expect",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form == "cfg_attr"
        );
    }

    #[test]
    fn an_expect_naming_a_group_is_refused() {
        let found = with_extra(&bad_form("#[expect({all}, reason = \"real time: x\")]\n"));
        assert_matches!(
            "the refusal of an expect naming a group",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form.contains(concat!("clippy::a", "ll"))
        );
    }

    #[test]
    fn an_allow_naming_a_group_is_refused() {
        let found = with_extra(&bad_form("#[allow({style})]\n"));
        assert_matches!(
            "the refusal of an allow naming a group",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form.contains(concat!("clippy::st", "yle"))
        );
    }

    #[test]
    fn an_expect_without_a_reason_naming_a_ban_is_refused() {
        let found = with_extra(&bad_form("#[expect({lint})]\n"));
        assert_matches!(
            "the refusal of an expect without a reason",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form.contains("without a reason")
        );
    }

    #[test]
    fn a_multi_line_exception_does_not_swallow_the_next_one() {
        let text = hide(
            "#[expect(\n    {lint},\n    reason = \"real time: x\"\n)]\n#[expect({lint}, reason = \"sleep: y\")]\n",
            &[("lint", "clippy::disallowed_m\u{65}thods")],
        );
        assert_eq!(
            exceptions_of(&text),
            [
                Exception::Known("real time".to_owned(), 1),
                Exception::Known("sleep".to_owned(), 5),
            ]
        );
    }

    #[test]
    fn a_clippy_entry_with_no_path_or_no_reason_is_an_error() {
        for clippy in [
            "disallowed-methods = [\n    { path = \"\", reason = \"console output: r\" },\n]\n",
            "disallowed-methods = [\n    { path = \"std::io::stdout\", reason = \"\" },\n]\n",
        ] {
            assert_matches!(
                "the run with a clippy entry with no path or no reason",
                refusals(clippy, &data(), &[]),
                Err(BannedCallLocationsError::BadEntry { .. })
            );
        }
    }

    /// The lint's path, spelled with an escape so this file never
    /// holds it in full.
    const LINT_TEXT: &str = "clippy::disallowed_m\u{65}thods";

    /// The lint's path with spaces around `::`.
    const LINT_SPACED: &str = concat!("clippy", " :: ", "disallowed_m\u{65}thods");

    #[test]
    fn an_allow_with_spaces_around_the_colons_is_refused() {
        let found = with_extra(&format!("#[allow({LINT_SPACED})]\n"));
        assert_matches!(
            "the refusal of an allow with spaces around the colons",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form == "allow"
        );
    }

    #[test]
    fn an_expect_with_a_space_between_hash_and_bracket_is_refused_when_unlisted() {
        let found = with_extra(&format!(
            "# [expect({LINT_TEXT}, reason = \"real time: x\")]\n"
        ));
        assert_matches!(
            "the refusal of an expect with a space between hash and bracket",
            found.as_slice(),
            [BannedCallLocations::BadForm { .. }]
        );
    }

    #[test]
    fn an_inner_expect_with_a_space_between_hash_and_bang_is_refused() {
        let found = with_extra(&format!(
            "# ![expect({LINT_TEXT}, reason = \"real time: x\")]\n"
        ));
        assert_matches!(
            "the refusal of an inner expect with a space between hash and bang",
            found.as_slice(),
            [BannedCallLocations::BadForm { .. }]
        );
    }

    #[test]
    fn a_slash_slash_inside_a_string_does_not_hide_an_allow_after_it() {
        let found = with_extra(&format!(
            "const S: &str = \"http://x\"; #[allow({LINT_TEXT})]\n"
        ));
        assert_matches!(
            "the refusal of an allow after a string holding a slash slash",
            found.as_slice(),
            [BannedCallLocations::BadForm { .. }]
        );
    }

    #[test]
    fn a_char_holding_a_quote_does_not_hide_an_allow_after_it() {
        let found = with_extra(&format!("const C: char = '\"'; #[allow({LINT_TEXT})]\n"));
        assert_matches!(
            "the refusal of an allow after a char holding a quote",
            found.as_slice(),
            [BannedCallLocations::BadForm { .. }]
        );
    }

    #[test]
    fn a_raw_string_holding_a_quote_does_not_hide_an_allow_after_it() {
        let found = with_extra(&format!(
            "const S: &str = r#\"a \" b\"#; #[allow({LINT_TEXT})]\n"
        ));
        assert_matches!(
            "the refusal of an allow after a raw string holding a quote",
            found.as_slice(),
            [BannedCallLocations::BadForm { .. }]
        );
    }

    #[test]
    fn a_quote_inside_a_block_comment_does_not_hide_an_allow_after_it() {
        let found = with_extra(&format!("/* \" */ #[allow({LINT_TEXT})]\n"));
        assert_matches!(
            "the refusal of an allow after a block comment holding a quote",
            found.as_slice(),
            [BannedCallLocations::BadForm { .. }]
        );
    }

    #[test]
    fn an_attribute_with_no_arguments_above_is_not_taken_for_the_lint_s() {
        let text = format!("#[test]\nfn t() {{\n    let _ = \"{LINT_TEXT}\";\n}}\n");
        assert_eq!(
            exceptions_of(&text),
            [Exception::BadForm {
                line: 3,
                form: "the lint named outside an attribute".to_owned()
            }]
        );
    }

    #[test]
    fn a_group_with_spaces_around_the_colons_is_refused() {
        let found = with_extra("#[allow(clippy :: a\u{6c}l)]\n");
        assert_matches!(
            "the refusal of an allow naming a spaced group",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form.contains(concat!("clippy::a", "ll"))
        );
    }

    #[test]
    fn a_cfg_attr_with_a_spaced_lint_is_refused() {
        let found = with_extra(&format!(
            "#[cfg_attr(all(), expect({LINT_SPACED}, reason = \"real time: x\"))]\n"
        ));
        assert_matches!(
            "the refusal of a cfg_attr with a spaced lint",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form == "cfg_attr"
        );
    }

    #[test]
    fn an_expect_with_an_escaped_quote_in_its_reason_is_accepted() {
        let text = format!("#[expect({LINT_TEXT}, reason = \"real time: a \\\" b\")]\n");
        assert_eq!(
            exceptions_of(&text),
            [Exception::Known("real time".to_owned(), 1)]
        );
    }

    #[test]
    fn a_longer_identifier_naming_the_lint_does_not_count() {
        assert_eq!(
            exceptions_of("#[allow(clippy::disallowed_m\u{65}thods_extra)]\n"),
            []
        );
        let spaced = "#[allow(clippy :: disallowed_m\u{65}thods)]\n";
        assert_eq!(
            exceptions_of(spaced),
            [Exception::BadForm {
                line: 1,
                form: "allow".to_owned()
            }]
        );
    }

    #[test]
    fn a_file_without_the_lint_passes() {
        let found = with_extra("fn main() {}\n");
        assert_eq!(found, []);
    }

    #[test]
    fn a_missing_data_file_is_an_error() {
        let dir = tree(&[(CLIPPY_FILE, &clippy())]);
        assert_matches!(
            "the run without the data file",
            run(dir.path()),
            Err(BannedCallLocationsError::Read(_))
        );
    }

    #[test]
    fn a_data_file_without_bans_is_an_error() {
        let err = assert_err!(
            "the run with a data file without bans",
            refusals(&clippy(), "", &[])
        );
        assert_matches!("the error", err, BannedCallLocationsError::Toml { .. });
        let empty = assert_err!(
            "the run with a data file with an empty ban list",
            refusals(&clippy(), "ban = []\n", &[])
        );
        assert_matches!("the error", empty, BannedCallLocationsError::EmptyBans);
    }

    #[test]
    fn a_data_file_with_an_unknown_key_is_an_error() {
        let err = assert_err!(
            "the run with an unknown top-level key",
            refusals(&clippy(), &format!("extra = 1\n{}", data()), &[])
        );
        assert_matches!("the error", err, BannedCallLocationsError::Toml { .. });
        let err2 = assert_err!(
            "the run with an unknown key in a ban",
            refusals(
                &clippy(),
                &data().replace("name = \"sleep\"", "name = \"sleep\"\npaths = []"),
                &[]
            )
        );
        assert_matches!("the error", err2, BannedCallLocationsError::Toml { .. });
    }

    #[test]
    fn a_file_entry_without_a_reason_is_an_error() {
        let err = assert_err!(
            "the run with a file entry without a reason",
            refusals(
                &clippy(),
                &data().replace(
                    "{ path = \"crates/a/src/clock.rs\", reason = \"the one home for time\" }",
                    "{ path = \"crates/a/src/clock.rs\" }"
                ),
                &[]
            )
        );
        assert_matches!("the error", err, BannedCallLocationsError::Toml { .. });
    }

    #[test]
    fn an_empty_name_or_reason_is_an_error() {
        assert_matches!(
            "the run with an empty ban name",
            refusals(
                &clippy(),
                &data().replace("name = \"sleep\"", "name = \"\""),
                &[]
            ),
            Err(BannedCallLocationsError::EmptyValue { .. })
        );
        assert_matches!(
            "the run with an empty reason",
            refusals(
                &clippy(),
                &data().replace("reason = \"the one home for time\"", "reason = \"\""),
                &[]
            ),
            Err(BannedCallLocationsError::EmptyValue { .. })
        );
    }

    #[test]
    fn a_duplicate_ban_name_is_an_error() {
        let err = assert_err!(
            "the run with two bans of one name",
            refusals(
                &clippy(),
                &data().replace("name = \"sleep\"", "name = \"real time\""),
                &[]
            )
        );
        assert_matches!(
            "the error",
            err,
            BannedCallLocationsError::DuplicateBan { ref name } if name == "real time"
        );
    }

    #[test]
    fn the_refusal_names_the_file_the_ban_and_the_data_file() {
        let refusal = BannedCallLocations::Unlisted {
            path: PathBuf::from("crates/a/src/main.rs"),
            line: 3,
            ban: "real time".to_owned(),
        };
        let refusal: Refusal = refusal.into();
        assert_contains!(
            "what the refusal says",
            "the real time ban",
            &refusal.what()
        );
        assert_contains!(
            "how the refusal says to fix it",
            "checks/banned-call-locations.toml",
            refusal.fix()
        );
    }

    #[test]
    fn an_allow_inside_a_macro_rules_body_is_refused() {
        let found = with_extra(&format!(
            "macro_rules! m {{ () => {{ #[allow({LINT_TEXT})] }} }}\n"
        ));
        assert_matches!(
            "the refusal of an allow inside a macro body",
            found.as_slice(),
            [BannedCallLocations::BadForm { .. }]
        );
        // The positive control: the accepted form on its own line, as
        // rustfmt lays it out, in the listed clock file, passes.
        assert_eq!(in_clock(&exception("real time", false)), []);
    }

    #[test]
    fn a_warn_is_refused() {
        let found = with_extra(&bad_form("#[warn({lint})]\n"));
        assert_matches!(
            "the refusal of a warn",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form == "warn"
        );
        assert_eq!(in_clock(&exception("real time", false)), []);
    }

    #[test]
    fn an_expect_with_an_extra_lint_is_refused() {
        let found = with_extra(&format!(
            "#[expect({LINT_TEXT}, clippy::other, reason = \"real time: x\")]\n"
        ));
        assert_matches!(
            "the refusal of an expect with an extra lint",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form.contains("list other than")
        );
        assert_eq!(in_clock(&exception("real time", false)), []);
    }

    #[test]
    fn an_expect_with_its_reason_first_passes_in_a_listed_file() {
        assert_eq!(
            in_clock(&format!(
                "#[expect(reason = \"real time: x\", {LINT_TEXT})]\n"
            )),
            []
        );
    }

    #[test]
    fn an_expect_with_a_trailing_comma_passes_in_a_listed_file() {
        assert_eq!(
            in_clock(&format!(
                "#[expect({LINT_TEXT}, reason = \"real time: x\",)]\n"
            )),
            []
        );
    }

    #[test]
    fn the_real_data_file_parses_with_three_bans() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../")
            .join(DATA_FILE);
        let text = std::fs::read_to_string(&path).expect("the real data file");
        let bans = assert_ok!("the real data file's bans", parse_bans(&text));
        assert_eq!(
            bans.iter().map(|ban| ban.name.as_str()).collect::<Vec<_>>(),
            ["console output", "real time", "sleep"]
        );
    }
}
