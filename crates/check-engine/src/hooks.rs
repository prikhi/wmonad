//! The hooks file: the registry's entries as the git hook runner needs
//! them, in JSON, for the build of the hooks to read.
//!
//! Each entry that has a hook gives its name, its description as the
//! hook's label, its kind (`files`, `tree` or `message`), and its two
//! expressions as the hook's file filter (`files`) and the files it leaves
//! out (`exclude`), each `null` when it has none. A Branch entry, and a
//! Tree entry that stays out of the hook, have no hook.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use thiserror::Error;

use crate::registry::{Entry, Hook as EntryHook, Kind, Scope};

/// One hook, as the file holds it.
#[derive(Debug, Serialize)]
struct Hook<'a> {
    name: &'a str,
    description: &'a str,
    kind: &'a str,
    files: Option<&'a str>,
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
        .filter_map(|entry| {
            let (kind, scope): (_, Option<Scope>) = match entry.kind {
                Kind::Files { scope, .. } => ("files", Some(scope)),
                Kind::Tree {
                    hook: EntryHook::On(scope),
                    ..
                } => ("tree", Some(scope)),
                Kind::Message { .. } => ("message", None),
                Kind::Tree {
                    hook: EntryHook::Out(_),
                    ..
                }
                | Kind::Branch { .. } => return None,
            };
            Some(Hook {
                name: entry.name,
                description: entry.description,
                kind,
                files: scope.map(|scope| scope.takes),
                exclude: scope.and_then(|scope| scope.leaves_out),
            })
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
    use test_assert::{assert_err, assert_ok};

    use super::*;
    use crate::registry::Scope;
    use crate::testing::{entry, no_branch, no_message, no_tree, nothing, takes, with_kind};

    const ENTRIES: [Entry; 2] = [
        entry(
            "one",
            "the first",
            Scope {
                takes: r"\.md$",
                leaves_out: Some("^x/"),
            },
            nothing,
        ),
        entry("two", "the \"second\"", takes("^crates/"), nothing),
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
    fn only_the_entries_with_a_hook_are_listed_with_their_kind() {
        let entries = [
            with_kind(
                "tree",
                "in the hook",
                Kind::Tree {
                    hook: EntryHook::On(takes("^haskell/")),
                    check: no_tree,
                },
            ),
            with_kind(
                "slow",
                "out of the hook",
                Kind::Tree {
                    hook: EntryHook::Out("too slow"),
                    check: no_tree,
                },
            ),
            with_kind("branch", "a branch", Kind::Branch { check: no_branch }),
            with_kind("msg", "a message", Kind::Message { check: no_message }),
        ];
        assert_eq!(
            render(&entries),
            r#"[
  {
    "name": "tree",
    "description": "in the hook",
    "kind": "tree",
    "files": "^haskell/",
    "exclude": null
  },
  {
    "name": "msg",
    "description": "a message",
    "kind": "message",
    "files": null,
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
