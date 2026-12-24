//! `no-em-dash`: refuse em-dashes in Markdown (`docs/agents/docs-style.md`).
//!
//! An em-dash joins thoughts that read better as two sentences or a list.

use std::path::{Path, PathBuf};

use check_engine::files::{self, ReadError};
use check_engine::{Input, Place, Refusal};

const EM_DASH: char = '\u{2014}';

/// A line with an em-dash.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct EmDash {
    /// The file.
    pub(crate) path: PathBuf,
    /// The line number, from 1.
    pub(crate) line: usize,
}

impl From<EmDash> for Refusal {
    fn from(dash: EmDash) -> Self {
        Self::new(
            Place::Line(dash.path, dash.line),
            "the line has an em-dash.",
            "Write two sentences, or use a colon or a list.",
        )
    }
}

/// The em-dashes in `paths`, from the root.
///
/// # Errors
///
/// Fails when a file cannot be read.
pub(crate) fn run(input: &Input<'_>, paths: &[PathBuf]) -> Result<Vec<EmDash>, ReadError> {
    files::each(input.root, paths, check)
}

/// The em-dashes in one file's text.
fn check(path: &Path, text: &str) -> Vec<EmDash> {
    crate::files::universal_lines(text)
        .into_iter()
        .enumerate()
        .filter(|(_, line)| line.contains(EM_DASH))
        .map(|(index, _)| EmDash {
            path: path.to_path_buf(),
            line: index + 1,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use check_engine::System;
    use check_engine_test_support::at_line;

    use super::*;

    fn refusals(text: &str) -> Vec<EmDash> {
        check(Path::new("page.md"), text)
    }

    #[test]
    fn a_colon_instead_passes() {
        assert_eq!(refusals("Two parts: one and two.\n"), []);
    }

    #[test]
    fn an_em_dash_is_refused_with_its_line() {
        let found = refusals("Fine.\nTwo parts \u{2014} one and two.\n");
        assert_eq!(
            found,
            [EmDash {
                path: PathBuf::from("page.md"),
                line: 2
            }]
        );
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            at_line(
                "page.md",
                2,
                "the line has an em-dash.",
                "Write two sentences, or use a colon or a list."
            )
        );
    }

    #[test]
    fn run_reads_the_files_it_is_given() {
        let dir = crate::support::tree(&[("ok.md", "Fine.\n"), ("a/dash.md", "A \u{2014} b.\n")]);
        let input = Input {
            root: dir.path(),
            runner: &System,
        };
        let (clean, dashed) = (PathBuf::from("ok.md"), PathBuf::from("a/dash.md"));
        let found = run(&input, &[clean.clone(), dashed.clone()]).unwrap();
        assert_eq!(
            found,
            [EmDash {
                path: dashed,
                line: 1
            }]
        );
        assert_eq!(run(&input, &[clean]).unwrap(), []);
    }

    #[test]
    fn a_lone_carriage_return_ends_a_line() {
        let found = refusals("one\rtwo \u{2014} x\n");
        assert_eq!(found.iter().map(|e| e.line).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn an_en_dash_and_a_hyphen_pass() {
        assert_eq!(refusals("A range 1\u{2013}2 and a well-known word.\n"), []);
    }
}
