//! `banned-call-locations`: the files that may make an exception to a
//! banned call, and only those.
//!
//! `clippy.toml` bans calls by method path, with a reason saying what
//! to use instead. A file that must make such a call carries an
//! `#[expect]` of clippy's disallowed-methods lint, whose reason
//! starts with the ban's name, as `checks/banned-call-locations.toml`
//! spells it (`reason = "real time: ..."`). This check reads the bans
//! and their allowed files from that data file, and the method paths
//! from `clippy.toml`, and refuses an exception in a file the data
//! file does not list for its ban, a listed file that no longer makes
//! the exception, a `clippy.toml` entry no ban claims and a ban that
//! names a path `clippy.toml` does not ban, so the two never drift.
//!
//! It reads the whole tree, not just the files a hook staged: a stale
//! entry is a fact about a file this run may not have been given, so a
//! subset run must never refuse it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use check_engine::{Place, Refusal};
use thiserror::Error;

use crate::files::{self, ReadError};

/// The data file that holds the bans and their allowed files.
pub(crate) const DATA_FILE: &str = "checks/banned-call-locations.toml";
/// Clippy's settings, which hold the banned method paths.
const CLIPPY_FILE: &str = "clippy.toml";

/// The lint every exception to a ban names, spelled in pieces so this
/// file does not hold it.
const LINT: &str = concat!("clippy", "::", "disallowed_methods");

/// A ban: its name, the method paths it bans and the files allowed to
/// make an exception to it. A path or a file carries the line it
/// stands on in [`DATA_FILE`].
#[derive(Debug, PartialEq, Eq)]
struct Ban {
    name: String,
    paths: Vec<(String, usize)>,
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
    /// A `clippy.toml` entry no ban claims.
    Unclaimed {
        /// The banned method path.
        path: String,
        /// The line of the entry in `clippy.toml`, from 1.
        line: usize,
    },
    /// A ban names a method path `clippy.toml` does not ban.
    MissingInClippy {
        /// The ban that names it.
        ban: String,
        /// The method path.
        path: String,
        /// The line of the entry in the data file, from 1.
        line: usize,
    },
    /// Two bans claim the same method path.
    DuplicateClaim {
        /// The ban that claims it second.
        ban: String,
        /// The method path.
        path: String,
        /// The line of the entry in the data file, from 1.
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
            Self::Unlisted { path, line, .. } | Self::UnknownBan { path, line, .. } => {
                Place::Line(path.clone(), *line)
            }
            Self::Stale { line, .. } => Place::Line(PathBuf::from(DATA_FILE), *line),
            Self::Unclaimed { line, .. } => Place::Line(PathBuf::from(CLIPPY_FILE), *line),
            Self::MissingInClippy { line, .. } | Self::DuplicateClaim { line, .. } => {
                Place::Line(PathBuf::from(DATA_FILE), *line)
            }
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
            Self::Stale { path, ban, .. } => format!(
                "{path} is listed for the {ban} ban in {DATA_FILE}, but no longer makes an exception for it."
            ),
            Self::Unclaimed { path, .. } => {
                format!("clippy.toml bans {path}, but no ban in {DATA_FILE} claims it.")
            }
            Self::MissingInClippy { ban, path, .. } => format!(
                "the {ban} ban in {DATA_FILE} names {path}, but clippy.toml does not ban it."
            ),
            Self::DuplicateClaim { ban, path, .. } => format!(
                "the {ban} ban in {DATA_FILE} claims {path}, which another ban already claims."
            ),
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
            Self::Stale { .. } => {
                format!("Remove the file from {DATA_FILE}, or restore its exception.")
            }
            Self::Unclaimed { .. } => {
                format!("Claim the path in a ban in {DATA_FILE}, or drop it from clippy.toml.")
            }
            Self::MissingInClippy { .. } => {
                format!("Ban the path in clippy.toml, or drop it from {DATA_FILE}.")
            }
            Self::DuplicateClaim { .. } => {
                format!("Claim each path in one ban only, in {DATA_FILE}.")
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
    /// A file is not TOML.
    #[error("{path} is not TOML: {source}", path = .path.display())]
    Toml {
        /// The file.
        path: PathBuf,
        /// What the parser said.
        source: toml::de::Error,
    },
    /// The data file has no `[[ban]]` table.
    #[error("{DATA_FILE} has no [[ban]] table")]
    NoBans,
    /// The data file holds no ban.
    #[error("{DATA_FILE} has no ban")]
    EmptyBans,
    /// The data file has a top-level key other than `ban`.
    #[error("{DATA_FILE} has a top-level key other than ban: {key}")]
    UnexpectedKey {
        /// The key.
        key: String,
    },
    /// A ban's name is missing or not a non-empty string.
    #[error("{DATA_FILE} has a ban with no name")]
    BadName,
    /// A ban's `paths` is missing, empty or not a list of non-empty
    /// strings.
    #[error("{DATA_FILE} has a ban with no paths")]
    BadPaths,
    /// A ban's `files` is missing or not a list of non-empty strings.
    #[error("{DATA_FILE} has a ban with no files list")]
    BadFiles,
    /// Two bans share a name.
    #[error("{DATA_FILE} has two bans named {name}")]
    DuplicateBan {
        /// The name.
        name: String,
    },
    /// `clippy.toml` has no `disallowed-methods` list.
    #[error("{CLIPPY_FILE} has no disallowed-methods list")]
    NoDisallowed,
    /// A `disallowed-methods` entry has no path.
    #[error("{CLIPPY_FILE} has a disallowed-methods entry with no path")]
    BadEntry,
}

/// Check the whole tree under `root`.
///
/// # Errors
///
/// Fails when `clippy.toml` or the data file cannot be read or is not
/// TOML in the shape this check reads, or a Rust file cannot be read.
pub(crate) fn run(root: &Path) -> Result<Vec<BannedCallLocations>, BannedCallLocationsError> {
    let clippy_text = check_engine::files::read(root, Path::new(CLIPPY_FILE))?;
    let clippy_paths = parse_clippy(&clippy_text)?;
    let data_text = check_engine::files::read(root, Path::new(DATA_FILE))?;
    let bans = parse_bans(&data_text)?;
    let mut refusals = cross_check(&bans, &clippy_paths);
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
                Exception::NoReason(line) => {
                    refusals.push(BannedCallLocations::UnknownBan {
                        path: path.clone(),
                        line,
                        ban: "(no reason)".to_owned(),
                    });
                }
            }
        }
    }
    for ban in &bans {
        for (file, line) in &ban.files {
            if !seen.contains(&(ban.name.clone(), file.clone())) {
                refusals.push(BannedCallLocations::Stale {
                    path: file.clone(),
                    ban: ban.name.clone(),
                    line: *line,
                });
            }
        }
    }
    Ok(refusals)
}

/// The `clippy.toml` entries and their lines, as `(path, line)`.
fn parse_clippy(text: &str) -> Result<Vec<(String, usize)>, BannedCallLocationsError> {
    let table: toml::Table = text
        .parse()
        .map_err(|source| BannedCallLocationsError::Toml {
            path: PathBuf::from(CLIPPY_FILE),
            source,
        })?;
    let entries = table
        .get("disallowed-methods")
        .and_then(toml::Value::as_array)
        .ok_or(BannedCallLocationsError::NoDisallowed)?;
    let mut raw_paths = Vec::new();
    for entry in entries {
        let path = entry
            .get("path")
            .and_then(toml::Value::as_str)
            .filter(|path| !path.is_empty())
            .ok_or(BannedCallLocationsError::BadEntry)?;
        raw_paths.push(path.to_owned());
    }
    Ok(lined(text, &raw_paths, 0, text.len()).0)
}

/// The bans of the data file, with each path and file's line in it.
fn parse_bans(text: &str) -> Result<Vec<Ban>, BannedCallLocationsError> {
    let table: toml::Table = text
        .parse()
        .map_err(|source| BannedCallLocationsError::Toml {
            path: PathBuf::from(DATA_FILE),
            source,
        })?;
    for key in table.keys() {
        if key != "ban" {
            return Err(BannedCallLocationsError::UnexpectedKey { key: key.clone() });
        }
    }
    let raw = table
        .get("ban")
        .and_then(toml::Value::as_array)
        .ok_or(BannedCallLocationsError::NoBans)?;
    if raw.is_empty() {
        return Err(BannedCallLocationsError::EmptyBans);
    }
    let mut bans: Vec<Ban> = Vec::new();
    let sections: Vec<usize> = text
        .match_indices("[[ban]]")
        .map(|(index, _)| index)
        .collect();
    for (index, entry) in raw.iter().enumerate() {
        let name = entry
            .get("name")
            .and_then(toml::Value::as_str)
            .filter(|name| !name.is_empty())
            .ok_or(BannedCallLocationsError::BadName)?;
        if bans.iter().any(|ban| ban.name == *name) {
            return Err(BannedCallLocationsError::DuplicateBan {
                name: name.to_owned(),
            });
        }
        let paths = strings(entry.get("paths")).ok_or(BannedCallLocationsError::BadPaths)?;
        if paths.is_empty() {
            return Err(BannedCallLocationsError::BadPaths);
        }
        let files = strings(entry.get("files")).ok_or(BannedCallLocationsError::BadFiles)?;
        // Each list's values are searched from this ban's own header
        // up to the next header, past the value found before it in
        // the same list, so a value listed for two bans gets the
        // line of its own listing. The lists are searched on their
        // own, so a ban that writes `files` before `paths` still
        // finds each entry in its own place.
        let start = sections.get(index).copied().unwrap_or(0);
        let end = sections.get(index + 1).copied().unwrap_or(text.len());
        let (paths, _) = lined(text, &paths, start, end);
        let (files, _) = lined(text, &files, start, end);
        bans.push(Ban {
            name: name.to_owned(),
            paths,
            files,
        });
    }
    Ok(bans)
}

/// The strings of a list value, or `None` when it is no list of
/// non-empty strings.
fn strings(value: Option<&toml::Value>) -> Option<Vec<String>> {
    let list = value?.as_array()?;
    let mut out = Vec::new();
    for item in list {
        out.push(item.as_str()?.to_owned());
        if out.last().is_some_and(String::is_empty) {
            return None;
        }
    }
    Some(out)
}

/// The values' lines in `text`, searching from byte `start` up to
/// byte `end` and past each value found, so a value listed twice
/// gets each listing's own line. Returns the lined values and the
/// byte just past the last one.
fn lined(text: &str, values: &[String], start: usize, end: usize) -> (Vec<(String, usize)>, usize) {
    let mut cursor = start;
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        let (line, next) = line_of_from(text, cursor, end, &format!("\"{value}\""));
        cursor = next;
        out.push((value.clone(), line));
    }
    (out, cursor)
}

/// The line of `needle` at or after byte `start` and before byte
/// `end`, from 1, and the byte just past it. A needle not found
/// keeps `start` and reports line 1.
fn line_of_from(text: &str, start: usize, end: usize, needle: &str) -> (usize, usize) {
    text.get(start..end)
        .and_then(|rest| rest.find(needle))
        .map_or((1, start), |at| {
            let line = text.get(..start + at).map_or(0, |prefix| {
                prefix.bytes().filter(|byte| *byte == b'\n').count()
            }) + 1;
            (line, start + at + needle.len())
        })
}

/// The drift between the bans and `clippy.toml`: a path claimed by two
/// bans, a ban path `clippy.toml` does not ban, and a `clippy.toml`
/// path no ban claims.
fn cross_check(bans: &[Ban], clippy_paths: &[(String, usize)]) -> Vec<BannedCallLocations> {
    let mut refusals = Vec::new();
    let mut claimed: BTreeMap<String, String> = BTreeMap::new();
    for ban in bans {
        for (path, line) in &ban.paths {
            if claimed.contains_key(path) {
                refusals.push(BannedCallLocations::DuplicateClaim {
                    ban: ban.name.clone(),
                    path: path.clone(),
                    line: *line,
                });
            } else {
                claimed.insert(path.clone(), ban.name.clone());
            }
        }
    }
    let in_clippy: BTreeSet<&str> = clippy_paths.iter().map(|(path, _)| path.as_str()).collect();
    for ban in bans {
        for (path, line) in &ban.paths {
            if !in_clippy.contains(path.as_str()) {
                refusals.push(BannedCallLocations::MissingInClippy {
                    ban: ban.name.clone(),
                    path: path.clone(),
                    line: *line,
                });
            }
        }
    }
    for (path, line) in clippy_paths {
        if !claimed.contains_key(path) {
            refusals.push(BannedCallLocations::Unclaimed {
                path: path.clone(),
                line: *line,
            });
        }
    }
    refusals
}

/// One `#[expect]` of the disallowed-methods lint in a file.
#[derive(Debug)]
enum Exception {
    /// Its reason names a ban.
    Known(String, usize),
    /// Its reason is missing.
    NoReason(usize),
}

/// Each `#[expect]` of the lint in `text`, at its first line. An
/// attribute spans lines up to its closing `)]`.
fn exceptions(text: &str) -> Vec<Exception> {
    let mut found = Vec::new();
    let mut rest = text;
    let mut offset = 0;
    while let Some(at) = rest.find("#[expect") {
        let line = text.get(..offset + at).unwrap_or(text).lines().count() + 1;
        let after = rest.get(at..).unwrap_or(rest);
        let end = after.find(")]").map_or(after.len(), |close| close + 2);
        let attribute = after.get(..end).unwrap_or(after);
        if attribute.contains(LINT) {
            found.push(reason(attribute).map_or_else(
                || Exception::NoReason(line),
                |ban| Exception::Known(ban, line),
            ));
        }
        offset += at + end;
        rest = after.get(end..).unwrap_or("");
    }
    found
}

/// The ban an exception's reason names: the text before its first
/// colon, or `None` when it has no reason.
fn reason(attribute: &str) -> Option<String> {
    let rest = attribute.split_once("reason = \"")?.1;
    let text = rest.split_once('"')?.0;
    Some(
        text.split_once(": ")
            .map_or_else(|| text.to_owned(), |(ban, _)| ban.to_owned()),
    )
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
            "disallowed-methods = [\n    { path = \"std::io::stdout\", reason = \"r\" },\n    { path = \"std::time::Instant::now\", reason = \"r\" },\n    { path = \"{sleep}\", reason = \"r\" },\n]\n",
            &[("sleep", SLEEP)],
        )
    }

    fn data() -> String {
        hide(
            "[[ban]]\nname = \"console output\"\npaths = [\"std::io::stdout\"]\nfiles = [\"crates/a/src/console.rs\"]\n\n[[ban]]\nname = \"real time\"\npaths = [\"std::time::Instant::now\"]\nfiles = [\"crates/a/src/clock.rs\"]\n\n[[ban]]\nname = \"sleep\"\npaths = [\"{sleep}\"]\nfiles = []\n",
            &[("sleep", SLEEP)],
        )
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

    #[test]
    fn listed_files_with_exceptions_pass() {
        assert_eq!(
            assert_ok!(
                "the run with listed exceptions",
                refusals(
                    &clippy(),
                    &data(),
                    &[
                        (
                            "crates/a/src/console.rs",
                            &exception("console output", true)
                        ),
                        ("crates/a/src/clock.rs", &exception("real time", false)),
                    ]
                )
            ),
            []
        );
    }

    #[test]
    fn an_exception_in_an_unlisted_file_is_refused() {
        let found = assert_ok!(
            "the run with an exception in another module",
            refusals(
                &clippy(),
                &data(),
                &[
                    (
                        "crates/a/src/console.rs",
                        &exception("console output", false)
                    ),
                    ("crates/a/src/clock.rs", &exception("real time", false)),
                    ("crates/a/src/main.rs", &exception("real time", true)),
                ]
            )
        );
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
        // The clock entry stands on line 9 of DATA.
        assert_eq!(
            found,
            [BannedCallLocations::Stale {
                path: "crates/a/src/clock.rs".to_owned(),
                ban: "real time".to_owned(),
                line: 9,
            }]
        );
    }

    #[test]
    fn a_sleep_exception_is_refused_wherever_it_is() {
        let found = assert_ok!(
            "the run with a sleep exception",
            refusals(
                &clippy(),
                &data(),
                &[
                    (
                        "crates/a/src/console.rs",
                        &exception("console output", false)
                    ),
                    ("crates/a/src/clock.rs", &exception("real time", false)),
                    ("crates/a/src/main.rs", &exception("sleep", false)),
                ]
            )
        );
        assert_matches!(
            "the refusal of a sleep exception",
            found.as_slice(),
            [BannedCallLocations::Unlisted { ban, .. }] if ban == "sleep"
        );
    }

    #[test]
    fn an_exception_naming_no_ban_is_refused() {
        let text = hide(
            "#[expect({lint}, reason = \"a reason\")]\n",
            &[("lint", "clippy::disallowed_m\u{65}thods")],
        );
        let found = assert_ok!(
            "the run with an exception naming no ban",
            refusals(
                &clippy(),
                &data(),
                &[
                    (
                        "crates/a/src/console.rs",
                        &exception("console output", false)
                    ),
                    ("crates/a/src/clock.rs", &exception("real time", false)),
                    ("crates/a/src/main.rs", &text),
                ]
            )
        );
        assert_matches!(
            "the refusal of an exception naming no ban",
            found.as_slice(),
            [BannedCallLocations::UnknownBan { ban, .. }] if ban == "a reason"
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
    fn a_clippy_entry_no_ban_claims_is_refused() {
        let data = data()
            .split("\n\n[[ban]]\nname = \"sleep\"")
            .next()
            .unwrap()
            .to_owned();
        let found = assert_ok!(
            "the run with an unclaimed clippy entry",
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
        assert_matches!(
            "the refusal of an unclaimed clippy entry",
            found.as_slice(),
            [BannedCallLocations::Unclaimed { path, .. }] if path == SLEEP
        );
    }

    #[test]
    fn a_ban_path_clippy_does_not_ban_is_refused() {
        let clippy = clippy().replace(SLEEP, "std::thread::yield_now");
        let found = assert_ok!(
            "the run with a ban path clippy does not ban",
            refusals(
                &clippy,
                &data(),
                &[
                    (
                        "crates/a/src/console.rs",
                        &exception("console output", false)
                    ),
                    ("crates/a/src/clock.rs", &exception("real time", false)),
                ]
            )
        );
        assert_matches!(
            "the refusals of a ban path clippy does not ban",
            found.as_slice(),
            [
                BannedCallLocations::MissingInClippy { .. },
                BannedCallLocations::Unclaimed { .. }
            ]
        );
    }

    #[test]
    fn a_ban_with_files_before_paths_stales_at_its_files_line() {
        let data = data().replace(
            "name = \"real time\"\npaths = [\"std::time::Instant::now\"]\nfiles = [\"crates/a/src/clock.rs\"]",
            "name = \"real time\"\nfiles = [\"crates/a/src/clock.rs\"]\npaths = [\"std::time::Instant::now\"]",
        );
        let found = assert_ok!(
            "the run with files before paths and a listed file that lost its exception",
            refusals(
                &clippy(),
                &data,
                &[(
                    "crates/a/src/console.rs",
                    &exception("console output", false)
                )]
            )
        );
        // The clock entry stands on line 8, not on line 1, where the
        // file's search would fall back when it starts past it.
        assert_eq!(
            found,
            [BannedCallLocations::Stale {
                path: "crates/a/src/clock.rs".to_owned(),
                ban: "real time".to_owned(),
                line: 8,
            }]
        );
    }

    #[test]
    fn a_ban_claimed_twice_is_refused_at_its_own_line() {
        let data = data().replace(
            "name = \"real time\"\npaths = [\"std::time::Instant::now\"]",
            "name = \"real time\"\npaths = [\"std::time::Instant::now\", \"std::io::stdout\"]",
        );
        let found = assert_ok!(
            "the run with a path claimed twice",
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
        // The second claim stands on line 8, not on line 3, where the
        // console output ban first claims the path.
        assert_eq!(
            found,
            [BannedCallLocations::DuplicateClaim {
                ban: "real time".to_owned(),
                path: "std::io::stdout".to_owned(),
                line: 8,
            }]
        );
    }

    /// `data` with `console.rs` also listed for the real time ban, on
    /// line 11.
    fn data_with_console_listed_twice() -> String {
        data().replace(
            "files = [\"crates/a/src/clock.rs\"]",
            "files = [\n    \"crates/a/src/clock.rs\",\n    \"crates/a/src/console.rs\",\n]",
        )
    }

    #[test]
    fn a_file_listed_for_two_bans_that_loses_one_exception_is_refused_at_its_second_bans_line() {
        let found = assert_ok!(
            "the run with a file listed for two bans that lost one exception",
            refusals(
                &clippy(),
                &data_with_console_listed_twice(),
                &[
                    (
                        "crates/a/src/console.rs",
                        &exception("console output", false)
                    ),
                    ("crates/a/src/clock.rs", &exception("real time", false)),
                ]
            )
        );
        // The real time entry for console.rs stands on line 11, not on
        // line 4, where the console output ban first lists it.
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
                    &data_with_console_listed_twice(),
                    &[
                        ("crates/a/src/console.rs", &both),
                        ("crates/a/src/clock.rs", &exception("real time", false))
                    ]
                )
            ),
            []
        );
    }

    #[test]
    fn a_duplicate_clippy_entry_is_refused_at_each_entries_own_line() {
        let clippy = clippy().replace(
            "]\n",
            &format!("    {{ path = \"{SLEEP}\", reason = \"r\" }},\n]\n"),
        );
        let data = data()
            .split("\n\n[[ban]]\nname = \"sleep\"")
            .next()
            .unwrap()
            .to_owned();
        let found = assert_ok!(
            "the run with the sleep entry twice and no sleep ban",
            refusals(
                &clippy,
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
        assert_eq!(
            found,
            [
                BannedCallLocations::Unclaimed {
                    path: SLEEP.to_owned(),
                    line: 4,
                },
                BannedCallLocations::Unclaimed {
                    path: SLEEP.to_owned(),
                    line: 5,
                },
            ]
        );
    }

    #[test]
    fn an_exception_without_a_reason_is_at_its_first_line() {
        let text = hide(
            "// first\n#[expect({lint})]\nfn f() {}\n",
            &[("lint", "clippy::disallowed_m\u{65}thods")],
        );
        match exceptions(&text).as_slice() {
            [Exception::NoReason(line)] => assert_eq!(*line, 2),
            _ => panic!(
                "one exception without a reason, not {:?}",
                exceptions(&text)
            ),
        }
    }

    #[test]
    fn a_multi_line_exception_does_not_swallow_the_next_one() {
        let text = hide(
            "#[expect(\n    {lint},\n    reason = \"real time: x\"\n)]\n#[expect({lint}, reason = \"sleep: y\")]\n",
            &[("lint", "clippy::disallowed_m\u{65}thods")],
        );
        let found = exceptions(&text);
        assert_eq!(found.len(), 2);
        match found.as_slice() {
            [
                Exception::Known(first, first_line),
                Exception::Known(second, second_line),
            ] => {
                assert_eq!(first, "real time");
                assert_eq!(*first_line, 1);
                assert_eq!(second, "sleep");
                assert_eq!(*second_line, 5);
            }
            _ => panic!("two exceptions, not {found:?}"),
        }
    }

    #[test]
    fn an_exception_at_the_end_without_its_close_still_counts() {
        let text = hide(
            "#[expect(\n    {lint}, reason = \"real time: x\"\n",
            &[("lint", "clippy::disallowed_m\u{65}thods")],
        );
        let found = exceptions(&text);
        assert_eq!(found.len(), 1);
        match found.as_slice() {
            [Exception::Known(ban, line)] => {
                assert_eq!(ban, "real time");
                assert_eq!(*line, 1);
            }
            _ => panic!("one exception, not {found:?}"),
        }
    }

    #[test]
    fn a_file_without_the_lint_passes() {
        assert_eq!(
            assert_ok!(
                "the run with a plain file",
                refusals(
                    &clippy(),
                    &data(),
                    &[
                        (
                            "crates/a/src/console.rs",
                            &exception("console output", false)
                        ),
                        ("crates/a/src/clock.rs", &exception("real time", false)),
                        ("crates/a/src/main.rs", "fn main() {}\n"),
                    ]
                )
            ),
            []
        );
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
        assert_matches!("the error", err, BannedCallLocationsError::NoBans);
        let empty = assert_err!(
            "the run with a data file with an empty ban list",
            refusals(&clippy(), "ban = []\n", &[])
        );
        assert_matches!("the error", empty, BannedCallLocationsError::EmptyBans);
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
