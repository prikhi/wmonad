//! `hooks-file`: the committed hooks file is what the registry writes
//! (ADR 0037, "Generated hooks").
//!
//! The dev shell builds the git hooks from `nix/checks.json`, so a registry
//! change that is not written out would leave the hooks behind it.

use std::io;
use std::path::{Path, PathBuf};

use check_engine::{Entry, Place, Refusal, hooks};

use crate::files::{self, ReadError};

/// The hooks file, from the root.
pub(crate) const HOOKS_FILE: &str = "nix/checks.json";

/// The hooks file differs from what the registry writes, or is missing.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stale;

impl From<Stale> for Refusal {
    fn from(Stale: Stale) -> Self {
        Self::new(
            Place::File(PathBuf::from(HOOKS_FILE)),
            "the hooks file is not what the registry writes.",
            "Run `cargo run -q --locked -p xtask -- check --write-hooks`, and commit the file.",
        )
    }
}

/// Whether the hooks file under `root` is what `entries` write.
///
/// # Errors
///
/// Fails when the file is there but cannot be read.
pub(crate) fn run(root: &Path, entries: &[Entry]) -> Result<Vec<Stale>, ReadError> {
    let written = match files::read(&root.join(HOOKS_FILE)) {
        Ok(text) => Some(text),
        Err(err) if err.source.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    Ok(
        if written.as_deref() == Some(hooks::render(entries).as_str()) {
            Vec::new()
        } else {
            vec![Stale]
        },
    )
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_err, assert_ok};

    use super::*;
    use crate::checks::REGISTRY;
    use crate::support::tree;

    #[test]
    fn the_file_the_registry_writes_passes() {
        let dir = tree(&[(HOOKS_FILE, &hooks::render(REGISTRY))]);
        assert_eq!(assert_ok!("the check", run(dir.path(), REGISTRY)), []);
    }

    #[test]
    fn a_file_that_differs_is_refused() {
        let stale = hooks::render(REGISTRY).replace("no-em-dash", "no-dash");
        let dir = tree(&[(HOOKS_FILE, &stale)]);
        assert_eq!(assert_ok!("the check", run(dir.path(), REGISTRY)), [Stale]);
    }

    #[test]
    fn a_missing_file_is_refused() {
        let dir = tree(&[]);
        assert_eq!(assert_ok!("the check", run(dir.path(), REGISTRY)), [Stale]);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_an_error() {
        // A folder where the file goes.
        let dir = tree(&[("nix/checks.json/inner", "")]);
        assert_err!(
            "the run over a folder in the file's place",
            run(dir.path(), REGISTRY)
        );
    }

    #[test]
    fn the_refusal_names_the_command_that_writes_the_file() {
        assert_eq!(
            Refusal::from(Stale),
            Refusal::new(
                Place::File(PathBuf::from("nix/checks.json")),
                "the hooks file is not what the registry writes.",
                "Run `cargo run -q --locked -p xtask -- check --write-hooks`, and commit the file."
            )
        );
    }
}
