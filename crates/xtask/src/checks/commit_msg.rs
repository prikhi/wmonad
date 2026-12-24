//! `commit-msg`: the commit-msg hook. It checks a commit message against
//! "The commit message" in `docs/agents/commits-and-prs.md`. Git passes
//! the message file.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use check_engine::{Detail, Place, Refusal};
use regex::Regex;

use crate::files::{self, ReadError};
use crate::regexes::pattern;

/// The longest subject, in characters.
pub(crate) const MAX_SUBJECT: usize = 72;

static SCISSORS: LazyLock<Regex> = LazyLock::new(|| pattern("^# -{8,} >8 -{8,}$"));
static ISSUE: LazyLock<Regex> = LazyLock::new(|| pattern("#[0-9]"));
static CODE_SPAN: LazyLock<Regex> = LazyLock::new(|| pattern("`[^`]*`"));
static LIST_ITEM: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*([-*+]|[0-9]+[.)])\s"));

/// The first rule a message breaks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CommitMsg {
    /// No subject.
    Empty,
    /// The subject is too long.
    Long {
        /// The subject.
        subject: String,
        /// Its length in characters.
        length: usize,
    },
    /// The subject ends with a full stop.
    FullStop(String),
    /// The subject names an issue or pull request.
    IssueNumber(String),
    /// A word of the subject starts with a small letter.
    NotTitleCase {
        /// The subject.
        subject: String,
        /// The word.
        word: String,
    },
    /// The second line is not blank.
    NoBlankLine(String),
    /// Nothing follows the subject.
    NoBody(String),
    /// The body is only a list.
    OnlyList(String),
}

impl From<CommitMsg> for Refusal {
    fn from(found: CommitMsg) -> Self {
        let refusal = Self::new(Place::Nowhere, found.what(), found.fix());
        match found.line() {
            "" => refusal,
            line => refusal.with(Detail::Quote(line.to_owned())),
        }
    }
}

impl CommitMsg {
    /// What is wrong, as a sentence.
    fn what(&self) -> String {
        match self {
            Self::Empty => "the message is empty.".to_owned(),
            Self::Long { length, .. } => {
                format!("the subject is {length} characters long, and the limit is {MAX_SUBJECT}.")
            }
            Self::FullStop(_) => "the subject ends with a full stop.".to_owned(),
            Self::IssueNumber(_) => "the subject names an issue or pull request number.".to_owned(),
            Self::NotTitleCase { word, .. } => {
                format!("the subject is not in Title Case: '{word}' starts with a small letter.")
            }
            Self::NoBlankLine(_) => "the line after the subject is not blank.".to_owned(),
            Self::NoBody(_) => "the message has no body.".to_owned(),
            Self::OnlyList(_) => "the body is only a list.".to_owned(),
        }
    }

    /// How to fix it, as a sentence.
    const fn fix(&self) -> &'static str {
        match self {
            Self::Empty => "Write a subject line, a blank line, then a body that says why.",
            Self::Long { .. } => "Shorten it, and move the detail into the body.",
            Self::FullStop(_) => "Drop the full stop.",
            Self::IssueNumber(_) => {
                "Put 'Closes #N' in the body instead; the subject says what changes."
            }
            Self::NotTitleCase { .. } => {
                "Start every word with a capital letter, as in 'Fix The Layout Crash'. A word in backticks is left as written."
            }
            Self::NoBlankLine(_) => "Leave one blank line between the subject and the body.",
            Self::NoBody(_) => {
                "Add a body: prose that says why the change is needed, and a list of what it changes if there is more than a sentence's worth."
            }
            Self::OnlyList(_) => {
                "Add a sentence or two of prose that says why the change is needed; keep the list for what it changes."
            }
        }
    }

    /// The line of the message that breaks the rule: none for an empty
    /// message.
    fn line(&self) -> &str {
        match self {
            Self::Empty => "",
            Self::Long { subject, .. }
            | Self::FullStop(subject)
            | Self::IssueNumber(subject)
            | Self::NotTitleCase { subject, .. }
            | Self::NoBody(subject) => subject,
            Self::NoBlankLine(line) | Self::OnlyList(line) => line,
        }
    }
}

/// Check the message in `path`, from `root`, unless a merge is under way
/// in the repository at `root`.
///
/// # Errors
///
/// Fails when the message cannot be read.
pub(crate) fn run(root: &Path, path: &Path) -> Result<Vec<CommitMsg>, ReadError> {
    if merging(root) {
        return Ok(Vec::new());
    }
    // A message in another encoding is checked as far as it reads: bytes
    // that are not UTF-8 never decide a rule.
    let bytes = fs::read(root.join(path)).map_err(|source| ReadError {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(check(&String::from_utf8_lossy(&bytes))
        .into_iter()
        .collect())
}

/// Whether git is making a merge commit, which keeps git's own wording.
fn merging(root: &Path) -> bool {
    files::git(root)
        .args(["rev-parse", "-q", "--verify", "MERGE_HEAD"])
        .output()
        .is_ok_and(|out| out.status.success())
}

/// The first rule `text` breaks, as git keeps it: without comment lines
/// and without everything from the scissors line on. Lines end at `\n`
/// only, so a `\r` stays in its line, as git stores it.
fn check(text: &str) -> Option<CommitMsg> {
    let kept: Vec<&str> = text
        .split('\n')
        .take_while(|line| !SCISSORS.is_match(line))
        .filter(|line| !line.starts_with('#'))
        .collect();
    let kept = kept.join("\n");
    let mut lines = kept.split('\n');
    let subject = lines.next().unwrap_or_default();
    let second = lines.next().unwrap_or_default();
    let body: Vec<&str> = lines.collect();
    if ["fixup! ", "squash! ", "amend! "]
        .iter()
        .any(|p| subject.starts_with(p))
    {
        return None;
    }
    let owned = || subject.to_owned();
    if subject.is_empty() {
        return Some(CommitMsg::Empty);
    }
    let length = subject.chars().count();
    if length > MAX_SUBJECT {
        return Some(CommitMsg::Long {
            subject: owned(),
            length,
        });
    }
    if subject.ends_with('.') {
        return Some(CommitMsg::FullStop(owned()));
    }
    if ISSUE.is_match(subject) {
        return Some(CommitMsg::IssueNumber(owned()));
    }
    let unquoted = CODE_SPAN.replace_all(subject, "");
    // Words split on spaces and tabs alone, as the shell's `read -a` split
    // them: a no-break space is part of its word.
    for word in unquoted.split([' ', '\t']).filter(|w| !w.is_empty()) {
        let first = word
            .strip_prefix(['(', '"', '\'', '['])
            .unwrap_or(word)
            .chars()
            .next();
        if first.is_some_and(char::is_lowercase) {
            return Some(CommitMsg::NotTitleCase {
                subject: owned(),
                word: word.to_owned(),
            });
        }
    }
    if !second.is_empty() {
        return Some(CommitMsg::NoBlankLine(second.to_owned()));
    }
    if body.iter().all(|line| line.trim().is_empty()) {
        return Some(CommitMsg::NoBody(owned()));
    }
    let prose = body
        .iter()
        .any(|line| !LIST_ITEM.is_match(line) && line.chars().any(char::is_alphabetic));
    if !prose {
        return Some(CommitMsg::OnlyList(
            body.first().copied().unwrap_or_default().to_owned(),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_len, assert_matches, assert_some};

    use super::*;

    #[test]
    fn good_messages_pass() {
        for text in [
            "Start The Repo From The Plan\n\nIt brings in the rules.\n",
            "Initial Commit\n\nThe skeleton: rules, flake and checks.\n",
            "Add `wmonad log` Filters\n\nWhy it matters.\n",
            "Fix The Layout Crash\n\nIt crashed. Closes #42\n",
            "Fix The Crash\n\nWhy.\n# - a comment that looks like a list item\n",
            "fixup! Fix The Crash\n",
            "squash! fix it\n",
            "amend! fix it\n",
            "Fix The Crash\n\nThe layout crashed on an empty tag. This change:\n\n- guards the empty case\n- adds a property for it\n",
            "Fix (The) \"Quoted\" 'Words' [Too]\n\nWhy.\n",
            "Fix The Crash\n\nWhy.\n# ------------------------ >8 ------------------------\n- only a list below\n",
        ] {
            assert_eq!(check(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_carriage_return_is_part_of_its_line_as_git_keeps_it() {
        assert_eq!(
            check("Fix The Crash\r\n\r\nWhy.\r\n"),
            Some(CommitMsg::NoBlankLine("\r".to_owned()))
        );
        assert_eq!(check("Fix The Crash\n\nWhy.\n"), None);
    }

    #[test]
    fn a_no_break_space_does_not_split_a_word() {
        assert_eq!(check("Fix\u{a0}the Crash\n\nWhy.\n"), None);
        assert_matches!(
            "the refusal of a subject with a tab before a small word",
            check("Fix\tthe Crash\n\nWhy.\n"),
            Some(CommitMsg::NotTitleCase { .. })
        );
    }

    #[test]
    fn waits_a_message_that_is_not_utf8_is_still_checked() {
        // The message is bytes that are not UTF-8, which the shared tree's
        // text cannot hold, so the test writes them itself.
        let dir = crate::support::tree(&[]);
        let file = dir.path().join("MSG");
        fs::write(&file, b"Fix The \xff Byte\n\nWhy.\n").unwrap();
        assert_eq!(run(dir.path(), Path::new("MSG")).unwrap(), []);
        fs::write(&file, b"Fix the \xff byte\n\nWhy.\n").unwrap();
        assert_len!(
            "the refusals of a subject in small letters with a bad byte",
            1,
            &run(dir.path(), Path::new("MSG")).unwrap()
        );
    }

    #[test]
    fn everything_below_the_scissors_is_dropped() {
        let text = "Fix The Crash\n# ------------------------ >8 ------------------------\nWhy.\n";
        assert_eq!(
            check(text),
            Some(CommitMsg::NoBody("Fix The Crash".to_owned()))
        );
    }

    #[test]
    fn an_empty_message_is_refused() {
        assert_eq!(check("\n"), Some(CommitMsg::Empty));
        assert_eq!(check("# only a comment\n"), Some(CommitMsg::Empty));
    }

    #[test]
    fn a_lowercase_word_is_refused() {
        assert_eq!(
            check("Fix the layout crash\n\nWhy.\n"),
            Some(CommitMsg::NotTitleCase {
                subject: "Fix the layout crash".to_owned(),
                word: "the".to_owned()
            })
        );
        assert_matches!(
            "the refusal of a subject with a conventional prefix",
            check("feat(wm): Match Tags\n\nWhy.\n"),
            Some(CommitMsg::NotTitleCase { .. })
        );
        assert_matches!(
            "the refusal of a subject with a small word in brackets",
            check("Fix (the) Crash\n\nWhy.\n"),
            Some(CommitMsg::NotTitleCase { .. })
        );
    }

    #[test]
    fn a_full_stop_is_refused() {
        assert_eq!(
            check("Fix The Crash.\n\nWhy.\n"),
            Some(CommitMsg::FullStop("Fix The Crash.".to_owned()))
        );
    }

    #[test]
    fn an_issue_number_in_the_subject_is_refused() {
        assert_matches!(
            "the refusal of a subject with an issue number",
            check("Fix #42 Crash\n\nWhy.\n"),
            Some(CommitMsg::IssueNumber(_))
        );
        assert_eq!(check("Fix # Crash\n\nWhy.\n"), None);
    }

    #[test]
    fn a_long_subject_is_refused_by_characters() {
        let at_limit = format!("{}\n\nWhy.\n", "É".repeat(MAX_SUBJECT));
        assert_eq!(check(&at_limit), None);
        let long = format!("{}Long\n\nWhy.\n", "A".repeat(MAX_SUBJECT - 3));
        assert_eq!(
            check(&long),
            Some(CommitMsg::Long {
                subject: format!("{}Long", "A".repeat(MAX_SUBJECT - 3)),
                length: MAX_SUBJECT + 1
            })
        );
    }

    #[test]
    fn a_missing_blank_line_is_refused() {
        assert_eq!(
            check("Fix The Crash\nWhy.\n"),
            Some(CommitMsg::NoBlankLine("Why.".to_owned()))
        );
    }

    #[test]
    fn a_missing_body_is_refused() {
        assert_eq!(
            check("Fix The Crash\n"),
            Some(CommitMsg::NoBody("Fix The Crash".to_owned()))
        );
        assert_eq!(
            check("Fix The Crash\n\n   \n\t\n"),
            Some(CommitMsg::NoBody("Fix The Crash".to_owned()))
        );
    }

    #[test]
    fn a_body_that_is_only_a_list_is_refused() {
        assert_eq!(
            check("Fix The Crash\n\n- one\n- two\n"),
            Some(CommitMsg::OnlyList("- one".to_owned()))
        );
        assert_matches!(
            "the refusal of a body that is only a numbered list",
            check("Fix The Crash\n\n1. one\n2) two\n"),
            Some(CommitMsg::OnlyList(_))
        );
        assert_eq!(
            check("Fix The Crash\n\n- one\n42\n"),
            Some(CommitMsg::OnlyList("- one".to_owned()))
        );
    }

    #[test]
    fn the_refusal_quotes_the_line_and_gives_the_fix() {
        let found = assert_some!(
            "the rule a subject with a full stop breaks",
            check("Fix The Crash.\n\nWhy.\n")
        );
        assert_eq!(
            Refusal::from(found),
            Refusal::new(
                Place::Nowhere,
                "the subject ends with a full stop.",
                "Drop the full stop."
            )
            .with(Detail::Quote("Fix The Crash.".to_owned()))
        );
        assert_eq!(
            Refusal::from(CommitMsg::Empty).details(),
            [],
            "an empty message quotes nothing"
        );
    }
}
