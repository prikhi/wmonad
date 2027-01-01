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
use std::str::FromStr;

use check_engine::{Place, Refusal};
use proc_macro2::{Delimiter, Group, Literal, TokenStream, TokenTree};
use serde::Deserialize;
use thiserror::Error;

use crate::files::{self, ReadError};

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
    /// A Rust file that does not lex, so its attributes cannot be
    /// read.
    Unlexable {
        /// The file, from the root.
        path: PathBuf,
        /// What the lexer said.
        message: String,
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
            Self::Unlexable { path, .. } => Place::File(path.clone()),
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
            Self::Unlexable { path, message } => {
                format!("{} does not lex as Rust: {message}", path.display())
            }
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
            Self::Unlexable { .. } => {
                "Fix the file so it lexes as Rust, then rerun the check.".to_owned()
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

/// `clippy.toml`, as far as this check reads it.
#[derive(Debug, Deserialize)]
struct ClippyFile {
    #[serde(rename = "disallowed-methods")]
    methods: Vec<toml::Spanned<EntryRaw>>,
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
        let found = match exceptions(&text) {
            Ok(found) => found,
            Err(err) => {
                refusals.push(BannedCallLocations::Unlexable {
                    path: path.clone(),
                    message: err.to_string(),
                });
                continue;
            }
        };
        for exception in found {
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

/// Each place that names the lint or a group holding it in `text`, at
/// its first line.
///
/// The file is lexed as Rust tokens, never read as text, so strings,
/// char literals, raw strings and comments hold no attribute, and
/// whitespace between tokens hides nothing. Every token tree is
/// walked, groups and macro bodies included, and `#` then a bracket
/// group, or `#` `!` then a bracket group, is an attribute. A doc
/// comment lexes as a `doc` attribute holding a string literal,
/// which names no path.
///
/// # Errors
///
/// Fails with the lexer's error when `text` does not lex.
fn exceptions(text: &str) -> Result<Vec<Exception>, proc_macro2::LexError> {
    let mut found = Vec::new();
    collect(TokenStream::from_str(text)?, &mut found);
    Ok(found)
}

/// Walk a token stream, collecting each attribute that names the
/// lint or a group holding it. Every group is walked, so an
/// attribute inside a macro body counts too.
fn collect(stream: TokenStream, found: &mut Vec<Exception>) {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    let mut i = 0;
    while i < trees.len() {
        if let Some((inner, group)) = attribute_at(&trees, i) {
            let line = trees[i].span().start().line;
            if let Some(exception) = classify(group.stream(), inner, line) {
                found.push(exception);
            }
            collect(group.stream(), found);
            i += 2 + usize::from(inner);
            continue;
        }
        if let TokenTree::Group(group) = &trees[i] {
            collect(group.stream(), found);
        }
        i += 1;
    }
}

/// The bracket group of the attribute at `i`, and whether it is
/// inner, when `#` at `i` is followed, with an optional `!`
/// between, by a bracket group.
fn attribute_at(trees: &[TokenTree], i: usize) -> Option<(bool, Group)> {
    let TokenTree::Punct(punct) = &trees[i] else {
        return None;
    };
    if punct.as_char() != '#' {
        return None;
    }
    if let Some(TokenTree::Group(group)) = trees.get(i + 1) {
        if group.delimiter() == Delimiter::Bracket {
            return Some((false, group.clone()));
        }
        return None;
    }
    let TokenTree::Punct(bang) = trees.get(i + 1)? else {
        return None;
    };
    if bang.as_char() != '!' {
        return None;
    }
    let TokenTree::Group(group) = trees.get(i + 2)? else {
        return None;
    };
    (group.delimiter() == Delimiter::Bracket).then(|| (true, group.clone()))
}

/// What an attribute that names the lint or a group holding it is:
/// an accepted outer `#[expect]` with a reason, or the form it took.
/// `None` when it names neither.
fn classify(stream: TokenStream, inner: bool, line: usize) -> Option<Exception> {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    let group = first_group(&trees);
    if group.is_none() && !names_lint(&trees) {
        return None;
    }
    let first = trees.first().and_then(ident_of).unwrap_or_default();
    if let Some(group) = group {
        return Some(Exception::BadForm {
            line,
            form: format!("{first} naming the clippy::{group} group"),
        });
    }
    if first != "expect" || inner {
        let form = if inner {
            format!("inner {first}")
        } else if first == "cfg_attr" {
            "cfg_attr".to_owned()
        } else if first.is_empty() {
            "attribute".to_owned()
        } else {
            first
        };
        return Some(Exception::BadForm { line, form });
    }
    match expect_ban(&trees) {
        Ok(ban) => Some(Exception::Known(ban, line)),
        Err(ExpectFault::NoReason) => Some(Exception::BadForm {
            line,
            form: "expect without a reason naming a ban".to_owned(),
        }),
        Err(ExpectFault::Other) => Some(Exception::BadForm {
            line,
            form: "expect with a list other than the lint and a reason".to_owned(),
        }),
    }
}

/// Whether an `expect` is accepted: a parenthesized list of that
/// one lint and a `reason` string literal starting with a ban's
/// name and `: `.
fn expect_ban(trees: &[TokenTree]) -> Result<String, ExpectFault> {
    let [TokenTree::Ident(_), TokenTree::Group(group)] = trees else {
        return Err(ExpectFault::NoReason);
    };
    if group.delimiter() != Delimiter::Parenthesis {
        return Err(ExpectFault::NoReason);
    }
    let items: Vec<Vec<TokenTree>> = group
        .stream()
        .into_iter()
        .collect::<Vec<_>>()
        .split(|tree| matches!(tree, TokenTree::Punct(punct) if punct.as_char() == ','))
        .map(|part: &[TokenTree]| part.to_vec())
        .collect();
    let mut lint = false;
    let mut reason: Option<String> = None;
    for item in &items {
        if item.is_empty() {
            continue;
        }
        if is_lint_path(item) {
            lint = true;
        } else if let Some(value) = reason_item(item) {
            reason = Some(value);
        } else if is_reason_item(item) {
            // A reason whose value is no string literal.
            reason = None;
        } else {
            return Err(ExpectFault::Other);
        }
    }
    if reason.is_none() {
        return Err(ExpectFault::NoReason);
    }
    if !lint || items.iter().filter(|item| !item.is_empty()).count() != 2 {
        return Err(ExpectFault::Other);
    }
    reason
        .and_then(|value| value.split_once(": ").map(|(ban, _)| ban.to_owned()))
        .filter(|ban| !ban.is_empty())
        .ok_or(ExpectFault::NoReason)
}

/// Why an `expect` is not accepted.
#[derive(Debug, PartialEq, Eq)]
enum ExpectFault {
    /// No reason naming a ban.
    NoReason,
    /// A list other than the lint and a reason.
    Other,
}

/// Whether `item` is exactly the lint's path.
fn is_lint_path(item: &[TokenTree]) -> bool {
    let [first, colon, colon2, second] = item else {
        return false;
    };
    ident_of(first).as_deref() == Some(CLIPPY)
        && is_colon(colon)
        && is_colon(colon2)
        && ident_of(second).as_deref() == Some(DISALLOWED)
}

/// Whether `item` is a `reason = ...` entry, whatever its value.
fn is_reason_item(item: &[TokenTree]) -> bool {
    let [name, equals, _value] = item else {
        return false;
    };
    ident_of(name).as_deref() == Some("reason")
        && matches!(equals, TokenTree::Punct(punct) if punct.as_char() == '=')
}

/// The value of a `reason = "..."` entry, or `None` when the entry
/// is not one or its value is no string literal.
fn reason_item(item: &[TokenTree]) -> Option<String> {
    let [name, equals, TokenTree::Literal(literal)] = item else {
        return None;
    };
    if ident_of(name).as_deref() != Some("reason")
        || !matches!(equals, TokenTree::Punct(punct) if punct.as_char() == '=')
    {
        return None;
    }
    string_value(literal)
}

/// The value of a string literal, or `None` when `literal` is no
/// string literal: byte strings, char literals and numbers hold no
/// reason.
fn string_value(literal: &Literal) -> Option<String> {
    let text = literal.to_string();
    if let Some(quoted) = text.strip_prefix('"') {
        return unescape(quoted.strip_suffix('"')?);
    }
    let rest = text.strip_prefix('r')?;
    let hashes = rest.bytes().take_while(|byte| *byte == b'#').count();
    let inner = rest.get(hashes..)?.strip_prefix('"')?;
    let suffix = format!("\"{}", "#".repeat(hashes));
    inner.strip_suffix(&suffix).map(str::to_owned)
}

/// The value of a quoted string's text, with its escapes read.
fn unescape(quoted: &str) -> Option<String> {
    let mut value = String::with_capacity(quoted.len());
    let mut chars = quoted.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            value.push(ch);
            continue;
        }
        match chars.next()? {
            'n' => value.push('\n'),
            'r' => value.push('\r'),
            't' => value.push('\t'),
            '\\' => value.push('\\'),
            '"' => value.push('"'),
            '\'' => value.push('\''),
            '0' => value.push('\0'),
            'x' => {
                let byte =
                    u8::from_str_radix(&format!("{}{}", chars.next()?, chars.next()?), 16).ok()?;
                value.push(char::from(byte));
            }
            'u' => {
                if chars.next()? != '{' {
                    return None;
                }
                let mut digits = String::new();
                for digit in chars.by_ref() {
                    if digit == '}' {
                        break;
                    }
                    digits.push(digit);
                }
                value.push(char::from_u32(u32::from_str_radix(&digits, 16).ok()?)?);
            }
            '\n' => skip_continuation(&mut chars, &mut value),
            '\r' if chars.next() == Some('\n') => skip_continuation(&mut chars, &mut value),
            _ => return None,
        }
    }
    Some(value)
}

/// A line continuation in a string: the newline is gone, and the
/// whitespace after it goes too, up to the next real character.
fn skip_continuation(chars: &mut std::str::Chars<'_>, value: &mut String) {
    for next in chars.by_ref() {
        if !next.is_whitespace() {
            value.push(next);
            break;
        }
    }
}

/// Whether `tree` is a `:` punctuation.
fn is_colon(tree: &TokenTree) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == ':')
}

/// The name of an identifier, without a raw identifier's `r#`.
fn ident_of(tree: &TokenTree) -> Option<String> {
    if let TokenTree::Ident(ident) = tree {
        let text = ident.to_string();
        Some(text.strip_prefix("r#").unwrap_or(&text).to_owned())
    } else {
        None
    }
}

/// Whether any token tree in `trees`, groups included, is the
/// lint's path.
fn names_lint(trees: &[TokenTree]) -> bool {
    trees.windows(4).any(is_lint_path)
        || trees.iter().any(|tree| match tree {
            TokenTree::Group(group) => names_lint(&group.stream().into_iter().collect::<Vec<_>>()),
            _ => false,
        })
}

/// The first group holding the lint that `trees`, groups included,
/// names, as its second segment, or `None`.
fn first_group(trees: &[TokenTree]) -> Option<String> {
    for window in trees.windows(4) {
        if let Some(name) = group_name(window) {
            return Some(name);
        }
    }
    trees.iter().find_map(|tree| match tree {
        TokenTree::Group(group) => first_group(&group.stream().into_iter().collect::<Vec<_>>()),
        _ => None,
    })
}

/// The second segment of a `clippy :: name` path in `window`, when
/// `name` is a group holding the lint.
fn group_name(window: &[TokenTree]) -> Option<String> {
    let [first, colon, colon2, second] = window else {
        return None;
    };
    if ident_of(first).as_deref() != Some(CLIPPY) || !is_colon(colon) || !is_colon(colon2) {
        return None;
    }
    let second = ident_of(second)?;
    GROUPS.contains(&second.as_str()).then_some(second)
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

    /// The exceptions in `text`, which lexes.
    #[track_caller]
    fn exceptions_of(text: &str) -> Vec<Exception> {
        assert_ok!("the exceptions in the text", exceptions(text))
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
            [BannedCallLocations::BadForm { form, .. }] if form.contains("clippy::all")
        );
    }

    #[test]
    fn an_allow_naming_a_group_is_refused() {
        let found = with_extra(&bad_form("#[allow({style})]\n"));
        assert_matches!(
            "the refusal of an allow naming a group",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form.contains("clippy::style")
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
    fn a_comment_mentioning_the_lint_is_not_read_as_an_attribute() {
        // The comment names #[expect first; the attribute below it is
        // the real one, and it is accepted.
        let clock = format!(
            "{}{}",
            bad_form("// #[expect({lint}, reason = \"real time: not code\")]\n"),
            exception("real time", false)
        );
        let found = assert_ok!(
            "the run with a comment naming the lint above a real exception",
            refusals(
                &clippy(),
                &data(),
                &[
                    (
                        "crates/a/src/console.rs",
                        &exception("console output", false)
                    ),
                    ("crates/a/src/clock.rs", &clock),
                ]
            )
        );
        assert_eq!(found, []);
    }

    #[test]
    fn a_doc_comment_mentioning_the_lint_is_not_read_as_an_attribute() {
        let text = bad_form("/// `#[expect({lint})]` is the only form.\nfn f() {}\n");
        let found = with_extra(&text);
        assert_eq!(found, []);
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
    fn a_file_that_does_not_lex_is_refused_with_the_lexers_message() {
        let found = with_extra("const S: &str = \"oops;\n");
        assert_matches!(
            "the refusal of a file that does not lex",
            found.as_slice(),
            [BannedCallLocations::Unlexable { path, message }]
                if path == Path::new("crates/a/src/main.rs") && !message.is_empty()
        );
        // The positive control: a well-formed exception in the
        // listed clock file passes.
        assert_eq!(in_clock(&exception("real time", false)), []);
    }

    #[test]
    fn a_hash_bang_that_is_no_attribute_does_not_hide_the_next_one() {
        let text = hide(
            "#!not an attribute\n#[expect({lint}, reason = \"real time: x\")]\n",
            &[("lint", "clippy::disallowed_m\u{65}thods")],
        );
        assert_eq!(
            exceptions_of(&text),
            [Exception::Known("real time".to_owned(), 2)]
        );
    }

    #[test]
    fn an_escaped_quote_keeps_the_next_hash_in_its_string() {
        let text = hide(
            "const S: &str = \"a\\\" #[expect({lint})]\";\n#[expect({lint}, reason = \"real time: x\")]\n",
            &[("lint", "clippy::disallowed_m\u{65}thods")],
        );
        assert_eq!(
            exceptions_of(&text),
            [Exception::Known("real time".to_owned(), 2)]
        );
    }

    #[test]
    fn a_bracket_in_a_reason_does_not_close_the_attribute() {
        let text = hide(
            "#[expect({lint}, reason = \"real time: a ] b\")]\n",
            &[("lint", "clippy::disallowed_m\u{65}thods")],
        );
        assert_eq!(
            exceptions_of(&text),
            [Exception::Known("real time".to_owned(), 1)]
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

    #[test]
    fn an_attribute_template_in_a_string_is_not_read_as_an_attribute() {
        let text = hide(
            "const TEMPLATE: &str = \"#[expect({lint}, reason = \\\"real time: x\\\")]\";\n",
            &[("lint", "clippy::disallowed_m\u{65}thods")],
        );
        assert_eq!(exceptions_of(&text), []);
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
            [BannedCallLocations::Unlisted { ban, .. }] if ban == "real time"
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
            [BannedCallLocations::BadForm { form, .. }] if form == "inner expect"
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
            [BannedCallLocations::BadForm { form, .. }] if form == "allow"
        );
    }

    #[test]
    fn a_char_holding_a_quote_does_not_hide_an_allow_after_it() {
        let found = with_extra(&format!("const C: char = '\"'; #[allow({LINT_TEXT})]\n"));
        assert_matches!(
            "the refusal of an allow after a char holding a quote",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form == "allow"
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
            [BannedCallLocations::BadForm { form, .. }] if form == "allow"
        );
    }

    #[test]
    fn a_quote_inside_a_block_comment_does_not_hide_an_allow_after_it() {
        let found = with_extra(&format!("/* \" */ #[allow({LINT_TEXT})]\n"));
        assert_matches!(
            "the refusal of an allow after a block comment holding a quote",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form == "allow"
        );
    }

    #[test]
    fn a_spaced_expect_in_a_listed_file_passes() {
        let clock = format!("#[expect({LINT_SPACED}, reason = \"real time: x\")]\n");
        let found = assert_ok!(
            "the run with a spaced expect in the listed clock file",
            refusals(
                &clippy(),
                &data(),
                &[
                    (
                        "crates/a/src/console.rs",
                        &exception("console output", false)
                    ),
                    ("crates/a/src/clock.rs", &clock),
                ]
            )
        );
        assert_eq!(found, []);
    }

    #[test]
    fn an_allow_after_a_byte_string_or_byte_char_is_refused() {
        for prefix in ["const S: &[u8] = b\"http://x\"; ", "const C: u8 = b'\"'; "] {
            let found = with_extra(&format!("{prefix}#[allow({LINT_TEXT})]\n"));
            assert_matches!(
                "the refusal of an allow after a byte literal",
                found.as_slice(),
                [BannedCallLocations::BadForm { form, .. }] if form == "allow"
            );
        }
    }

    #[test]
    fn a_nested_block_comment_holds_the_attribute_it_wraps() {
        let text = format!("/* /* \" */ #[allow({LINT_TEXT})] */ fn f() {{}}\n");
        assert_eq!(exceptions_of(&text), []);
        let after = format!("/* /* \" */ */ #[allow({LINT_TEXT})]\n");
        assert_eq!(
            exceptions_of(&after),
            [Exception::BadForm {
                line: 1,
                form: "allow".to_owned()
            }]
        );
    }

    #[test]
    fn a_block_comment_between_tokens_does_not_hide_an_expect() {
        let text = format!("#/*x*/[expect(/*y*/{LINT_TEXT}, reason = \"real time: x\")]\n");
        assert_eq!(
            exceptions_of(&text),
            [Exception::Known("real time".to_owned(), 1)]
        );
    }

    #[test]
    fn whitespace_between_every_token_of_an_expect_is_accepted() {
        let text = format!("#\n!\n[ expect ( {LINT_TEXT} , reason = \"real time: x\" ) ]\n");
        // The bang makes it inner, so the spaced form is refused as
        // inner even though every token is spaced.
        assert_eq!(
            exceptions_of(&text),
            [Exception::BadForm {
                line: 1,
                form: "inner expect".to_owned()
            }]
        );
        let spaced = format!("# [ expect ( {LINT_TEXT} , reason = \"real time: x\" ) ]\n");
        assert_eq!(
            exceptions_of(&spaced),
            [Exception::Known("real time".to_owned(), 1)]
        );
    }

    #[test]
    fn a_lint_name_in_a_string_or_comment_inside_an_attribute_does_not_count() {
        let text = format!("#[expect(clippy::other, reason = \"{LINT_TEXT}\")]\n");
        assert_eq!(exceptions_of(&text), []);
        let commented = format!("#[expect(/* {LINT_TEXT} */ clippy::other)]\n");
        assert_eq!(exceptions_of(&commented), []);
    }

    #[test]
    fn a_lifetime_before_an_allow_does_not_hide_it() {
        let found = with_extra(&format!(
            "fn f<'a>(x: &'a str) {{}} #[allow({LINT_TEXT})]\n"
        ));
        assert_matches!(
            "the refusal of an allow after a lifetime",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form == "allow"
        );
    }

    #[test]
    fn a_char_escape_before_an_allow_does_not_hide_it() {
        for prefix in ["const C: char = '\\\''; ", "const C: char = '\\\\'; "] {
            let found = with_extra(&format!("{prefix}#[allow({LINT_TEXT})]\n"));
            assert_matches!(
                "the refusal of an allow after a char escape",
                found.as_slice(),
                [BannedCallLocations::BadForm { form, .. }] if form == "allow"
            );
        }
    }

    #[test]
    fn an_attribute_in_a_raw_string_or_block_comment_is_not_read() {
        let text = format!("const S: &str = r#\"#[allow({LINT_TEXT})]\"#;\n");
        assert_eq!(exceptions_of(&text), []);
        let commented = format!("/* #[allow({LINT_TEXT})] */\n");
        assert_eq!(exceptions_of(&commented), []);
    }

    #[test]
    fn a_slash_slash_inside_a_reason_does_not_hide_the_expect() {
        let text = format!("#[expect({LINT_TEXT}, reason = \"real time: a // b\")]\n");
        assert_eq!(
            exceptions_of(&text),
            [Exception::Known("real time".to_owned(), 1)]
        );
    }

    #[test]
    fn a_group_with_spaces_around_the_colons_is_refused() {
        let found = with_extra("#[allow(clippy :: a\u{6c}l)]\n");
        assert_matches!(
            "the refusal of an allow naming a spaced group",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form.contains("clippy::all")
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
    fn an_expect_with_a_raw_string_reason_is_accepted() {
        let text = format!("#[expect({LINT_TEXT}, reason = r#\"real time: x\"#)]\n");
        assert_eq!(
            exceptions_of(&text),
            [Exception::Known("real time".to_owned(), 1)]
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
    fn raw_strings_with_more_hashes_and_byte_raw_strings_do_not_hide_an_allow() {
        for prefix in [
            "const S: &str = r##\"a \" b\"##; ",
            "const S: &[u8] = br#\"a \" b\"#; ",
        ] {
            let found = with_extra(&format!("{prefix}#[allow({LINT_TEXT})]\n"));
            assert_matches!(
                "the refusal of an allow after a hashed raw string",
                found.as_slice(),
                [BannedCallLocations::BadForm { form, .. }] if form == "allow"
            );
        }
    }

    #[test]
    fn char_escapes_naming_a_quote_do_not_hide_an_allow() {
        for prefix in [
            "const C: char = '\\u{22}'; ",
            "const C: char = '\\x22'; ",
            "const C: char = 'é'; ",
        ] {
            let found = with_extra(&format!("{prefix}#[allow({LINT_TEXT})]\n"));
            assert_matches!(
                "the refusal of an allow after a char escape naming a quote",
                found.as_slice(),
                [BannedCallLocations::BadForm { form, .. }] if form == "allow"
            );
        }
    }

    #[test]
    fn a_line_comment_inside_an_attribute_does_not_hide_the_expect() {
        let text = format!("#[expect({LINT_TEXT}, // the ban\n reason = \"real time: x\")]\n");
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
            [BannedCallLocations::BadForm { line, form, .. }] if *line == 1 && form == "allow"
        );
        // The positive control: the accepted form inside a macro
        // body, in the listed clock file, is seen and passes.
        assert_eq!(
            in_clock(&format!(
                "macro_rules! m {{ () => {{ #[expect({LINT_TEXT}, reason = \"real time: x\")] }} }}\n"
            )),
            []
        );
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
    fn spaced_hash_and_bracket_spellings_pass_in_a_listed_file() {
        assert_eq!(
            in_clock(&format!(
                "# [expect({LINT_TEXT}, reason = \"real time: x\")]\n"
            )),
            []
        );
        assert_eq!(
            in_clock(&format!(
                "# [ expect ( {LINT_TEXT} , reason = \"real time: x\" ) ]\n"
            )),
            []
        );
    }

    #[test]
    fn an_expect_with_a_byte_string_reason_is_refused() {
        let found = with_extra(&format!(
            "#[expect({LINT_TEXT}, reason = b\"real time: x\")]\n"
        ));
        assert_matches!(
            "the refusal of an expect with a byte string reason",
            found.as_slice(),
            [BannedCallLocations::BadForm { form, .. }] if form.contains("without a reason")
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
