//! Reading the files a check looks at.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

/// `git ls-files` could not run or failed.
#[derive(Debug, Error)]
#[error("could not list the files git knows about: {0}")]
pub(crate) struct ListError(String);

/// A file or folder could not be read, or a file is not UTF-8 text.
#[derive(Debug, Error)]
#[error("could not read {path}: {source}")]
pub(crate) struct ReadError {
    /// The file or folder.
    pub(crate) path: PathBuf,
    /// What failed.
    pub(crate) source: io::Error,
}

/// The files git tracks or would track under `dir` that match `pathspec`,
/// as paths from `dir`. Git finds the repository from `dir` alone: a git
/// hook's `GIT_DIR` and its kin are not passed on.
///
/// # Errors
///
/// Fails when git cannot run or refuses.
pub(crate) fn git_files(dir: &Path, pathspecs: &[&str]) -> Result<Vec<PathBuf>, ListError> {
    let mut git = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    let out = git
        .current_dir(dir)
        .args(["ls-files", "-z", "-co", "--exclude-standard", "--"])
        .args(pathspecs)
        .output()
        .map_err(|e| ListError(e.to_string()))?;
    if !out.status.success() {
        return Err(ListError(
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
pub(crate) fn read(path: &Path) -> Result<String, ReadError> {
    fs::read_to_string(path).map_err(|source| ReadError {
        path: path.to_path_buf(),
        source,
    })
}

/// The lines of `text` as a Python text-mode file reads them: split at
/// `\n`, `\r\n` and a lone `\r`.
pub(crate) fn universal_lines(text: &str) -> Vec<&str> {
    split_lines(text, &['\n', '\r'])
}

/// The lines of `text` as Python's `str.splitlines` finds them. It also
/// ends a line at form feeds, vertical tabs, the file, group and record
/// separators, NEL and the Unicode line and paragraph separators.
pub(crate) fn splitlines(text: &str) -> Vec<&str> {
    split_lines(
        text,
        &[
            '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
        ],
    )
}

/// Split `text` at each of `breaks`, with `\r\n` one break. A break at
/// the very end starts no empty line.
fn split_lines<'a>(text: &'a str, breaks: &[char]) -> Vec<&'a str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if breaks.contains(&c) {
            lines.push(text.get(start..at).unwrap_or_default());
            start = at + c.len_utf8();
            if c == '\r' && chars.next_if(|&(_, next)| next == '\n').is_some() {
                start += 1;
            }
        }
    }
    if start < text.len() {
        lines.push(text.get(start..).unwrap_or_default());
    }
    lines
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
    fn universal_lines_split_like_python_text_mode() {
        let lines = universal_lines("a\rb\r\nc\nd\x0ce");
        assert_eq!(lines, ["a", "b", "c", "d\x0ce"]);
        assert_eq!(universal_lines(""), Vec::<&str>::new());
        assert_eq!(universal_lines("a\n"), ["a"]);
        assert_eq!(universal_lines("a\r"), ["a"]);
        assert_eq!(universal_lines("\n\n"), ["", ""]);
    }

    #[test]
    fn splitlines_keeps_each_line_s_text() {
        // Python 3: "a\r\r\nb\x0cc\u2028".splitlines() == ["a", "", "b", "c"].
        assert_eq!(splitlines("a\r\r\nb\x0cc\u{2028}"), ["a", "", "b", "c"]);
        assert_eq!(splitlines("x\r\ny"), ["x", "y"]);
    }

    #[test]
    fn splitlines_matches_python() {
        // Counts from Python 3: len(text.splitlines()).
        let cases = [
            ("", 0),
            ("a", 1),
            ("a\n", 1),
            ("a\nb", 2),
            ("a\r\nb\r\n", 2),
            ("a\rb", 2),
            ("a\x0cb\x0b", 2),
            ("\x1c\x1d\x1e", 3),
            ("a\u{85}b\u{2028}c\u{2029}", 3),
            ("\n\n", 2),
        ];
        for (text, count) in cases {
            assert_eq!(splitlines(text).len(), count, "{text:?}");
        }
    }

    #[test]
    fn git_files_lists_tracked_and_untracked_but_not_ignored() {
        let dir = repo();
        let mut found = git_files(dir.path(), &["*.md"]).unwrap();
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
        assert!(git_files(repo().path(), &["*.md"]).is_ok_and(|f| !f.is_empty()));
        assert!(matches!(
            git_files(dir.path(), &["*.md"]),
            Err(ListError(_))
        ));
    }
}
