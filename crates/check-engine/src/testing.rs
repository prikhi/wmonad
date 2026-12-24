//! Small helpers for the engine's own unit tests: stand-in checks and
//! entries, scratch folders and git runs. The checks' tests use
//! `check-engine-test-support` instead.

use std::fs;
use std::path::{Path, PathBuf};

use test_assert::{assert_exit, hint};

use crate::files::git;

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
    with_kind(name, description, Kind::Files { scope, check })
}

/// An entry named `name`, with `description`, of `kind`, with no options.
pub(crate) const fn with_kind(name: &'static str, description: &'static str, kind: Kind) -> Entry {
    Entry {
        name,
        description,
        rules: RULES,
        options: &[],
        kind,
    }
}

/// A scope that takes the files `takes` matches.
pub(crate) const fn takes(takes: &'static str) -> Scope {
    Scope {
        takes,
        leaves_out: None,
    }
}

/// A Tree check that refuses nothing.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it has the signature of a Tree check"
)]
pub(crate) fn no_tree(_: &Input<'_>, _: Option<&str>) -> Result<Vec<Refusal>, CouldNotRun> {
    Ok(Vec::new())
}

/// A Branch check that refuses nothing.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it has the signature of a Branch check"
)]
pub(crate) fn no_branch(_: &Input<'_>, _: &str) -> Result<Vec<Refusal>, CouldNotRun> {
    Ok(Vec::new())
}

/// A Message check that refuses nothing.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it has the signature of a Message check"
)]
pub(crate) fn no_message(_: &Input<'_>, _: &Path) -> Result<Vec<Refusal>, CouldNotRun> {
    Ok(Vec::new())
}

/// A scratch folder holding `files`, each a path and its text.
#[track_caller]
pub(crate) fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

/// Run git in `dir` with no inherited settings, and fail on a refusal.
#[track_caller]
pub(crate) fn run_git(dir: &Path, args: &[&str]) {
    let out = git(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(args)
        .output()
        .unwrap();
    assert_exit(
        &hint!("the git run with").with(format!("{args:?}")),
        0,
        &out,
    );
}
