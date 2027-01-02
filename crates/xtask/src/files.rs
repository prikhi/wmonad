//! Reading the files a check looks at.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicUsize, Ordering};

use check_engine::{Input, Program};
use thiserror::Error;

/// Git could not list what changed since a base.
#[derive(Debug, Error)]
#[error("could not list the changes since {base}: {reason}")]
pub(crate) struct ChangedError {
    /// The base, such as `origin/master`.
    base: String,
    /// What git said, or why it could not run.
    reason: String,
}

pub(crate) use check_engine::files::ReadError;

pub(crate) use check_engine::files::{GitError, git, git_stdout, git_stdout_bytes};

/// The commit where `base` and `HEAD` in `dir` last shared history, as a
/// hash.
///
/// # Errors
///
/// Fails when git cannot find the merge base.
pub(crate) fn merge_base(dir: &Path, base: &str) -> Result<String, GitError> {
    Ok(git_stdout(dir, &["merge-base", base, "HEAD"])?
        .trim()
        .to_owned())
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
        git_stdout(dir, args).map_err(|e| ChangedError {
            base: base.to_owned(),
            reason: e.reason,
        })
    };
    let left = merge_base(dir, base).map_err(|e| ChangedError {
        base: base.to_owned(),
        reason: e.reason,
    })?;
    let mut changed: Vec<String> = run(&["diff", "--name-only", "-z", "--no-renames", &left])?
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect();
    changed.extend(untracked(dir).map_err(|e| ChangedError {
        base: base.to_owned(),
        reason: e.reason,
    })?);
    Ok(changed)
}

/// The files git does not know in `dir`, as paths from the repository
/// root. The `-- :/` pathspec lists from the root, so the caller may
/// run in any folder of the checkout.
///
/// # Errors
///
/// Fails when git cannot list the untracked files.
pub(crate) fn untracked(dir: &Path) -> Result<Vec<String>, GitError> {
    let listed = git_stdout(
        dir,
        &[
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
            "--full-name",
            "--",
            ":/",
        ],
    )?;
    Ok(listed
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect())
}

/// Whether `base` is an ancestor of `HEAD` in `dir`. Git's
/// `merge-base --is-ancestor` exits 0 when it is and 1 when it
/// is not. Any other exit is a failure.
///
/// # Errors
///
/// Fails when git cannot start. It also fails on an exit other
/// than 0 or 1.
pub(crate) fn is_ancestor(dir: &Path, base: &str) -> Result<bool, GitError> {
    let args = ["merge-base", "--is-ancestor", base, "HEAD"];
    let out = git(dir).args(args).output().map_err(|err| GitError {
        args: args.join(" "),
        reason: err.to_string(),
    })?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => {
            let reason = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            Err(GitError {
                args: args.join(" "),
                reason: if reason.is_empty() {
                    out.status.to_string()
                } else {
                    reason
                },
            })
        }
    }
}

/// Run `program` through the runner and give back its stdout when it
/// exits 0. A start failure gives the error's text, and a non-zero
/// exit gives its stderr, trimmed; both as a plain string, so the
/// caller's error type names the failure.
///
/// # Errors
///
/// Fails with the start error's text, or the program's stderr.
pub(crate) fn run_checked(input: &Input<'_>, program: &Program) -> Result<String, String> {
    let ran = input.runner.run(program).map_err(|e| e.to_string())?;
    if ran.code == Some(0) {
        Ok(ran.stdout)
    } else {
        Err(ran.stderr.trim().to_owned())
    }
}

/// A TOML file that could not be read or parsed.
#[derive(Debug, Error)]
pub(crate) enum TomlError {
    /// The file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// The file is not TOML, or not in the shape its reader wants.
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
    parse_toml(path, &read(path)?)
}

/// The TOML text of the file at `path`, read into the shape `T`.
///
/// # Errors
///
/// Fails when the text is not TOML or does not have that shape.
pub(crate) fn parse_toml<T: serde::de::DeserializeOwned>(
    path: &Path,
    text: &str,
) -> Result<T, TomlError> {
    toml::from_str(text).map_err(|source| TomlError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// Whether `path` ends in the extension `extension`, as git spells it.
pub(crate) fn has_extension(path: &str, extension: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|found| found == extension)
}

/// A file's text.
///
/// # Errors
///
/// Fails when the file cannot be read as UTF-8.
pub(crate) fn read(path: &Path) -> Result<String, ReadError> {
    check_engine::files::read(Path::new(""), path)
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

/// Workspace crates that never ship: the repository's tool and its check
/// engine, and the test support and the assertions that only tests depend
/// on.
const TOOLS: [&str; 5] = [
    "xtask",
    "check-engine",
    "check-engine-test-support",
    "wmonad-test-support",
    "test-assert",
];

/// The workspace crates under `root/crates` that ship: every folder with
/// a `Cargo.toml`, minus the tools.
///
/// # Errors
///
/// Fails when `root/crates` is missing or cannot be read.
pub(crate) fn shipped_crates(root: &Path) -> Result<Vec<String>, ReadError> {
    let mut crates = crate_names(root)?;
    crates.retain(|name| !TOOLS.contains(&name.as_str()));
    Ok(crates)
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

/// A file's text, or none when the file is not there.
///
/// # Errors
///
/// Fails when the file is there but cannot be read.
pub(crate) fn read_if_any(path: &Path) -> Result<Option<String>, ReadError> {
    match read(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.source.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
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

/// A new, empty scratch folder in the system's temp folder for `task`,
/// named after the task, the process and a counter. A folder already there
/// is never reused. The caller removes it.
///
/// # Errors
///
/// Fails when no folder can be made.
pub(crate) fn scratch_dir(task: &str) -> io::Result<PathBuf> {
    scratch_in(&std::env::temp_dir(), task)
}

/// How many taken names `scratch_in` skips before it gives up.
const SCRATCH_TRIES: usize = 1000;

/// A new, empty folder in `base`, as `scratch_dir` makes them.
fn scratch_in(base: &Path, task: &str) -> io::Result<PathBuf> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..SCRATCH_TRIES {
        let dir = base.join(format!(
            "xtask-{task}-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match make_new_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::other(
        "every scratch folder name tried was taken",
    ))
}

/// Make a folder that must not exist yet.
#[expect(
    clippy::create_dir,
    reason = "create_dir fails on a folder that exists, which is the point: none is reused"
)]
fn make_new_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir(dir)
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
    use test_assert::{assert_err, assert_len, assert_ok, assert_that, hint};

    use super::*;

    #[test]
    fn read_if_any_gives_a_file_or_none_when_it_is_not_there() {
        let dir = crate::support::tree(&[("here/a.md", "text\n")]);
        assert_eq!(
            assert_ok!(
                "the text of a file that is there",
                read_if_any(&dir.path().join("here/a.md"))
            ),
            Some("text\n".to_owned())
        );
        assert_eq!(
            assert_ok!(
                "the text of a file that is not there",
                read_if_any(&dir.path().join("gone.md"))
            ),
            None
        );
        assert_err!(
            "the text of a folder in the file's place",
            read_if_any(&dir.path().join("here"))
        );
    }

    #[test]
    fn has_extension_matches_the_extension_git_spells() {
        assert!(has_extension("crates/x.rs", "rs"));
        assert!(!has_extension("crates/x.rs", "hs"));
        assert!(!has_extension("crates/x", "rs"));
        assert!(!has_extension("crates/.rs", "rs"));
    }

    #[test]
    fn waits_untracked_lists_from_the_repository_root() {
        let repo = crate::support::Repo::init();
        repo.commit(&[("tracked.txt", "")], "base");
        crate::support::write_file(&repo.path().join("sub/b.rs"), "");
        crate::support::write_file(&repo.path().join("sub/c.txt"), "");
        assert_eq!(
            assert_ok!(
                "the untracked files from a subfolder",
                untracked(&repo.path().join("sub"))
            ),
            ["sub/b.rs", "sub/c.txt"]
        );
    }

    #[test]
    fn waits_is_ancestor_distinguishes_a_moved_base_from_the_branch_point() {
        let repo = crate::support::Repo::init();
        repo.commit(&[("x.txt", "one\n")], "branch point");
        let branch_point = repo.head();
        repo.git(&["checkout", "-q", "-b", "topic"]);
        repo.commit(&[("x.txt", "two\n")], "change");
        repo.git(&["checkout", "-q", "master"]);
        repo.commit(&[("x.txt", "three\n")], "moved");
        repo.git(&["checkout", "-q", "topic"]);
        assert!(!assert_ok!(
            "whether master is an ancestor",
            is_ancestor(repo.path(), "master")
        ));
        assert!(assert_ok!(
            "whether the branch point is an ancestor",
            is_ancestor(repo.path(), &branch_point)
        ));
        assert_err!(
            "whether a base that is not there is an ancestor",
            is_ancestor(repo.path(), "nope")
        );
    }

    #[test]
    fn waits_merge_base_is_where_the_branch_left_master() {
        let repo = crate::support::Repo::init();
        repo.commit(&[("a", "1\n")], "base");
        repo.git(&["checkout", "-q", "-b", "topic"]);
        repo.commit(&[("a", "2\n")], "change");
        let rev = repo.git(&["rev-parse", "master"]);
        let master = String::from_utf8_lossy(&rev.stdout);
        assert_eq!(
            assert_ok!(
                "the merge base with master",
                merge_base(repo.path(), "master")
            ),
            master.trim()
        );
        assert_err!(
            "the merge base with a branch that is not there",
            merge_base(repo.path(), "no-such-branch")
        );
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
    fn a_scratch_folder_left_behind_is_skipped() {
        // nextest runs each test in its own process, so the counter is 0.
        let stale = std::env::temp_dir().join(format!("xtask-t-{}-0", process::id()));
        fs::create_dir_all(&stale).unwrap();
        let fresh = scratch_dir("t").unwrap();
        assert_eq!(
            fresh.file_name().unwrap().to_string_lossy(),
            format!("xtask-t-{}-1", process::id())
        );
        fs::remove_dir(stale).unwrap();
        fs::remove_dir(fresh).unwrap();
    }

    #[test]
    fn a_scratch_folder_that_cannot_be_made_is_an_error() {
        let parent = crate::support::tree(&[("plain", "")]);
        let file = parent.path().join("plain");
        let err = assert_err!(
            "the scratch folder made under a file",
            scratch_in(&file, "t")
        );
        assert_eq!(err.kind(), io::ErrorKind::NotADirectory, "{err}");
    }

    #[test]
    fn scratch_folders_are_new_each_time() {
        let (a, b) = (scratch_dir("t").unwrap(), scratch_dir("t").unwrap());
        assert_ne!(a, b);
        fs::remove_dir(a).unwrap();
        fs::remove_dir(b).unwrap();
    }
}
