//! `versions-lock`: no line of `protocol/versions.lock` changes or goes
//! (ADR 0012).
//!
//! `just gen` adds a line for each new protocol version and refuses a
//! schema that changed while its version did not. This check covers what
//! `gen` cannot see: a line of an older version, edited or removed by hand,
//! against the branch this one merges into.

use std::path::Path;

use check_engine::{Place, Refusal};
use thiserror::Error;

use crate::codegen::lock::{self, Entry, LOCK, LockError};
use crate::command;
use crate::files;

/// What `versions-lock` refuses.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum VersionsLock {
    /// A line of the base's lock that this branch changed or removed.
    Changed {
        /// The line as the base has it.
        line: String,
    },
}

impl From<VersionsLock> for Refusal {
    fn from(found: VersionsLock) -> Self {
        let VersionsLock::Changed { line } = found;
        Self::new(
            Place::File(LOCK.into()),
            format!("the line `{line}` changed or went."),
            "Put it back as it was: a line is never edited or removed. A schema that changed takes a new version, which `just gen` adds.",
        )
    }
}

/// Why the lock could not be compared with the base's.
#[derive(Debug, Error)]
pub(crate) enum VersionsLockError {
    /// Git could not find the merge base or a lock.
    #[error("git {args} failed: {reason}")]
    Git {
        /// The git arguments.
        args: String,
        /// What git said, or why it could not run.
        reason: String,
    },
    /// A lock holds a line it cannot read.
    #[error(transparent)]
    Lock(#[from] LockError),
}

/// Check the lock at `HEAD` in `dir` against the one at its merge base with
/// `base`, the branch it merges into, such as `origin/master`.
///
/// # Errors
///
/// Fails when git cannot find the merge base or read a lock, or a lock
/// holds a line it cannot read.
pub(crate) fn run(dir: &Path, base: &str) -> Result<Vec<VersionsLock>, VersionsLockError> {
    let merge_base = git(dir, &["merge-base", base, "HEAD"])?;
    let before = locked(dir, merge_base.trim())?;
    let after = locked(dir, "HEAD")?;
    Ok(before
        .into_iter()
        .filter(|entry| !after.contains(entry))
        .map(|entry| VersionsLock::Changed {
            line: format!("{} {}", entry.version, entry.fingerprint),
        })
        .collect())
}

/// The lock's entries at `commit`, none when it has no lock.
fn locked(dir: &Path, commit: &str) -> Result<Vec<Entry>, VersionsLockError> {
    let listed = git(dir, &["ls-tree", "--name-only", commit, "--", LOCK])?;
    if listed.trim().is_empty() {
        return Ok(Vec::new());
    }
    let text = git(dir, &["show", &format!("{commit}:{LOCK}")])?;
    Ok(lock::entries(&text)?)
}

/// Run git with `args` in `dir`, and return what it printed.
fn git(dir: &Path, args: &[&str]) -> Result<String, VersionsLockError> {
    command::stdout(files::git(dir).args(args)).map_err(|e| VersionsLockError::Git {
        args: args.join(" "),
        reason: e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_len, assert_matches};

    use super::*;
    use crate::support::Repo;

    const BASE: &str = "# A comment.\n1.0 fnv1a64:0000000000000001\n";

    /// A repository whose master holds `base` as the lock, or no lock, and
    /// a topic branch that writes `topic`, or removes the lock.
    #[track_caller]
    fn branch(base: Option<&str>, topic: Option<&str>) -> Repo {
        let repo = Repo::init();
        let mut files = vec![("README.md", "base\n")];
        if let Some(text) = base {
            files.push((LOCK, text));
        }
        repo.commit(&files, "base");
        repo.git(&["checkout", "-q", "-b", "topic"]);
        if let Some(text) = topic {
            repo.commit(&[(LOCK, text)], "change");
        } else {
            std::fs::remove_file(repo.path().join(LOCK)).unwrap();
            repo.commit(&[], "remove");
        }
        repo
    }

    /// What the check refuses on that branch.
    #[track_caller]
    fn refusals(base: Option<&str>, topic: Option<&str>) -> Vec<VersionsLock> {
        run(branch(base, topic).path(), "master").unwrap()
    }

    #[test]
    fn waits_a_new_line_passes() {
        let added = format!("{BASE}1.1 fnv1a64:0000000000000002\n");
        assert_eq!(refusals(Some(BASE), Some(&added)), []);
        // The first lock adds every line.
        assert_eq!(refusals(None, Some(BASE)), []);
    }

    #[test]
    fn waits_a_changed_or_removed_line_is_refused() {
        let changed = refusals(Some(BASE), Some("1.0 fnv1a64:0000000000000009\n"));
        assert_eq!(
            changed,
            [VersionsLock::Changed {
                line: "1.0 fnv1a64:0000000000000001".to_owned()
            }]
        );
        assert_eq!(
            Refusal::from(changed.into_iter().next().unwrap()),
            Refusal::new(
                Place::File("protocol/versions.lock".into()),
                "the line `1.0 fnv1a64:0000000000000001` changed or went.",
                "Put it back as it was: a line is never edited or removed. A schema that changed takes a new version, which `just gen` adds."
            )
        );
        assert_len!(
            "the refusals of a lock that keeps only its comment",
            1,
            &refusals(Some(BASE), Some("# A comment.\n"))
        );
        assert_len!(
            "the refusals of a branch that removes the lock",
            1,
            &refusals(Some(BASE), None)
        );
        // Positive control: a comment that changes leaves every line.
        assert_eq!(
            refusals(
                Some(BASE),
                Some("# Another.\n1.0 fnv1a64:0000000000000001\n")
            ),
            []
        );
    }

    #[test]
    fn waits_an_unknown_base_or_an_unreadable_lock_is_an_error() {
        let repo = branch(Some(BASE), Some(BASE));
        assert_matches!(
            "the run against a base that is not there",
            run(repo.path(), "no-such-branch"),
            Err(VersionsLockError::Git { .. })
        );
        let broken = branch(Some(BASE), Some("1.0\n"));
        assert_matches!(
            "the run on a lock whose first line has no hash",
            run(broken.path(), "master"),
            Err(VersionsLockError::Lock(LockError::Malformed {
                line: 1,
                ..
            }))
        );
    }
}
