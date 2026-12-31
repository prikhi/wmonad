//! `agent-files`: keep the agent rule files short enough to be read whole.
//!
//! An agent reads `AGENTS.md` and the rule files its task points to, so
//! each file has a limit: `AGENTS.md` under 150 lines, each
//! `docs/agents/*.md` and `docs/agents/ref/*.md` under 200, and `CLAUDE.md`
//! the one line `@AGENTS.md` (`docs/agents/maintaining-rules.md`).

use std::path::{Path, PathBuf};

use check_engine::{Place, Refusal};

use crate::files::{self, ReadError};

/// `AGENTS.md` has fewer lines than this.
pub(crate) const AGENTS_LIMIT: usize = 150;
/// Each rule and reference file has fewer lines than this.
pub(crate) const RULE_LIMIT: usize = 200;
const RULE_FOLDERS: [&str; 2] = ["docs/agents", "docs/agents/ref"];
const CLAUDE: &str = "@AGENTS.md\n";

/// Something about the rule files that makes them too long to read whole.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AgentFiles {
    /// A file has `lines` lines, and must have fewer than `limit`.
    TooLong {
        /// The file, from the repository root.
        path: PathBuf,
        /// Its line count.
        lines: usize,
        /// The count it must stay under.
        limit: usize,
    },
    /// `CLAUDE.md` holds more than the import of `AGENTS.md`.
    ClaudeNotImport,
}

impl From<AgentFiles> for Refusal {
    fn from(found: AgentFiles) -> Self {
        let place = match &found {
            AgentFiles::TooLong { path, .. } => Place::File(path.clone()),
            AgentFiles::ClaudeNotImport => Place::File(PathBuf::from("CLAUDE.md")),
        };
        Self::new(place, found.what(), found.fix())
    }
}

impl AgentFiles {
    /// What is wrong, as a sentence.
    fn what(&self) -> String {
        match self {
            Self::TooLong { lines, limit, .. } => {
                format!(
                    "does this file still hold one task? It has {lines} lines, and the limit is under {limit}."
                )
            }
            Self::ClaudeNotImport => "it is not the one line @AGENTS.md.".to_owned(),
        }
    }

    /// How to fix it, as a sentence.
    const fn fix(&self) -> &'static str {
        match self {
            Self::TooLong { .. } => {
                "If it holds two tasks, split it by task first. See \"When a file grows\" in docs/agents/maintaining-rules.md. If it still holds one task, delete prose a check now enforces, merge rules, or move long examples to docs/agents/ref/."
            }
            Self::ClaudeNotImport => {
                "Put rules in AGENTS.md or docs/agents/, and make CLAUDE.md import AGENTS.md only."
            }
        }
    }
}

/// Check the rule files under `root`.
///
/// # Errors
///
/// Fails when a rule file or a folder of them cannot be read.
pub(crate) fn run(root: &Path) -> Result<Vec<AgentFiles>, ReadError> {
    let mut refusals = Vec::new();
    under(root, Path::new("AGENTS.md"), AGENTS_LIMIT, &mut refusals)?;
    for folder in RULE_FOLDERS {
        for path in markdown_in(root, folder)? {
            under(root, &path, RULE_LIMIT, &mut refusals)?;
        }
    }
    if files::read(&root.join("CLAUDE.md"))? != CLAUDE {
        refusals.push(AgentFiles::ClaudeNotImport);
    }
    Ok(refusals)
}

/// Refuse the file at `path` under `root` unless it has fewer than `limit`
/// lines.
fn under(
    root: &Path,
    path: &Path,
    limit: usize,
    refusals: &mut Vec<AgentFiles>,
) -> Result<(), ReadError> {
    let lines = files::splitlines(&files::read(&root.join(path))?).len();
    if lines >= limit {
        refusals.push(AgentFiles::TooLong {
            path: path.to_path_buf(),
            lines,
            limit,
        });
    }
    Ok(())
}

/// The `.md` files directly in `folder` under `root`, by name, as paths
/// from `root`. A missing folder has none.
fn markdown_in(root: &Path, folder: &str) -> Result<Vec<PathBuf>, ReadError> {
    let dir = root.join(folder);
    let mut paths = Vec::new();
    for entry in files::entries_if_any(&dir)? {
        let name = entry.file_name();
        if Path::new(&name).extension().is_some_and(|e| e == "md") && entry.path().is_file() {
            paths.push(Path::new(folder).join(name));
        }
    }
    paths.sort();
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use std::fmt::Write as _;

    use test_assert::{assert_err, assert_len, assert_that};

    use super::*;

    /// A tree with every file at its limit's last good length, then the
    /// given files: `(path, lines)`, or `CLAUDE.md` with text.
    #[track_caller]
    fn tree(lengths: &[(&str, usize)], claude: Option<&str>) -> tempfile::TempDir {
        let numbered = |n: usize| {
            (1..=n).fold(String::new(), |mut out, i| {
                writeln!(out, "{i}").unwrap();
                out
            })
        };
        let dir = crate::support::tree(&[
            ("CLAUDE.md", claude.unwrap_or(CLAUDE)),
            ("AGENTS.md", &numbered(149)),
            ("docs/agents/rust.md", &numbered(199)),
        ]);
        fs::create_dir_all(dir.path().join("docs/agents/ref")).unwrap();
        for (path, n) in lengths {
            crate::support::write_file(&dir.path().join(path), &numbered(*n));
        }
        dir
    }

    /// What the check refuses in that tree.
    #[track_caller]
    fn refusals(lengths: &[(&str, usize)], claude: Option<&str>) -> Vec<AgentFiles> {
        run(tree(lengths, claude).path()).unwrap()
    }

    #[test]
    fn every_file_under_its_limit_passes() {
        assert_eq!(refusals(&[], None), []);
    }

    #[test]
    fn agents_md_at_150_lines_is_refused() {
        let found = refusals(&[("AGENTS.md", 150)], None);
        assert_eq!(
            found,
            [AgentFiles::TooLong {
                path: PathBuf::from("AGENTS.md"),
                lines: 150,
                limit: 150
            }]
        );
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            Refusal::new(
                Place::File(PathBuf::from("AGENTS.md")),
                "does this file still hold one task? It has 150 lines, and the limit is under 150.",
                "If it holds two tasks, split it by task first. See \"When a file grows\" in docs/agents/maintaining-rules.md. If it still holds one task, delete prose a check now enforces, merge rules, or move long examples to docs/agents/ref/."
            )
        );
    }

    #[test]
    fn a_rule_file_over_its_limit_reports_its_count_and_the_shortenings() {
        let found = refusals(&[("docs/agents/rust.md", 230)], None);
        assert_eq!(
            found,
            [AgentFiles::TooLong {
                path: PathBuf::from("docs/agents/rust.md"),
                lines: 230,
                limit: 200
            }]
        );
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            Refusal::new(
                Place::File(PathBuf::from("docs/agents/rust.md")),
                "does this file still hold one task? It has 230 lines, and the limit is under 200.",
                "If it holds two tasks, split it by task first. See \"When a file grows\" in docs/agents/maintaining-rules.md. If it still holds one task, delete prose a check now enforces, merge rules, or move long examples to docs/agents/ref/."
            )
        );
    }

    #[test]
    fn a_rule_file_at_200_lines_is_refused() {
        let found = refusals(&[("docs/agents/rust.md", 200)], None);
        assert_eq!(
            found,
            [AgentFiles::TooLong {
                path: PathBuf::from("docs/agents/rust.md"),
                lines: 200,
                limit: 200
            }]
        );
    }

    #[test]
    fn a_reference_file_at_200_lines_is_refused() {
        let found = refusals(&[("docs/agents/ref/long.md", 200)], None);
        assert_eq!(
            found,
            [AgentFiles::TooLong {
                path: PathBuf::from("docs/agents/ref/long.md"),
                lines: 200,
                limit: 200
            }]
        );
    }

    #[test]
    fn a_reference_file_at_199_lines_passes() {
        assert_eq!(refusals(&[("docs/agents/ref/long.md", 199)], None), []);
    }

    #[test]
    fn claude_md_with_a_rule_in_it_is_refused() {
        let found = refusals(&[], Some("@AGENTS.md\nAlso log less.\n"));
        assert_eq!(found, [AgentFiles::ClaudeNotImport]);
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            Refusal::new(
                Place::File(PathBuf::from("CLAUDE.md")),
                "it is not the one line @AGENTS.md.",
                "Put rules in AGENTS.md or docs/agents/, and make CLAUDE.md import AGENTS.md only."
            )
        );
    }

    #[test]
    fn a_missing_reference_folder_has_no_files() {
        let dir = tree(&[], None);
        fs::remove_dir(dir.path().join("docs/agents/ref")).unwrap();
        assert_eq!(run(dir.path()).unwrap(), []);
    }

    #[test]
    fn only_markdown_files_count() {
        let dir = tree(&[("docs/agents/notes.txt", 300)], None);
        fs::create_dir_all(dir.path().join("docs/agents/old.md")).unwrap();
        assert_eq!(run(dir.path()).unwrap(), []);
    }

    #[test]
    fn hidden_markdown_files_count_too() {
        let dir = tree(&[("docs/agents/.draft.md", 300)], None);
        assert_len!(
            "the refusals of a hidden rule file of 300 lines",
            1,
            &run(dir.path()).unwrap()
        );
    }

    #[test]
    fn form_feeds_end_lines_as_python_counts_them() {
        let dir = tree(&[], None);
        fs::write(
            dir.path().join("AGENTS.md"),
            format!("{}{}", "a\n".repeat(100), "b\x0c".repeat(60)),
        )
        .unwrap();
        let found = run(dir.path()).unwrap();
        assert_eq!(
            found,
            [AgentFiles::TooLong {
                path: PathBuf::from("AGENTS.md"),
                lines: 160,
                limit: 150
            }]
        );
    }

    #[test]
    fn a_reference_folder_that_is_a_file_is_an_error() {
        let dir = tree(&[], None);
        fs::remove_dir(dir.path().join("docs/agents/ref")).unwrap();
        fs::write(dir.path().join("docs/agents/ref"), "").unwrap();
        let err = assert_err!(
            "the run with a file as the reference folder",
            run(dir.path())
        );
        assert_that!(
            "the path the error names",
            "a path that ends with docs/agents/ref",
            &err.path,
            |path| path.ends_with("docs/agents/ref")
        );
    }

    #[test]
    fn a_missing_agents_md_is_an_error() {
        let dir = tree(&[], None);
        fs::remove_file(dir.path().join("AGENTS.md")).unwrap();
        let err = assert_err!("the run without the agents file", run(dir.path()));
        assert_that!(
            "the path the error names",
            "a path that ends with AGENTS.md",
            &err.path,
            |path| path.ends_with("AGENTS.md")
        );
    }
}
