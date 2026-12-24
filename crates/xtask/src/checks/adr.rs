//! `adr`: keep every architecture decision record (ADR) in one shape
//! (`docs/adr/README.md`).
//!
//! Refuses an ADR under `docs/adr/` whose file name is not
//! `NNNN-kebab-title.md`, that lacks one of the required headings, whose
//! Evidence or Alternatives section is empty, whose Status is not one
//! the process knows, or whose Amendments section holds anything but
//! dated list items.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use check_engine::files::{self, ReadError};
use check_engine::{Input, Place, Refusal};

use crate::files::splitlines;
use crate::regexes::pattern;

const HEADINGS: [&str; 6] = [
    "Status",
    "Context",
    "Decision",
    "Evidence",
    "Alternatives",
    "Consequences",
];
const MUST_HAVE_TEXT: [&str; 2] = ["Evidence", "Alternatives"];
static STATUS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(Proposed|Accepted|Rejected|Superseded by \[?\d{4}\b.*)$"));
static NAME: LazyLock<Regex> = LazyLock::new(|| pattern(r"(^|/)\d{4}-[a-z0-9]+(-[a-z0-9]+)*\.md$"));
static AMENDMENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"^- \d{4}-\d{2}-\d{2}: \S"));
static HTML_COMMENT: LazyLock<Regex> = LazyLock::new(|| pattern("(?s)<!--.*?-->"));

/// An ADR out of shape.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Adr {
    /// The file, as given.
    pub(crate) path: PathBuf,
    /// What is wrong with it.
    pub(crate) problem: AdrProblem,
}

/// What is wrong with an ADR.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AdrProblem {
    /// The file name is not `NNNN-kebab-title.md`.
    Name,
    /// A required heading is missing.
    Missing(&'static str),
    /// A section that must hold text is empty.
    Empty(&'static str),
    /// The Status is not one the process knows.
    Status,
    /// The Amendments section is empty or holds a line that is not part
    /// of a dated list item.
    Amendment,
}

impl AdrProblem {
    /// What is wrong, as a sentence.
    fn what(&self) -> String {
        match self {
            Self::Name => "the file name is not NNNN-kebab-title.md.".to_owned(),
            Self::Missing(heading) => format!("it lacks the heading '## {heading}'."),
            Self::Empty(heading) => format!("the {heading} section is empty."),
            Self::Status => "the Status is not one the process knows.".to_owned(),
            Self::Amendment => "the Amendments section is not a list of dated items.".to_owned(),
        }
    }

    /// How to fix it, as a sentence.
    const fn fix(&self) -> &'static str {
        match self {
            Self::Name => {
                "Rename it to the next free number and a short title in lower case, joined by dashes."
            }
            Self::Missing(_) => "Add the section; the template lists all six.",
            Self::Empty(_) => {
                "Give the sources with the date you read them, or the measurements, and argue the simplest alternative."
            }
            Self::Status => {
                "Write Proposed, Accepted, Rejected or 'Superseded by NNNN' as the section's first line."
            }
            Self::Amendment => {
                "Write one list item for each amendment: '- YYYY-MM-DD: what changed (#N).' Indent a second line by two spaces."
            }
        }
    }
}

impl From<Adr> for Refusal {
    fn from(adr: Adr) -> Self {
        Self::new(Place::File(adr.path), adr.problem.what(), adr.problem.fix())
    }
}

/// The problems of the ADRs `paths`, from the root.
///
/// # Errors
///
/// Fails when a file cannot be read.
pub(crate) fn run(input: &Input<'_>, paths: &[PathBuf]) -> Result<Vec<Adr>, ReadError> {
    files::each(input.root, paths, |path: &Path, text| {
        let problems = check(&path.to_string_lossy(), text);
        let refused = problems.into_iter().map(|problem| Adr {
            path: path.to_path_buf(),
            problem,
        });
        refused.collect()
    })
}

/// Every problem in one ADR, named `name`, with `text`.
fn check(name: &str, text: &str) -> Vec<AdrProblem> {
    let mut problems = Vec::new();
    if !NAME.is_match(name) {
        problems.push(AdrProblem::Name);
    }
    let found = sections(text);
    for heading in HEADINGS {
        if !found.contains_key(heading) {
            problems.push(AdrProblem::Missing(heading));
        }
    }
    for heading in MUST_HAVE_TEXT {
        if found.get(heading).is_some_and(|lines| !has_text(lines)) {
            problems.push(AdrProblem::Empty(heading));
        }
    }
    if let Some(lines) = found.get("Status") {
        let first = lines.iter().map(|l| l.trim()).find(|l| !l.is_empty());
        if !first.is_some_and(|line| STATUS.is_match(line)) {
            problems.push(AdrProblem::Status);
        }
    }
    if found
        .get("Amendments")
        .is_some_and(|lines| !dated_items(lines))
    {
        problems.push(AdrProblem::Amendment);
    }
    problems
}

/// Whether the lines are one or more list items that each start with a
/// date, with any further line of an item indented.
fn dated_items(lines: &[&str]) -> bool {
    let text = HTML_COMMENT.replace_all(&lines.join("\n"), "").into_owned();
    let mut items = 0_usize;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if AMENDMENT.is_match(line) {
            items += 1;
        } else if items == 0 || !line.starts_with("  ") {
            return false;
        }
    }
    items > 0
}

/// Each level-2 heading's lines, skipping code fences. A heading that
/// comes twice keeps its last section.
fn sections(text: &str) -> BTreeMap<String, Vec<&str>> {
    let mut found: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut fence = false;
    for line in splitlines(text) {
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        if let Some(heading) = line.strip_prefix("## ").filter(|_| !fence) {
            let heading = heading.trim().to_owned();
            found.insert(heading.clone(), Vec::new());
            current = Some(heading);
        } else if let Some(lines) = current.as_ref().and_then(|c| found.get_mut(c)) {
            lines.push(line);
        }
    }
    found
}

/// Whether the lines hold more than blank lines and HTML comments.
fn has_text(lines: &[&str]) -> bool {
    !HTML_COMMENT
        .replace_all(&lines.join("\n"), "")
        .trim()
        .is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ADR with every section, with `status` as its Status line.
    fn record(status: &str) -> String {
        format!(
            "# 1. A decision\n\n## Status\n\n{status}\n\n## Context\n\nWhy.\n\n## Decision\n\nDo it.\n\n## Evidence\n\nA source, read 2026-12-20.\n\n## Alternatives\n\nDo nothing. It loses.\n\n## Consequences\n\nMore.\n"
        )
    }

    fn problems(text: &str) -> Vec<AdrProblem> {
        check("docs/adr/0001-a-decision.md", text)
    }

    #[test]
    fn every_section_passes() {
        assert_eq!(problems(&record("Proposed")), []);
    }

    #[test]
    fn accepted_rejected_and_superseded_pass() {
        for status in [
            "Accepted",
            "Rejected",
            "Superseded by 0007",
            "Superseded by [0007](0007-x.md)",
        ] {
            assert_eq!(problems(&record(status)), [], "{status}");
        }
    }

    #[test]
    fn a_comment_does_not_hide_text() {
        let text =
            record("Proposed").replace("A source, read 2026-12-20.", "<!-- note --> A source.");
        assert_eq!(problems(&text), []);
    }

    #[test]
    fn a_bad_file_name_is_refused() {
        assert_eq!(
            check("docs/adr/a-decision.md", &record("Proposed")),
            [AdrProblem::Name]
        );
        assert_eq!(
            check("docs/adr/0001-Bad.md", &record("Proposed")),
            [AdrProblem::Name]
        );
        assert_eq!(check("0001-fine-name.md", &record("Proposed")), []);
    }

    #[test]
    fn no_evidence_heading_is_refused() {
        let text = record("Proposed").replace("## Evidence", "## Sources");
        assert_eq!(problems(&text), [AdrProblem::Missing("Evidence")]);
    }

    #[test]
    fn an_empty_evidence_section_is_refused() {
        let text = record("Proposed").replace("A source, read 2026-12-20.\n", "");
        assert_eq!(problems(&text), [AdrProblem::Empty("Evidence")]);
    }

    #[test]
    fn an_alternatives_section_of_only_a_comment_is_refused() {
        let text = record("Proposed").replace(
            "Do nothing. It loses.",
            "<!-- the simplest\nalternative -->",
        );
        assert_eq!(problems(&text), [AdrProblem::Empty("Alternatives")]);
    }

    #[test]
    fn an_unknown_status_is_refused() {
        assert_eq!(problems(&record("Maybe")), [AdrProblem::Status]);
        assert_eq!(problems(&record("Superseded by 7")), [AdrProblem::Status]);
        assert_eq!(problems(&record("")), [AdrProblem::Status]);
    }

    /// An accepted ADR with `amendments` as the lines of its Amendments section.
    fn amended(amendments: &str) -> String {
        format!("{}\n## Amendments\n\n{amendments}", record("Accepted"))
    }

    #[test]
    fn dated_amendments_pass() {
        let text = amended(
            "- 2026-12-22: corrected one alternative (#308).\n- 2027-01-03: a second change,\n  on two lines (#400).\n",
        );
        assert_eq!(problems(&text), []);
    }

    #[test]
    fn an_empty_amendments_section_is_refused() {
        assert_eq!(problems(&amended("")), [AdrProblem::Amendment]);
        assert_eq!(
            problems(&amended("<!-- none -->\n")),
            [AdrProblem::Amendment]
        );
    }

    #[test]
    fn an_amendment_with_no_date_is_refused() {
        assert_eq!(
            problems(&amended("- corrected one alternative (#308).\n")),
            [AdrProblem::Amendment]
        );
        assert_eq!(
            problems(&amended(
                "- 2026-12-22: fine (#1).\n- 22 December: not fine.\n"
            )),
            [AdrProblem::Amendment]
        );
        assert_eq!(
            problems(&amended("Corrected on 2026-12-22.\n")),
            [AdrProblem::Amendment]
        );
        // A second line of an item is indented, and no line comes before the first item.
        assert_eq!(
            problems(&amended("- 2026-12-22: a change\nthat runs on (#1).\n")),
            [AdrProblem::Amendment]
        );
        assert_eq!(
            problems(&amended("  indented first\n- 2026-12-22: a change (#1).\n")),
            [AdrProblem::Amendment]
        );
    }

    #[test]
    fn a_heading_inside_a_code_fence_does_not_count() {
        let text = record("Proposed").replace("## Status\n", "```\n## Status\n```\n");
        assert_eq!(problems(&text), [AdrProblem::Missing("Status")]);
    }

    #[test]
    fn each_refusal_names_the_file_the_problem_and_its_fix() {
        let problems = [
            AdrProblem::Name,
            AdrProblem::Missing("Status"),
            AdrProblem::Empty("Evidence"),
            AdrProblem::Status,
            AdrProblem::Amendment,
        ];
        let refusals: Vec<Refusal> = problems
            .into_iter()
            .map(|problem| {
                Refusal::from(Adr {
                    path: PathBuf::from("x.md"),
                    problem,
                })
            })
            .collect();
        let fix =
            |what: &str, fix: &str| Refusal::new(Place::File(PathBuf::from("x.md")), what, fix);
        assert_eq!(
            refusals,
            [
                fix(
                    "the file name is not NNNN-kebab-title.md.",
                    "Rename it to the next free number and a short title in lower case, joined by dashes."
                ),
                fix(
                    "it lacks the heading '## Status'.",
                    "Add the section; the template lists all six."
                ),
                fix(
                    "the Evidence section is empty.",
                    "Give the sources with the date you read them, or the measurements, and argue the simplest alternative."
                ),
                fix(
                    "the Status is not one the process knows.",
                    "Write Proposed, Accepted, Rejected or 'Superseded by NNNN' as the section's first line."
                ),
                fix(
                    "the Amendments section is not a list of dated items.",
                    "Write one list item for each amendment: '- YYYY-MM-DD: what changed (#N).' Indent a second line by two spaces."
                ),
            ]
        );
    }

    #[test]
    fn run_reads_the_files_it_is_given_from_the_root() {
        let dir = crate::support::tree(&[("docs/adr/0001-a-decision.md", &record("Maybe"))]);
        let input = Input {
            root: dir.path(),
            runner: &check_engine::System,
        };
        let path = PathBuf::from("docs/adr/0001-a-decision.md");
        let found = run(&input, std::slice::from_ref(&path)).unwrap();
        assert_eq!(
            found,
            [Adr {
                path,
                problem: AdrProblem::Status
            }]
        );
    }
}
