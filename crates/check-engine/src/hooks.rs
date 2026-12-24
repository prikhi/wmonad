//! The hooks file: the registry's entries as the git hook runner needs
//! them, in JSON, for the build of the hooks to read.
//!
//! Each entry gives its name, its description as the hook's label, its
//! kind, and its two expressions as the hook's file filter (`files`) and
//! the files it leaves out (`exclude`, or `null`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use thiserror::Error;

use crate::registry::{Entry, Kind};

/// One hook, as the file holds it.
#[derive(Debug, Serialize)]
struct Hook<'a> {
    name: &'a str,
    description: &'a str,
    kind: &'a str,
    files: &'a str,
    exclude: Option<&'a str>,
}

/// The hooks file could not be written.
#[derive(Debug, Error)]
#[error("could not write {path}: {source}", path = .path.display())]
pub struct WriteError {
    /// The file.
    pub path: PathBuf,
    /// What failed.
    pub source: io::Error,
}

/// The hooks file's text for `entries`, in registry order, with a newline
/// at the end.
#[must_use]
pub fn render(entries: &[Entry]) -> String {
    let hooks: Vec<Hook<'_>> = entries
        .iter()
        .map(|entry| {
            let Kind::Files { scope, .. } = entry.kind;
            Hook {
                name: entry.name,
                description: entry.description,
                kind: "files",
                files: scope.takes,
                exclude: scope.leaves_out,
            }
        })
        .collect();
    let mut text = serde_json::to_string_pretty(&hooks)
        .unwrap_or_else(|err| unreachable!("a list of string fields is JSON: {err}"));
    text.push('\n');
    text
}

/// Write the hooks file for `entries` to `path` from `root`, making its
/// folder first.
///
/// # Errors
///
/// Fails when the folder or the file cannot be written.
pub fn write(root: &Path, path: &Path, entries: &[Entry]) -> Result<(), WriteError> {
    let full = root.join(path);
    let error = |source| WriteError {
        path: path.to_path_buf(),
        source,
    };
    if let Some(folder) = full.parent() {
        fs::create_dir_all(folder).map_err(error)?;
    }
    fs::write(&full, render(entries)).map_err(error)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use test_assert::{assert_err, assert_ok};

    use super::*;
    use crate::refusal::{CouldNotRun, Refusal};
    use crate::registry::{Input, Rules, Scope};

    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the signature of a Files check"
    )]
    fn nothing(_: &Input<'_>, _: &[PathBuf]) -> Result<Vec<Refusal>, CouldNotRun> {
        Ok(Vec::new())
    }

    const ENTRIES: [Entry; 2] = [
        Entry {
            name: "one",
            description: "the first",
            rules: Rules {
                file: "r.md",
                section: None,
            },
            kind: Kind::Files {
                scope: Scope {
                    takes: r"\.md$",
                    leaves_out: Some("^x/"),
                },
                check: nothing,
            },
        },
        Entry {
            name: "two",
            description: "the \"second\"",
            rules: Rules {
                file: "r.md",
                section: None,
            },
            kind: Kind::Files {
                scope: Scope {
                    takes: "^crates/",
                    leaves_out: None,
                },
                check: nothing,
            },
        },
    ];

    #[test]
    fn the_file_lists_each_entry_in_order() {
        assert_eq!(
            render(&ENTRIES),
            r#"[
  {
    "name": "one",
    "description": "the first",
    "kind": "files",
    "files": "\\.md$",
    "exclude": "^x/"
  },
  {
    "name": "two",
    "description": "the \"second\"",
    "kind": "files",
    "files": "^crates/",
    "exclude": null
  }
]
"#
        );
    }

    #[test]
    fn write_makes_the_folder_and_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = Path::new("nix/checks.json");
        assert_ok!("the write", write(dir.path(), path, &ENTRIES));
        let written = fs::read_to_string(dir.path().join(path)).unwrap();
        assert_eq!(written, render(&ENTRIES));
    }

    #[test]
    fn a_write_that_fails_names_the_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("nix"), "a file, not a folder").unwrap();
        let path = Path::new("nix/checks.json");
        let err = assert_err!("the write under a file", write(dir.path(), path, &ENTRIES));
        assert_eq!(err.path, path);
    }
}
