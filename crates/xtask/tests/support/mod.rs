//! Test helpers shared by xtask's unit tests, which include this file
//! from `src/main.rs`, and by `tests/cli.rs`.
//!
//! Both test builds must use every public helper here, or the build fails
//! on dead code. A helper that only one side needs lives beside that side.
//! The helpers fail loudly with `expect`, which clippy allows in the unit
//! tests and `tests/cli.rs` allows for its whole crate.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;
use test_assert::{assert_exit, hint};

/// Write `text` to `path`, making its folders first.
#[track_caller]
pub(crate) fn write_file(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("make the file's folders");
    }
    fs::write(path, text).expect("write the file");
}

/// A fresh scratch folder holding `files`, each a path under the folder
/// and its text.
#[track_caller]
pub(crate) fn tree(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().expect("make a scratch folder");
    for (path, text) in files {
        write_file(&dir.path().join(path), text);
    }
    dir
}

/// Write a shell script with `body` to `path` and make it executable,
/// to stand in for a tool a check runs.
#[track_caller]
pub(crate) fn executable(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    write_file(path, body);
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .expect("make the script executable");
}

/// `text` with each `{key}` replaced by its word. A check's tests write
/// the words the check refuses this way, spelled with an escape such as
/// `"sle\u{65}p"`, so the test file itself never holds one.
pub(crate) fn hide(text: &str, words: &[(&str, &str)]) -> String {
    words.iter().fold(text.to_owned(), |text, (key, word)| {
        text.replace(&format!("{{{key}}}"), word)
    })
}

/// `command` with every inherited `GIT_*` variable removed, so a git hook
/// that runs the tests cannot point git at the real repository.
pub(crate) fn without_git_env(command: &mut Command) -> &mut Command {
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
}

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
