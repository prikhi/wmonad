//! `frozen-vectors`: a vector the merge base holds never changes or goes
//! (`docs/agents/protocol.md`, "Rules").
//!
//! `just gen` writes a missing vector and never rewrites one. A hand edit
//! both codecs still decode, or a removed vector, passes `gen`. This
//! check covers what `gen` cannot see: a vector of the merge base,
//! edited or removed by hand, against the branch this one merges into.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use check_engine::{Place, Refusal};
use thiserror::Error;

use crate::codegen::vectors::VECTORS;
use crate::files::{GitError, git_stdout_bytes, merge_base};

/// What `frozen-vectors` refuses.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FrozenVectors {
    /// A vector the merge base holds, with different bytes at `HEAD`.
    Changed {
        /// The vector, from the repository root.
        path: PathBuf,
    },
    /// A vector the merge base holds, gone at `HEAD`.
    Removed {
        /// The vector, from the repository root.
        path: PathBuf,
    },
}

impl From<FrozenVectors> for Refusal {
    fn from(found: FrozenVectors) -> Self {
        let (path, what) = match found {
            FrozenVectors::Changed { path } => (path, "this vector changed."),
            FrozenVectors::Removed { path } => (path, "this vector went."),
        };
        Self::new(
            Place::File(path),
            what,
            "Put it back as it was: a vector is never edited or removed. A new message or version gets a new vector, which `just gen` writes.",
        )
    }
}

/// Why the vectors could not be compared with the base's.
#[derive(Debug, Error)]
pub(crate) enum FrozenVectorsError {
    /// Git could not find the merge base or list the vectors.
    #[error(transparent)]
    Git(#[from] GitError),
}

/// Check the vectors at `HEAD` in `dir` against the ones at its merge base
/// with `base`, the branch it merges into, such as `origin/master`.
///
/// # Errors
///
/// Fails when git cannot find the merge base or list the vectors.
pub(crate) fn run(dir: &Path, base: &str) -> Result<Vec<FrozenVectors>, FrozenVectorsError> {
    let base_commit = merge_base(dir, base)?;
    let before = vectors_at(dir, &base_commit)?;
    let after = vectors_at(dir, "HEAD")?;
    Ok(before
        .into_iter()
        .filter_map(|(path, oid)| match after.get(&path) {
            Some(after_oid) if *after_oid == oid => None,
            Some(_) => Some(FrozenVectors::Changed { path }),
            None => Some(FrozenVectors::Removed { path }),
        })
        .collect())
}

/// Each vector at `commit`, by its path from the root and its blob id.
///
/// # Errors
///
/// Fails when git cannot list the vectors at `commit`.
fn vectors_at(dir: &Path, commit: &str) -> Result<BTreeMap<PathBuf, String>, FrozenVectorsError> {
    let listed = git_stdout_bytes(dir, &["ls-tree", "-r", "-z", commit, "--", VECTORS])?;
    let mut found = BTreeMap::new();
    for entry in listed.split(|&byte| byte == 0) {
        let Some(tab) = entry.iter().position(|&byte| byte == b'\t') else {
            continue;
        };
        let (header, path) = entry.split_at(tab);
        if let Some(oid) = header.split(u8::is_ascii_whitespace).nth(2)
            && let Ok(oid) = std::str::from_utf8(oid)
        {
            found.insert(PathBuf::from(OsStr::from_bytes(&path[1..])), oid.to_owned());
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use test_assert::{assert_len, assert_matches, assert_same_elements};

    use super::*;
    use crate::support::Repo;

    /// A repository whose master holds `base` and a topic branch that
    /// commits `topic`.
    #[track_caller]
    fn branch(base: &[(&str, &str)], topic: &[(&str, &str)]) -> Repo {
        let repo = Repo::init();
        let mut files = vec![("README.md", "base\n")];
        files.extend_from_slice(base);
        repo.commit(&files, "base");
        repo.git(&["checkout", "-q", "-b", "topic"]);
        repo.commit(topic, "change");
        repo
    }

    /// What the check refuses on that branch.
    #[track_caller]
    fn refusals(base: &[(&str, &str)], topic: &[(&str, &str)]) -> Vec<FrozenVectors> {
        run(branch(base, topic).path(), "master").unwrap()
    }

    /// A vector's path under `protocol/vectors/1.0/session/`, named
    /// `A<byte>.cbor`, so a name that is not UTF-8 stays as its bytes.
    fn raw_path(byte: u8) -> PathBuf {
        let mut bytes = b"protocol/vectors/1.0/session/A".to_vec();
        bytes.push(byte);
        bytes.extend_from_slice(b".cbor");
        PathBuf::from(OsStr::from_bytes(&bytes))
    }

    /// Stage everything in `repo` and commit it as `message`.
    #[track_caller]
    fn commit_raw(repo: &Repo, message: &str) {
        repo.git(&["add", "-A"]);
        repo.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            message,
        ]);
    }

    /// What the check refuses when a topic branch edits only the vector
    /// named `A<byte>.cbor`, of the two base vectors named with `0xfe`
    /// and `0xff` in that place.
    #[track_caller]
    fn refusals_editing_one_non_utf8_name(byte: u8) -> Vec<FrozenVectors> {
        let repo = Repo::init();
        for (name, text) in [(0xfe, "base-fe\n"), (0xff, "base-ff\n")] {
            let path = raw_path(name);
            std::fs::create_dir_all(repo.path().join(path.parent().unwrap())).unwrap();
            std::fs::write(repo.path().join(&path), text).unwrap();
        }
        commit_raw(&repo, "base");
        repo.git(&["checkout", "-q", "-b", "topic"]);
        std::fs::write(repo.path().join(raw_path(byte)), "edited\n").unwrap();
        commit_raw(&repo, "edit");
        run(repo.path(), "master").unwrap()
    }

    /// The one refusal of `found`, at `path` and saying `what`.
    #[track_caller]
    fn assert_refusal(found: Vec<FrozenVectors>, path: impl Into<PathBuf>, what: &str) {
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            Refusal::new(
                Place::File(path.into()),
                what,
                "Put it back as it was: a vector is never edited or removed. A new message or version gets a new vector, which `just gen` writes."
            )
        );
    }

    #[test]
    fn waits_an_added_vector_passes() {
        assert_eq!(
            refusals(
                &[("protocol/vectors/1.0/session/Hello.cbor", "base\n")],
                &[("protocol/vectors/1.0/session/Hello.expected.cbor", "new\n")],
            ),
            []
        );
    }

    #[test]
    fn waits_an_edited_vector_is_refused() {
        let found = refusals(
            &[("protocol/vectors/1.0/session/Hello.cbor", "base\n")],
            &[("protocol/vectors/1.0/session/Hello.cbor", "edited\n")],
        );
        assert_eq!(
            found,
            [FrozenVectors::Changed {
                path: PathBuf::from("protocol/vectors/1.0/session/Hello.cbor")
            }]
        );
        assert_refusal(
            found,
            "protocol/vectors/1.0/session/Hello.cbor",
            "this vector changed.",
        );
    }

    #[test]
    fn waits_a_vector_with_non_utf8_bytes_edited_is_refused() {
        let repo = branch(
            &[("protocol/vectors/1.0/session/Hello.cbor", "base\n")],
            &[],
        );
        std::fs::write(
            repo.path().join("protocol/vectors/1.0/session/Hello.cbor"),
            [0, 0xff, 0xfe],
        )
        .unwrap();
        repo.commit(&[], "binary");
        assert_eq!(
            run(repo.path(), "master").unwrap(),
            [FrozenVectors::Changed {
                path: PathBuf::from("protocol/vectors/1.0/session/Hello.cbor")
            }]
        );
    }

    #[test]
    fn waits_an_edited_vector_with_a_non_ascii_name_is_refused() {
        assert_eq!(
            refusals(
                &[("protocol/vectors/1.0/session/Caf\u{e9}.cbor", "base\n")],
                &[("protocol/vectors/1.0/session/Caf\u{e9}.cbor", "edited\n")],
            ),
            [FrozenVectors::Changed {
                path: PathBuf::from("protocol/vectors/1.0/session/Caf\u{e9}.cbor")
            }]
        );
    }

    #[test]
    fn waits_vectors_whose_names_differ_only_in_a_non_utf8_byte_are_kept_apart() {
        assert_eq!(
            refusals_editing_one_non_utf8_name(0xfe),
            [FrozenVectors::Changed {
                path: raw_path(0xfe)
            }]
        );
        assert_eq!(
            refusals_editing_one_non_utf8_name(0xff),
            [FrozenVectors::Changed {
                path: raw_path(0xff)
            }]
        );
    }

    #[test]
    fn waits_a_removed_vector_is_refused() {
        let repo = branch(
            &[("protocol/vectors/1.0/session/Hello.cbor", "base\n")],
            &[],
        );
        std::fs::remove_file(repo.path().join("protocol/vectors/1.0/session/Hello.cbor")).unwrap();
        repo.commit(&[], "remove");
        let found = run(repo.path(), "master").unwrap();
        assert_eq!(
            found,
            [FrozenVectors::Removed {
                path: PathBuf::from("protocol/vectors/1.0/session/Hello.cbor")
            }]
        );
        assert_refusal(
            found,
            "protocol/vectors/1.0/session/Hello.cbor",
            "this vector went.",
        );
    }

    #[test]
    fn waits_a_renamed_vector_is_refused_at_its_old_path() {
        let repo = branch(
            &[("protocol/vectors/1.0/session/Hello.cbor", "base\n")],
            &[],
        );
        repo.git(&[
            "mv",
            "protocol/vectors/1.0/session/Hello.cbor",
            "protocol/vectors/1.0/session/HelloCopy.cbor",
        ]);
        repo.commit(&[], "rename");
        assert_eq!(
            run(repo.path(), "master").unwrap(),
            [FrozenVectors::Removed {
                path: PathBuf::from("protocol/vectors/1.0/session/Hello.cbor")
            }]
        );
    }

    #[test]
    fn waits_an_edited_vector_under_invalid_is_refused() {
        assert_eq!(
            refusals(
                &[("protocol/vectors/invalid/truncated.cbor", "base\n")],
                &[("protocol/vectors/invalid/truncated.cbor", "edited\n")],
            ),
            [FrozenVectors::Changed {
                path: PathBuf::from("protocol/vectors/invalid/truncated.cbor")
            }]
        );
    }

    #[test]
    fn waits_a_mode_only_change_passes() {
        let repo = branch(
            &[("protocol/vectors/1.0/session/Hello.cbor", "base\n")],
            &[],
        );
        let path = repo.path().join("protocol/vectors/1.0/session/Hello.cbor");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        repo.commit(&[], "mode");
        assert_eq!(run(repo.path(), "master").unwrap(), []);
    }

    #[test]
    fn waits_two_edited_vectors_give_two_refusals() {
        let found = refusals(
            &[
                ("protocol/vectors/1.0/session/Hello.cbor", "base\n"),
                ("protocol/vectors/1.0/session/SessionStart.cbor", "base\n"),
            ],
            &[
                ("protocol/vectors/1.0/session/SessionStart.cbor", "edited\n"),
                ("protocol/vectors/1.0/session/Hello.cbor", "edited\n"),
            ],
        );
        assert_same_elements!(
            "the refusals of two edited vectors",
            &[
                FrozenVectors::Changed {
                    path: PathBuf::from("protocol/vectors/1.0/session/Hello.cbor")
                },
                FrozenVectors::Changed {
                    path: PathBuf::from("protocol/vectors/1.0/session/SessionStart.cbor")
                },
            ],
            &found
        );
        assert_len!("the refusals of two edited vectors", 2, &found);
    }

    #[test]
    fn waits_a_branch_with_no_change_under_vectors_passes() {
        assert_eq!(
            refusals(
                &[("protocol/vectors/1.0/session/Hello.cbor", "base\n")],
                &[("README.md", "topic\n")],
            ),
            []
        );
    }

    #[test]
    fn waits_a_merge_base_with_no_corpus_passes() {
        assert_eq!(
            refusals(&[], &[("protocol/vectors/1.0/session/Hello.cbor", "new\n")],),
            []
        );
    }

    #[test]
    fn waits_an_unknown_base_is_an_error() {
        let repo = branch(
            &[("protocol/vectors/1.0/session/Hello.cbor", "base\n")],
            &[],
        );
        assert_matches!(
            "the run against a base that is not there",
            run(repo.path(), "no-such-branch"),
            Err(FrozenVectorsError::Git(_))
        );
    }
}
