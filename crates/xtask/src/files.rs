//! Reading the files a check looks at.

use std::borrow::Cow;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

use crate::command;

/// `git ls-files` could not run or failed.
#[derive(Debug, Error)]
#[error("could not list the files git knows about: {0}")]
pub(crate) struct ListError(String);

/// Git could not list what changed since a base.
#[derive(Debug, Error)]
#[error("could not list the changes since {base}: {reason}")]
pub(crate) struct ChangedError {
    /// The base, such as `origin/master`.
    base: String,
    /// What git said, or why it could not run.
    reason: String,
}

/// A file or folder could not be read, or a file is not UTF-8 text.
#[derive(Debug, Error)]
#[error("could not read {path}: {source}")]
pub(crate) struct ReadError {
    /// The file or folder.
    pub(crate) path: PathBuf,
    /// What failed.
    pub(crate) source: io::Error,
}

/// Git, run in `dir`, finding the repository from `dir` alone: a git
/// hook's `GIT_DIR` and its kin are not passed on.
pub(crate) fn git(dir: &Path) -> Command {
    let mut git = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    git.current_dir(dir);
    git
}

/// The files git tracks or would track under `dir` that match `pathspec`,
/// as paths from `dir`. Git finds the repository from `dir` alone: a git
/// hook's `GIT_DIR` and its kin are not passed on.
///
/// # Errors
///
/// Fails when git cannot run or refuses.
pub(crate) fn git_files(dir: &Path, pathspecs: &[&str]) -> Result<Vec<PathBuf>, ListError> {
    let listed = command::stdout(
        git(dir)
            .args(["ls-files", "-z", "-co", "--exclude-standard", "--"])
            .args(pathspecs),
    )
    .map_err(|e| ListError(e.to_string()))?;
    Ok(listed
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(PathBuf::from)
        .collect())
}

/// The files that differ in `dir` from where its branch left `base`:
/// committed, staged, unstaged and untracked, as paths from the repository
/// root. A moved file counts at both its paths.
///
/// # Errors
///
/// Fails when git cannot find where the branch left `base` or list the
/// changes.
pub(crate) fn changed_since(dir: &Path, base: &str) -> Result<Vec<String>, ChangedError> {
    let run = |args: &[&str]| {
        command::stdout(git(dir).args(args)).map_err(|e| ChangedError {
            base: base.to_owned(),
            reason: e.to_string(),
        })
    };
    let left = run(&["merge-base", base, "HEAD"])?;
    let mut changed = run(&["diff", "--name-only", "-z", "--no-renames", left.trim()])?;
    changed.push_str(&run(&[
        "ls-files",
        "-z",
        "--others",
        "--exclude-standard",
        "--full-name",
        "--",
        ":/",
    ])?);
    Ok(changed
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect())
}

/// `paths` as given, or, when there are none, every file under `dir` that
/// git knows about and `pathspecs` match. A check run by a hook gets the
/// staged files; run alone, it checks them all.
///
/// # Errors
///
/// Fails when `paths` is empty and git cannot list the files.
pub(crate) fn given_or_listed<'a>(
    dir: &Path,
    paths: &'a [PathBuf],
    pathspecs: &[&str],
) -> Result<Cow<'a, [PathBuf]>, ListError> {
    if paths.is_empty() {
        Ok(Cow::Owned(git_files(dir, pathspecs)?))
    } else {
        Ok(Cow::Borrowed(paths))
    }
}

/// Why a check could not get its files: git could not list them, or one
/// could not be read.
#[derive(Debug, Error)]
pub(crate) enum FilesError {
    /// The files could not be listed.
    #[error(transparent)]
    List(#[from] ListError),
    /// A file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
}

/// What `check` refuses in each file, from its path and its text. The
/// files are `paths` as given, or, when there are none, every file git
/// knows about that `pathspecs` match. Only a file that `checked` accepts
/// is read.
///
/// # Errors
///
/// Fails when the files cannot be listed, or one cannot be read.
pub(crate) fn in_each<R>(
    paths: &[PathBuf],
    pathspecs: &[&str],
    checked: impl Fn(&Path) -> bool,
    mut check: impl FnMut(&Path, &str) -> Vec<R>,
) -> Result<Vec<R>, FilesError> {
    let paths = given_or_listed(Path::new("."), paths, pathspecs)?;
    let mut refusals = Vec::new();
    for path in paths.iter().filter(|path| checked(path)) {
        refusals.extend(check(path, &read(path)?));
    }
    Ok(refusals)
}

/// A TOML file that could not be read or parsed.
#[derive(Debug, Error)]
pub(crate) enum TomlError {
    /// The file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// The file is not TOML.
    #[error("{path} is not TOML: {source}")]
    Parse {
        /// The file.
        path: PathBuf,
        /// What failed.
        source: toml::de::Error,
    },
}

/// A TOML file's table.
///
/// # Errors
///
/// Fails when the file cannot be read or is not TOML.
pub(crate) fn read_toml(path: &Path) -> Result<toml::Table, TomlError> {
    read(path)?.parse().map_err(|source| TomlError::Parse {
        path: path.to_path_buf(),
        source,
    })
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

/// Every file with `extension` under `dir` (given from `root`), at any
/// depth, as paths from `root`, sorted. Symbolic links to folders are not
/// followed. A missing folder has none.
///
/// # Errors
///
/// Fails when a folder cannot be read.
pub(crate) fn under(root: &Path, dir: &Path, extension: &str) -> Result<Vec<PathBuf>, ReadError> {
    let mut found = Vec::new();
    walk(root, dir, extension, &mut found)?;
    found.sort();
    Ok(found)
}

/// The entries of the folder `dir`, in no order.
///
/// # Errors
///
/// Fails when the folder is missing or cannot be read.
pub(crate) fn entries(dir: &Path) -> Result<Vec<fs::DirEntry>, ReadError> {
    let error = |source: io::Error| ReadError {
        path: dir.to_path_buf(),
        source,
    };
    fs::read_dir(dir)
        .map_err(error)?
        .collect::<Result<_, _>>()
        .map_err(error)
}

/// The names of the workspace's crates: the folders under `root/crates`
/// that hold a `Cargo.toml`, sorted.
///
/// # Errors
///
/// Fails when `root/crates` is missing or cannot be read.
pub(crate) fn crate_names(root: &Path) -> Result<Vec<String>, ReadError> {
    let mut names: Vec<String> = entries(&root.join("crates"))?
        .into_iter()
        .filter(|entry| entry.path().join("Cargo.toml").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(names)
}

/// As [`entries`], but a missing folder has none.
///
/// # Errors
///
/// Fails when the folder exists but cannot be read.
pub(crate) fn entries_if_any(dir: &Path) -> Result<Vec<fs::DirEntry>, ReadError> {
    match entries(dir) {
        Err(err) if err.source.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        found => found,
    }
}

fn walk(
    root: &Path,
    dir: &Path,
    extension: &str,
    found: &mut Vec<PathBuf>,
) -> Result<(), ReadError> {
    for entry in entries_if_any(&root.join(dir))? {
        let path = dir.join(entry.file_name());
        let kind = entry.file_type().map_err(|source| ReadError {
            path: root.join(&path),
            source,
        })?;
        if kind.is_dir() {
            walk(root, &path, extension, found)?;
        } else if path.extension().is_some_and(|e| e == extension) {
            found.push(path);
        }
    }
    Ok(())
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
    use test_assert::{
        assert_err, assert_len, assert_matches, assert_same_elements, assert_that, hint,
    };

    use super::*;
    use crate::support::{Repo, write_file};

    #[test]
    fn in_each_reads_only_the_files_its_filter_accepts() {
        let dir = crate::support::tree(&[("a.md", "one\n"), ("b.md", "two\n")]);
        // A file that is not there: reading it would fail the run.
        let given = [
            dir.path().join("a.md"),
            dir.path().join("gone.txt"),
            dir.path().join("b.md"),
        ];
        let markdown = |path: &Path| path.extension().is_some_and(|ext| ext == "md");
        let texts = in_each(&given, &[], markdown, |path, text| {
            vec![(path.to_path_buf(), text.to_owned())]
        });
        assert_eq!(
            texts.ok(),
            Some(vec![
                (dir.path().join("a.md"), "one\n".to_owned()),
                (dir.path().join("b.md"), "two\n".to_owned()),
            ])
        );
    }

    #[test]
    fn in_each_fails_on_an_accepted_file_it_cannot_read() {
        let dir = crate::support::tree(&[("a.md", "one\n")]);
        let given = [dir.path().join("a.md"), dir.path().join("gone.md")];
        let found = in_each(&given, &[], |_| true, |_, _| vec![()]);
        assert_matches!(
            "the run over a file that is gone",
            found,
            Err(FilesError::Read(ReadError { path, .. })) if path == dir.path().join("gone.md")
        );
    }

    /// A git repository with a tracked, an untracked and an ignored
    /// Markdown file, and a tracked text file.
    #[track_caller]
    fn repo() -> Repo {
        let repo = Repo::init();
        for (name, text) in [
            ("tracked.md", "t\n"),
            ("notes.txt", "n\n"),
            ("new.md", "n\n"),
            ("ignored.md", "i\n"),
            (".gitignore", "ignored.md\n"),
        ] {
            write_file(&repo.path().join(name), text);
        }
        repo.git(&["add", "tracked.md", "notes.txt", ".gitignore"]);
        repo
    }

    #[test]
    fn under_finds_files_at_any_depth_by_extension() {
        let dir = crate::support::tree(&[
            ("a/b/c.hs", ""),
            ("a/d.hs", ""),
            ("a/e.rs", ""),
            ("f.hs", ""),
        ]);
        let found = under(dir.path(), Path::new("a"), "hs").unwrap();
        assert_eq!(found, [PathBuf::from("a/b/c.hs"), PathBuf::from("a/d.hs")]);
        assert_eq!(
            under(dir.path(), Path::new("missing"), "hs").unwrap(),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn under_a_file_is_an_error() {
        let dir = crate::support::tree(&[("plain", "")]);
        let err = assert_err!(
            "the files found under a plain file",
            under(dir.path(), Path::new("plain"), "hs")
        );
        assert_that!(
            "the path the error names",
            "a path that ends with plain",
            &err.path,
            |path| path.ends_with("plain")
        );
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
            assert_len(
                &hint!("the lines split from").with(format!("{text:?}")),
                count,
                &splitlines(text),
            );
        }
    }

    #[test]
    fn git_files_lists_tracked_and_untracked_but_not_ignored() {
        let dir = repo();
        let found = git_files(dir.path(), &["*.md"]).unwrap();
        assert_same_elements!(
            "the Markdown files git lists",
            &[PathBuf::from("new.md"), PathBuf::from("tracked.md")],
            &found
        );
    }

    #[test]
    fn a_missing_folder_is_an_error_or_empty() {
        let dir = crate::support::tree(&[("here/a.md", "")]);
        assert_len!(
            "the entries of a folder of one file",
            1,
            &entries(&dir.path().join("here")).unwrap()
        );
        assert_len!(
            "the entries, if any, of a folder of one file",
            1,
            &entries_if_any(&dir.path().join("here")).unwrap()
        );
        assert_err!(
            "the entries of a folder that is not there",
            entries(&dir.path().join("gone"))
        );
        assert_len!(
            "the entries, if any, of a folder that is not there",
            0,
            &entries_if_any(&dir.path().join("gone")).unwrap()
        );
        // A file in place of a folder is still an error.
        assert_err!(
            "the entries, if any, of a file",
            entries_if_any(&dir.path().join("here/a.md"))
        );
    }

    #[test]
    fn crate_names_are_the_folders_with_a_manifest_sorted() {
        // Made in neither sorted nor reverse-sorted order, so a folder
        // listing in either order still needs the sort.
        let dir = crate::support::tree(&[
            ("crates/b/Cargo.toml", ""),
            ("crates/c/Cargo.toml", ""),
            ("crates/a/Cargo.toml", ""),
            ("crates/notes/README.md", ""),
            ("crates/d/Cargo.toml/inner", ""),
        ]);
        assert_eq!(crate_names(dir.path()).unwrap(), ["a", "b", "c"]);
        assert_err!(
            "the crate names of a root without a crates folder",
            crate_names(&dir.path().join("crates/a"))
        );
    }

    #[test]
    fn given_paths_are_checked_as_given() {
        let given = [PathBuf::from("a.md"), PathBuf::from("missing.md")];
        let paths = given_or_listed(repo().path(), &given, &["*.md"]).unwrap();
        assert_eq!(paths.as_ref(), given);
    }

    #[test]
    fn no_paths_lists_what_git_knows() {
        let dir = repo();
        let paths = given_or_listed(dir.path(), &[], &["*.md"]).unwrap();
        assert_same_elements!(
            "the paths listed when none is given",
            &[PathBuf::from("new.md"), PathBuf::from("tracked.md")],
            &paths
        );
    }

    #[test]
    fn git_files_outside_a_repository_is_an_error() {
        let dir = crate::support::tree(&[]);
        // Positive control: the same call works in a repository.
        assert_matches!(
            "the files git lists in a repository",
            git_files(repo().path(), &["*.md"]),
            Ok(files) if !files.is_empty()
        );
        assert_matches!(
            "the files git lists outside a repository",
            git_files(dir.path(), &["*.md"]),
            Err(ListError(_))
        );
    }
}
