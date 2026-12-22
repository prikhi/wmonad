//! `console-places`: writing to stdout or stderr happens only in a
//! program's `console` module, or in the log hub's stderr sink
//! (`docs/agents/logging.md`).
//!
//! `clippy.toml` disallows `std::io::stdout` and `std::io::stderr`, and
//! lists nothing else, so every exception to that rule names clippy's
//! disallowed-methods lint. This check refuses that name in any Rust file
//! but a `console.rs` and the sink.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::files::{self, ListError, ReadError};
use crate::refusal::Refusal;

/// The lint every exception to the output rule names, spelled in pieces
/// so this file does not hold it.
const LINT: &str = concat!("clippy", "::", "disallowed_methods");
/// The file name a program's console module has.
const CONSOLE_FILE: &str = "console.rs";
/// The log hub's stderr sink, which owns the compositor's stderr.
const LOG_SINK: &str = "crates/wmonad-comp/src/log/stderr.rs";

/// Code outside a console module that writes to stdout or stderr.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ConsolePlace {
    /// The file.
    pub(crate) path: PathBuf,
    /// The line, from 1.
    pub(crate) line: usize,
}

impl Refusal for ConsolePlace {
    const CHECK: &'static str = "console-places";

    fn place(&self) -> String {
        format!("{}:{}", self.path.display(), self.line)
    }

    fn what(&self) -> String {
        "stdout or stderr is written outside a console module.".to_owned()
    }

    fn fix(&self) -> String {
        "Log it, or show it from the program's console.rs if its job is to show it to a person. Rules: docs/agents/logging.md.".to_owned()
    }
}

/// Why `console-places` could not run.
#[derive(Debug, Error)]
pub(crate) enum ConsolePlacesError {
    /// The source files could not be listed.
    #[error(transparent)]
    List(#[from] ListError),
    /// A source file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
}

/// Check `paths`, or every Rust file under `crates/` that git knows about
/// when there are none.
///
/// # Errors
///
/// Fails when the files cannot be listed or one cannot be read.
pub(crate) fn run(paths: &[PathBuf]) -> Result<Vec<ConsolePlace>, ConsolePlacesError> {
    let listed;
    let paths = if paths.is_empty() {
        listed = files::git_files(Path::new("."), &["crates"])?;
        &listed
    } else {
        paths
    };
    let mut refusals = Vec::new();
    for path in paths {
        if path.extension().is_some_and(|ext| ext == "rs") && !allowed(path) {
            refusals.extend(check(path, &files::read(path)?));
        }
    }
    Ok(refusals)
}

/// Whether `path` may write to stdout or stderr.
fn allowed(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == CONSOLE_FILE) || path.ends_with(LOG_SINK)
}

/// Each line of `text` that names the lint.
fn check(path: &Path, text: &str) -> Vec<ConsolePlace> {
    files::splitlines(text)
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
    use std::fs;

    use super::*;
    use crate::refusal::report;

    /// An `expect` of the lint, built here so this file never holds it.
    fn exception() -> String {
        format!(
            "#[expect({}, reason = \"output\")]\n",
            ["clippy", "disallowed_methods"].join("::")
        )
    }

    /// Write `files` under a scratch root and run the check on them.
    fn refusals(files: &[(&str, &str)]) -> Vec<ConsolePlace> {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = files
            .iter()
            .map(|(path, text)| {
                let file = dir.path().join(path);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(&file, text).unwrap();
                file
            })
            .collect();
        run(&paths)
            .unwrap()
            .into_iter()
            .map(|r| ConsolePlace {
                path: r.path.strip_prefix(dir.path()).unwrap().to_path_buf(),
                line: r.line,
            })
            .collect()
    }

    #[test]
    fn an_output_module_may_write() {
        let text = format!("//! Output.\n{}fn out() {{}}\n", exception());
        assert_eq!(refusals(&[("crates/a/src/console.rs", &text)]), []);
    }

    #[test]
    fn the_log_sink_may_write() {
        // Named here, not read from LOG_SINK, so a change to it shows.
        let sink = "crates/wmonad-comp/src/log/stderr.rs";
        assert_eq!(refusals(&[(sink, &exception())]), []);
    }

    #[test]
    fn any_other_file_may_not() {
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
    fn a_file_merely_named_like_the_sink_may_not() {
        let found = refusals(&[("crates/b/src/log/stderr.rs", &exception())]);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn files_that_are_not_rust_are_skipped() {
        assert_eq!(refusals(&[("crates/a/README.md", &exception())]), []);
    }

    #[test]
    fn the_report_names_the_place_and_the_fix() {
        let found = [ConsolePlace {
            path: PathBuf::from("crates/a/src/main.rs"),
            line: 3,
        }];
        assert_eq!(
            report(&found),
            "\nconsole-places: crates/a/src/main.rs:3: stdout or stderr is written outside a console module.\n    Log it, or show it from the program's console.rs if its job is to show it to a person. Rules: docs/agents/logging.md."
        );
    }
}
