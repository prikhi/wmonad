//! Reading the files a check looks at.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

/// Why the files to check could not be listed or read.
#[derive(Debug, Error)]
pub(crate) enum FilesError {
    /// `git ls-files` could not run or failed.
    #[error("could not list the files git knows about: {0}")]
    Git(String),
    /// A file could not be read as UTF-8 text.
    #[error("could not read {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// What failed.
        source: io::Error,
    },
}

/// The files git tracks or would track under `dir` that match `pathspec`,
/// as paths from `dir`. Git finds the repository from `dir` alone: a git
/// hook's `GIT_DIR` and its kin are not passed on.
///
/// # Errors
///
/// Fails when git cannot run or refuses.
pub(crate) fn git_files(dir: &Path, pathspec: &str) -> Result<Vec<PathBuf>, FilesError> {
    let mut git = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    let out = git
        .current_dir(dir)
        .args([
            "ls-files",
            "-z",
            "-co",
            "--exclude-standard",
            "--",
            pathspec,
        ])
        .output()
        .map_err(|e| FilesError::Git(e.to_string()))?;
    if !out.status.success() {
        return Err(FilesError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(PathBuf::from)
        .collect())
}

/// A file's text.
///
/// # Errors
///
/// Fails when the file cannot be read as UTF-8.
pub(crate) fn read(path: &Path) -> Result<String, FilesError> {
    fs::read_to_string(path).map_err(|source| FilesError::Read {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A git repository with a tracked, an untracked and an ignored
    /// Markdown file, and a tracked text file.
    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let mut command = Command::new("git");
            for (name, _) in std::env::vars_os() {
                if name.to_string_lossy().starts_with("GIT_") {
                    command.env_remove(name);
                }
            }
            let status = command.current_dir(dir.path()).args(args).status().unwrap();
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        for (name, text) in [
            ("tracked.md", "t\n"),
            ("notes.txt", "n\n"),
            ("new.md", "n\n"),
            ("ignored.md", "i\n"),
            (".gitignore", "ignored.md\n"),
        ] {
            fs::write(dir.path().join(name), text).unwrap();
        }
        git(&["add", "tracked.md", "notes.txt", ".gitignore"]);
        dir
    }

    #[test]
    fn git_files_lists_tracked_and_untracked_but_not_ignored() {
        let dir = repo();
        let mut found = git_files(dir.path(), "*.md").unwrap();
        found.sort();
        assert_eq!(
            found,
            [PathBuf::from("new.md"), PathBuf::from("tracked.md")]
        );
    }

    #[test]
    fn git_files_outside_a_repository_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // Positive control: the same call works in a repository.
        assert!(git_files(repo().path(), "*.md").is_ok_and(|f| !f.is_empty()));
        assert!(matches!(
            git_files(dir.path(), "*.md"),
            Err(FilesError::Git(_))
        ));
    }
}
