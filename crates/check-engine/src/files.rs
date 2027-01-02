//! Listing the files of a root and reading them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use thiserror::Error;

/// Git could not list the files.
#[derive(Debug, Clone, Error)]
#[error("could not list the files git knows about: {0}")]
pub struct ListError(String);

/// Git could not start, or exited with a failure.
#[derive(Debug, Clone, Error)]
#[error("git {args} failed: {reason}")]
pub struct GitError {
    /// The git arguments, joined by spaces.
    pub args: String,
    /// What git printed on stderr, trimmed, or why it could not start.
    pub reason: String,
}

/// A file could not be read, or is not UTF-8 text.
#[derive(Debug, Error)]
#[error("could not read {path}: {source}", path = .path.display())]
pub struct ReadError {
    /// The file, as a path from the root.
    pub path: PathBuf,
    /// What failed.
    pub source: io::Error,
}

/// `command` with every inherited `GIT_*` variable removed, such as a git
/// hook's `GIT_DIR`, so that git finds the repository from its folder
/// alone.
pub fn without_git_env(command: &mut Command) -> &mut Command {
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
}

/// Git, run in `dir`, with no inherited `GIT_*` variable.
#[must_use]
pub fn git(dir: &Path) -> Command {
    let mut git = Command::new("git");
    without_git_env(&mut git).current_dir(dir);
    git
}

/// Git, run in `dir` with `args` as [`git`] runs it: what it printed on
/// stdout, with any bytes that are not UTF-8 replaced.
///
/// # Errors
///
/// Fails when git cannot start or exits with a failure.
pub fn git_stdout(dir: &Path, args: &[&str]) -> Result<String, GitError> {
    Ok(String::from_utf8_lossy(&git_output(dir, args)?.stdout).into_owned())
}

/// Git, run in `dir` with `args` as [`git`] runs it: what it printed on
/// stdout, as bytes, so a path that is not UTF-8 keeps its bytes.
///
/// # Errors
///
/// Fails when git cannot start or exits with a failure.
pub fn git_stdout_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>, GitError> {
    Ok(git_output(dir, args)?.stdout)
}

/// Git, run in `dir` with `args` as [`git`] runs it: its output.
///
/// # Errors
///
/// Fails when git cannot start, or exits with a failure, with its
/// stderr, trimmed, as the reason.
fn git_output(dir: &Path, args: &[&str]) -> Result<Output, GitError> {
    let failed = |reason: String| GitError {
        args: args.join(" "),
        reason,
    };
    let out = git(dir)
        .args(args)
        .output()
        .map_err(|err| failed(err.to_string()))?;
    if out.status.success() {
        Ok(out)
    } else {
        Err(failed(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ))
    }
}

/// The files that git tracks under `root`, or would track, as paths from
/// `root`: `git ls-files -co --exclude-standard`.
///
/// # Errors
///
/// Fails when git cannot start or refuses.
pub fn list(root: &Path) -> Result<Vec<PathBuf>, ListError> {
    let listed = git_stdout(root, &["ls-files", "-z", "-co", "--exclude-standard"])
        .map_err(|err| ListError(err.reason))?;
    Ok(listed
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(PathBuf::from)
        .collect())
}

/// The text of the file at `path` from `root`.
///
/// # Errors
///
/// Fails when the file cannot be read as UTF-8.
pub fn read(root: &Path, path: &Path) -> Result<String, ReadError> {
    fs::read_to_string(root.join(path)).map_err(|source| ReadError {
        path: path.to_path_buf(),
        source,
    })
}

/// What `check` finds in each of `paths`, from its path and its text, in
/// order. The paths are from `root`.
///
/// # Errors
///
/// Fails when a file cannot be read.
pub fn each<R>(
    root: &Path,
    paths: &[PathBuf],
    mut check: impl FnMut(&Path, &str) -> Vec<R>,
) -> Result<Vec<R>, ReadError> {
    let mut found = Vec::new();
    for path in paths {
        found.extend(check(path, &read(root, path)?));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_err, assert_ok, assert_same_elements};

    use super::*;
    use crate::testing::{run_git, tree};

    #[test]
    fn list_gives_tracked_and_untracked_files_but_not_ignored_ones() {
        let dir = tree(&[
            ("tracked.md", ""),
            ("sub/new.rs", ""),
            ("ignored.md", ""),
            (".gitignore", "ignored.md\n"),
        ]);
        run_git(dir.path(), &["init", "-q"]);
        run_git(dir.path(), &["add", "tracked.md", ".gitignore"]);
        let found = assert_ok!("the files git lists", list(dir.path()));
        assert_same_elements!(
            "the files git lists",
            &[
                PathBuf::from(".gitignore"),
                PathBuf::from("sub/new.rs"),
                PathBuf::from("tracked.md"),
            ],
            &found
        );
    }

    #[test]
    fn list_outside_a_repository_says_what_git_said() {
        let dir = tree(&[("a.md", "")]);
        let err = assert_err!("the files listed outside a repository", list(dir.path()));
        assert_contains!(
            "the reason the listing failed",
            "not a git repository",
            &err.to_string()
        );
    }

    #[test]
    fn git_stdout_gives_what_git_printed_on_stdout() {
        let dir = tree(&[("a.md", "")]);
        run_git(dir.path(), &["init", "-q"]);
        assert_eq!(
            assert_ok!(
                "the output of a git run",
                git_stdout(dir.path(), &["rev-parse", "--is-inside-work-tree"])
            ),
            "true\n"
        );
    }

    #[test]
    fn waits_git_stdout_bytes_returns_git_stdout_unchanged_including_non_utf8_bytes() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = tree(&[]);
        run_git(dir.path(), &["init", "-q"]);
        // A file named with a byte that is not UTF-8: `git ls-tree -z`
        // prints the name's bytes as they are, ended by a NUL.
        let path = PathBuf::from(OsStr::from_bytes(b"a\xff.md"));
        fs::write(dir.path().join(&path), "x\n").unwrap();
        run_git(dir.path(), &["add", "-A"]);
        run_git(
            dir.path(),
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "base",
            ],
        );
        assert_eq!(
            assert_ok!(
                "the bytes git printed on stdout",
                git_stdout_bytes(dir.path(), &["ls-tree", "-z", "--name-only", "HEAD"])
            ),
            [b'a', 0xff, b'.', b'm', b'd', 0]
        );
        // Plain text keeps its bytes and its final newline.
        assert_eq!(
            assert_ok!(
                "the bytes of a plain git run",
                git_stdout_bytes(dir.path(), &["rev-parse", "--is-inside-work-tree"])
            ),
            b"true\n".to_vec()
        );
    }

    #[test]
    fn git_stdout_leaves_out_what_git_printed_on_stderr() {
        let dir = tree(&[("a.md", "")]);
        run_git(dir.path(), &["init", "-q"]);
        // git says "Switched to a new branch" on stderr, and nothing on
        // stdout.
        assert_eq!(
            assert_ok!(
                "the output of a git run that writes stderr",
                git_stdout(dir.path(), &["checkout", "-b", "topic"])
            ),
            ""
        );
    }

    #[test]
    fn git_stdout_gives_the_arguments_and_the_trimmed_stderr_of_a_refusal() {
        let dir = tree(&[("a.md", "")]);
        let err = assert_err!(
            "the output of git outside a repository",
            git_stdout(dir.path(), &["rev-parse", "HEAD"])
        );
        assert_eq!(err.args, "rev-parse HEAD");
        assert_contains!("the reason", "not a git repository", &err.reason);
        assert_eq!(err.reason, err.reason.trim());
        assert_eq!(
            err.to_string(),
            format!("git rev-parse HEAD failed: {}", err.reason)
        );
    }

    #[test]
    fn git_stdout_in_a_folder_that_is_not_there_could_not_start() {
        let dir = tree(&[]);
        let err = assert_err!(
            "the output of git in a missing folder",
            git_stdout(&dir.path().join("missing"), &["status"])
        );
        assert_contains!("the reason", "No such file or directory", &err.reason);
    }

    #[test]
    fn each_reads_the_files_from_the_root_in_order() {
        let dir = tree(&[("a.md", "one\n"), ("b/c.md", "two\n")]);
        let paths = [PathBuf::from("b/c.md"), PathBuf::from("a.md")];
        let found = each(dir.path(), &paths, |path, text| {
            vec![(path.to_path_buf(), text.to_owned())]
        });
        assert_eq!(
            assert_ok!("the texts read", found),
            [
                (PathBuf::from("b/c.md"), "two\n".to_owned()),
                (PathBuf::from("a.md"), "one\n".to_owned()),
            ]
        );
    }

    #[test]
    fn each_fails_on_a_file_it_cannot_read_and_names_it_from_the_root() {
        let dir = tree(&[("a.md", "one\n")]);
        let paths = [PathBuf::from("a.md"), PathBuf::from("gone.md")];
        let err = assert_err!(
            "the run over a file that is gone",
            each(dir.path(), &paths, |_, _| vec![()])
        );
        assert_eq!(err.path, PathBuf::from("gone.md"));
        assert_eq!(err.source.kind(), io::ErrorKind::NotFound);
    }
}
