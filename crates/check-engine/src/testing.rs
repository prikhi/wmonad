//! Small helpers for the engine's own unit tests: stand-in checks and
//! entries. The checks' tests use `check-engine-test-support` instead.

use std::path::PathBuf;

use crate::refusal::{CouldNotRun, Place, Refusal};
use crate::registry::{Entry, Input, Kind, Rules, Scope};

/// The rules of every test entry.
pub(crate) const RULES: Rules = Rules {
    file: "rules.md",
    section: None,
};

/// A check that refuses nothing.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it has the signature of a Files check"
)]
pub(crate) fn nothing(_: &Input<'_>, _: &[PathBuf]) -> Result<Vec<Refusal>, CouldNotRun> {
    Ok(Vec::new())
}

/// A check that refuses each file it gets.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it has the signature of a Files check"
)]
pub(crate) fn each_file(_: &Input<'_>, files: &[PathBuf]) -> Result<Vec<Refusal>, CouldNotRun> {
    Ok(files
        .iter()
        .map(|path| Refusal::new(Place::File(path.clone()), "got", "fix"))
        .collect())
}

/// A Files entry named `name`, with `description`, over `scope`.
pub(crate) const fn entry(
    name: &'static str,
    description: &'static str,
    scope: Scope,
    check: crate::registry::FilesCheck,
) -> Entry {
    Entry {
        name,
        description,
        rules: RULES,
        kind: Kind::Files { scope, check },
    }
}

/// A scope that takes the files `takes` matches.
pub(crate) const fn takes(takes: &'static str) -> Scope {
    Scope {
        takes,
        leaves_out: None,
    }
}
