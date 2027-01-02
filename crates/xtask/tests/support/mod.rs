//! Test helpers shared by xtask's unit tests, which include this file
//! from `src/main.rs`, and by `tests/cli/main.rs`.
//!
//! Both test builds must use every public helper here, or the build fails
//! on dead code. A helper that only one side needs lives beside that side.
//! The helpers fail loudly with `expect`, which clippy allows in the unit
//! tests and `tests/cli/main.rs` allows for its whole crate.

use std::fmt::Write as _;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;
use test_assert::{assert_exit, hint};

pub(crate) use check_engine_test_support::{tree, write_file};

/// `text` with each `{key}` replaced by its word. A check's tests write
/// the words the check refuses this way, spelled with an escape such as
/// `"sle\u{65}p"`, so the test file itself never holds one.
pub(crate) fn hide(text: &str, words: &[(&str, &str)]) -> String {
    words.iter().fold(text.to_owned(), |text, (key, word)| {
        text.replace(&format!("{{{key}}}"), word)
    })
}

pub(crate) use check_engine::files::without_git_env;

/// A scratch git repository on branch `master`, which git reaches with no
/// inherited `GIT_*` variables and no global or system config, so a hook,
/// signing or identity setting cannot change a test.
pub(crate) struct Repo {
    dir: TempDir,
}

impl Repo {
    /// An empty repository.
    #[track_caller]
    pub(crate) fn init() -> Self {
        let repo = Self {
            dir: tempfile::tempdir().expect("make a scratch folder"),
        };
        repo.git(&["init", "-q", "-b", "master"]);
        repo
    }

    /// The repository's folder.
    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Run git here and return its output; fail the test when git fails.
    #[track_caller]
    pub(crate) fn git(&self, args: &[&str]) -> Output {
        let out = without_git_env(&mut Command::new("git"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(self.path())
            .args(args)
            .output()
            .expect("git runs");
        assert_exit(
            &hint!("the git run with").with(format!("{args:?}")),
            0,
            &out,
        );
        out
    }

    /// The hash of HEAD, as `rev-parse HEAD` prints it, trimmed.
    #[track_caller]
    pub(crate) fn head(&self) -> String {
        let out = self.git(&["rev-parse", "HEAD"]);
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// Write `files`, stage everything and commit it as `message`.
    #[track_caller]
    pub(crate) fn commit(&self, files: &[(&str, &str)], message: &str) {
        for (path, text) in files {
            write_file(&self.path().join(path), text);
        }
        self.git(&["add", "-A"]);
        self.git(&[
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
}

/// A repository whose master holds `base` on top of a `README.md`, and a
/// `topic` branch that commits `topic`. An empty `topic` still commits, so
/// the topic branch has a commit of its own.
#[track_caller]
pub(crate) fn branch(base: &[(&str, &str)], topic: &[(&str, &str)]) -> Repo {
    let repo = Repo::init();
    let mut files = vec![("README.md", "base\n")];
    files.extend_from_slice(base);
    repo.commit(&files, "base");
    repo.git(&["checkout", "-q", "-b", "topic"]);
    repo.commit(topic, "change");
    repo
}

/// One lcov record for `path` under `root`, with each line as a
/// `line,hits` pair.
pub(crate) fn lcov_record(root: &str, path: &str, lines: &[(usize, u64)]) -> String {
    let mut text = format!("SF:{root}/{path}\n");
    for (line, hits) in lines {
        writeln!(text, "DA:{line},{hits}").unwrap_or_default();
    }
    text.push_str("end_of_record\n");
    text
}

/// Write `coverage/<report>` in `dir`, one record per entry, with
/// `SF:` paths under `dir` itself. `report` names one language's
/// per-line report, such as `rust.lcov` or `haskell.lcov`.
#[track_caller]
pub(crate) fn write_lcov(dir: &Path, report: &str, records: &[(&str, &[(usize, u64)])]) {
    let mut text = String::new();
    for (path, lines) in records {
        text.push_str(&lcov_record(&dir.display().to_string(), path, lines));
    }
    write_file(&dir.join("coverage").join(report), &text);
}

/// A git checkout with one empty commit, for the base side of a run.
#[track_caller]
pub(crate) fn empty_base_dir() -> Repo {
    let base_dir = Repo::init();
    base_dir.commit(&[], "base");
    base_dir
}

/// A base checkout with one empty commit and an empty per-line
/// report named `report`, such as `rust.lcov` or `haskell.lcov`.
#[track_caller]
pub(crate) fn measured_base(report: &str) -> Repo {
    let base_dir = empty_base_dir();
    write_file(&base_dir.path().join("coverage").join(report), "");
    base_dir
}

/// Measure `repo` against a fresh base checkout: write
/// `base_records` as the base checkout's per-line report named
/// `report` and `branch_records` as `repo`'s, and return the base
/// checkout.
#[track_caller]
pub(crate) fn measured_out(
    repo: &Repo,
    report: &str,
    base_records: &[(&str, &[(usize, u64)])],
    branch_records: &[(&str, &[(usize, u64)])],
) -> Repo {
    let base_dir = measured_base(report);
    write_lcov(base_dir.path(), report, base_records);
    write_lcov(repo.path(), report, branch_records);
    base_dir
}
