//! `console-places`: writing to stdout or stderr happens only in a
//! program's `console` module, or in the log hub's stderr sink
//! (`docs/agents/logging.md`).
//!
//! `clippy.toml` disallows `std::io::stdout` and `std::io::stderr`, and
//! lists nothing else, so every exception to that rule names clippy's
//! disallowed-methods lint. This check refuses that name in any Rust file
//! but a `console.rs` and the sink, which its scope leaves out.

use std::path::{Path, PathBuf};

use check_engine::files::{self, ReadError};
use check_engine::{Input, Place, Refusal};

/// The lint every exception to the output rule names, spelled in pieces
/// so this file does not hold it.
const LINT: &str = concat!("clippy", "::", "disallowed_methods");

/// Code outside a console module that writes to stdout or stderr.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ConsolePlace {
    /// The file.
    pub(crate) path: PathBuf,
    /// The line, from 1.
    pub(crate) line: usize,
}

impl From<ConsolePlace> for Refusal {
    fn from(place: ConsolePlace) -> Self {
        Self::new(
            Place::Line(place.path, place.line),
            "stdout or stderr is written outside a console module.",
            "Log it, or show it from the program's console.rs if its job is to show it to a person.",
        )
    }
}

/// Each line of `paths`, from the root, that names the lint.
///
/// # Errors
///
/// Fails when a file cannot be read.
pub(crate) fn run(input: &Input<'_>, paths: &[PathBuf]) -> Result<Vec<ConsolePlace>, ReadError> {
    files::each(input.root, paths, check)
}

/// Each line of `text` that names the lint.
fn check(path: &Path, text: &str) -> Vec<ConsolePlace> {
    crate::files::splitlines(text)
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains(LINT))
        .map(|(index, _)| ConsolePlace {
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
    use crate::support::{hide, tree};

    /// An `expect` of the lint, built here so this file never holds it.
    fn exception() -> String {
        hide(
            "#[expect({lint}, reason = \"output\")]\n",
            &[("lint", "clippy::disallowed_m\u{65}thods")],
        )
    }

    /// Write `files` under a scratch root and run the check on them.
    #[track_caller]
    fn refusals(files: &[(&str, &str)]) -> Vec<ConsolePlace> {
        let dir = tree(files);
        let input = Input {
            root: dir.path(),
            runner: &System,
        };
        let paths: Vec<PathBuf> = files.iter().map(|(path, _)| PathBuf::from(path)).collect();
        run(&input, &paths).unwrap()
    }

    #[test]
    fn a_file_without_the_lint_passes() {
        assert_eq!(refusals(&[("crates/a/src/main.rs", "fn main() {}\n")]), []);
    }

    #[test]
    fn each_line_that_names_the_lint_is_refused() {
        let text = format!("//! Main.\n\n{}fn main() {{}}\n", exception());
        assert_eq!(
            refusals(&[
                ("crates/a/src/main.rs", &text),
                ("crates/a/tests/t.rs", &text)
            ]),
            [
                ConsolePlace {
                    path: PathBuf::from("crates/a/src/main.rs"),
                    line: 3
                },
                ConsolePlace {
                    path: PathBuf::from("crates/a/tests/t.rs"),
                    line: 3
                },
            ]
        );
    }

    #[test]
    fn the_refusal_names_the_place_and_the_fix() {
        let found = ConsolePlace {
            path: PathBuf::from("crates/a/src/main.rs"),
            line: 3,
        };
        assert_eq!(
            Refusal::from(found),
            at_line(
                "crates/a/src/main.rs",
                3,
                "stdout or stderr is written outside a console module.",
                "Log it, or show it from the program's console.rs if its job is to show it to a person."
            )
        );
    }
}
