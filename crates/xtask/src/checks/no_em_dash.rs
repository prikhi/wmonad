//! `no-em-dash`: refuse em-dashes in Markdown (`docs/agents/docs-style.md`).
//!
//! An em-dash joins thoughts that read better as two sentences or a list.

use std::path::{Path, PathBuf};

use crate::files::{self, FilesError};
use crate::refusal::Refusal;

const EM_DASH: char = '\u{2014}';

/// A line with an em-dash.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct EmDash {
    /// The file.
    pub(crate) path: PathBuf,
    /// The line number, from 1.
    pub(crate) line: usize,
}

impl Refusal for EmDash {
    const CHECK: &'static str = "no-em-dash";

    fn place(&self) -> String {
        format!("{}:{}", self.path.display(), self.line)
    }

    fn what(&self) -> String {
        "the line has an em-dash.".to_owned()
    }

    fn fix(&self) -> String {
        "Write two sentences, or use a colon or a list (docs/agents/docs-style.md).".to_owned()
    }
}

/// Check `paths`, or every Markdown file git knows about when there are
/// none.
///
/// # Errors
///
/// Fails when the files cannot be listed or read.
pub(crate) fn run(paths: &[PathBuf]) -> Result<Vec<EmDash>, FilesError> {
    let listed;
    let paths = if paths.is_empty() {
        listed = files::git_files(Path::new("."), "*.md")?;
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

/// The em-dashes in one file's text.
fn check(path: &Path, text: &str) -> Vec<EmDash> {
    text.lines()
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
    use super::*;
    use crate::refusal::report;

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
            report(&found),
            "\nno-em-dash: page.md:2: the line has an em-dash.\n    Write two sentences, or use a colon or a list (docs/agents/docs-style.md)."
        );
    }

    #[test]
    fn run_reads_the_files_it_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let (clean, dashed) = (dir.path().join("ok.md"), dir.path().join("dash.md"));
        std::fs::write(&clean, "Fine.\n").unwrap();
        std::fs::write(&dashed, "A \u{2014} b.\n").unwrap();
        let found = run(&[clean.clone(), dashed.clone()]).unwrap();
        assert_eq!(
            found,
            [EmDash {
                path: dashed,
                line: 1
            }]
        );
        assert_eq!(run(&[clean]).unwrap(), []);
    }

    #[test]
    fn an_en_dash_and_a_hyphen_pass() {
        assert_eq!(refusals("A range 1\u{2013}2 and a well-known word.\n"), []);
    }
}
