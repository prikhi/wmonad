//! `rule-history`: keep rule files to current rules
//! (`docs/agents/maintaining-rules.md`).
//!
//! Refuses history in `AGENTS.md` and `docs/agents/`: dates, issue and pull
//! request references, who decided what, "as of". History belongs in
//! commit messages, pull requests and issues, where it cannot go stale in
//! front of every agent that reads the rules.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use crate::files::{self, ListError, ReadError};
use crate::refusal::{Refusal, report};

const MONTHS: &str =
    "January|February|March|April|May|June|July|August|September|October|November|December";

/// Each kind of history, with the words the refusal uses for it.
static KINDS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        (r"#\d+\b".to_owned(), "an issue or pull request number"),
        (
            r"github\.com/\S+/(issues|pull)/\d+".to_owned(),
            "a link to an issue or pull request",
        ),
        (r"\b[12]\d{3}-[01]\d-[0-3]\d\b".to_owned(), "a date"),
        (format!(r"\b({MONTHS}) [12]\d{{3}}\b"), "a month and year"),
        (r"\b(decided|agreed|ruled)\b".to_owned(), "a record of a decision"),
        (
            r"\b(as of|as per|previously|used to|originally|for now)\b".to_owned(),
            "a time-relative phrase",
        ),
        (
            r"\b(from|until|after|before|lands in|since|in) M\d+[ab]?\b|\(M\d+[ab]?\)|\buntil\b.{0,40}\blands?\b"
                .to_owned(),
            "a schedule tied to a milestone",
        ),
        (
            r"\b(owner|maintainer|we|I)\b.{0,30}\b(said|says|wants|wanted|asked|prefers|chose)\b"
                .to_owned(),
            "a record of what someone said or wanted",
        ),
        (r"^\s*>".to_owned(), "a quotation"),
    ]
    .into_iter()
    .map(|(text, kind)| {
        let pattern = Regex::new(&format!("(?i){text}"))
            .unwrap_or_else(|err| unreachable!("a fixed pattern compiles: {err}"));
        (pattern, kind)
    })
    .collect()
});

/// A line of a rule file that holds history.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct History {
    /// The file, as given.
    pub(crate) path: PathBuf,
    /// The line, from 1.
    pub(crate) line: usize,
    /// The line's text.
    pub(crate) text: String,
    /// The kind of history it holds.
    pub(crate) kind: &'static str,
}

impl Refusal for History {
    const CHECK: &'static str = "rule-history";
    const TRAILER: &'static str = "\nRule files hold only what an agent must do today. State the rule itself;\nput why, when and who in the commit message, the pull request or the\nissue, where history belongs.\n\nRules: docs/agents/maintaining-rules.md\n\n";

    fn place(&self) -> String {
        format!("{}:{}", self.path.display(), self.line)
    }

    fn what(&self) -> String {
        format!("holds {}.", self.kind)
    }

    fn fix(&self) -> String {
        self.text.trim().to_owned()
    }

    fn show(&self) -> String {
        format!(
            "\n{}: {} {}\n\n    {}\n",
            Self::CHECK,
            self.place(),
            self.what(),
            self.fix()
        )
    }

    fn stderr(refusals: &[Self]) -> String {
        format!("{}{}", report(refusals), Self::TRAILER)
    }
}

/// Why `rule-history` could not run.
#[derive(Debug, Error)]
pub(crate) enum RuleHistoryError {
    /// The rule files could not be listed.
    #[error(transparent)]
    List(#[from] ListError),
    /// A rule file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
}

/// Check `paths`, or every rule file git knows about when there are none.
///
/// # Errors
///
/// Fails when the rule files cannot be listed or read.
pub(crate) fn run(paths: &[PathBuf]) -> Result<Vec<History>, RuleHistoryError> {
    let listed;
    let paths = if paths.is_empty() {
        listed = files::git_files(Path::new("."), &["AGENTS.md", "docs/agents/*.md"])?;
        &listed
    } else {
        paths
    };
    let mut refusals = Vec::new();
    for path in paths {
        refusals.extend(check(path, &files::read(path)?));
    }
    Ok(refusals)
}

/// Every kind of history on every line of one file, outside code fences.
fn check(path: &Path, text: &str) -> Vec<History> {
    let mut found = Vec::new();
    let mut fence = false;
    for (index, line) in files::universal_lines(text).into_iter().enumerate() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        for (pattern, kind) in KINDS.iter() {
            if pattern.is_match(line) {
                found.push(History {
                    path: path.to_path_buf(),
                    line: index + 1,
                    text: line.to_owned(),
                    kind,
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kinds found in one rule file's text.
    fn kinds(text: &str) -> Vec<&'static str> {
        check(Path::new("rules.md"), text)
            .into_iter()
            .map(|h| h.kind)
            .collect()
    }

    #[test]
    fn plain_rules_pass() {
        for text in [
            "# Rules\n\n- Log through the logger, never print.\n",
            "```text\nCloses #42 on 2026-12-20\n```\n",
            "- A change to a decision needs an ADR.\n",
            "- The background is `#1B1D1E`, the accent #F92672.\n",
            "- Ask the owner before you add a crate; the owner merges it.\n",
            "- M0 to M4b together are the MVP.\n",
            "- Wait until CI passes.\n",
        ] {
            assert_eq!(kinds(text), Vec::<&str>::new(), "{text:?}");
        }
    }

    #[test]
    fn each_kind_of_history_is_refused() {
        let cases = [
            ("- Fixed in #42.\n", "an issue or pull request number"),
            (
                "- See https://github.com/o/r/issues/3 for why.\n",
                "a link to an issue or pull request",
            ),
            ("- Changed on 2026-12-20.\n", "a date"),
            ("- Changed in December 2026.\n", "a month and year"),
            ("- We decided to log at debug.\n", "a record of a decision"),
            (
                "- As of today, use the new codec.\n",
                "a time-relative phrase",
            ),
            (
                "- The owner wants fewer logs.\n",
                "a record of what someone said or wanted",
            ),
            ("> keep it short\n", "a quotation"),
            ("- Journald from M4b.\n", "a schedule tied to a milestone"),
            (
                "- Spans (M1) wrap each cycle.\n",
                "a schedule tied to a milestone",
            ),
            (
                "- Names are proposals until the code lands.\n",
                "a schedule tied to a milestone",
            ),
        ];
        for (text, kind) in cases {
            assert_eq!(kinds(text), [kind], "{text:?}");
        }
    }

    #[test]
    fn run_reads_the_files_it_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let (plain, dated) = (dir.path().join("a.md"), dir.path().join("b.md"));
        std::fs::write(&plain, "- Log less.\n").unwrap();
        std::fs::write(&dated, "- Changed on 2026-12-20.\n").unwrap();
        let found = run(&[plain, dated.clone()]).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, dated);
    }

    #[test]
    fn case_does_not_matter() {
        assert_eq!(
            kinds("- WE DECIDED so in DECEMBER 2026.\n"),
            ["a month and year", "a record of a decision"]
        );
    }

    #[test]
    fn one_line_can_hold_two_kinds() {
        assert_eq!(kinds("- Fixed in #42 on 2026-12-20.\n").len(), 2);
    }

    #[test]
    fn the_report_quotes_the_line_and_ends_with_the_advice() {
        let found = check(Path::new("docs/agents/x.md"), "ok\n  - Fixed in #42.  \r\n");
        assert_eq!(
            History::stderr(&found),
            "\nrule-history: docs/agents/x.md:2 holds an issue or pull request number.\n\n    - Fixed in #42.\n\nRule files hold only what an agent must do today. State the rule itself;\nput why, when and who in the commit message, the pull request or the\nissue, where history belongs.\n\nRules: docs/agents/maintaining-rules.md\n\n"
        );
    }
}
