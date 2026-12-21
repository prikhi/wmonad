//! `no-sleep`: refuse sleeps in tests (`docs/agents/testing.md`, "Rules").
//!
//! A test that sleeps is slow and flaky: it waits on time instead of the
//! thing it needs. Checks the Rust files under `crates/*/tests/`, the Rust
//! code after a `#[cfg(test)]` in `crates/*/src/`, and the Haskell files
//! under `haskell/*/test/`.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use crate::files::{self, ListError, ReadError};
use crate::refusal::Refusal;

/// Each sleep and the name the refusal gives it.
static SLEEPS: LazyLock<[(Regex, &str); 3]> = LazyLock::new(|| {
    [
        (pattern(r"\bthread::sleep\b"), "std::thread::sleep"),
        (pattern(r"\bthreadDelay\b"), "threadDelay"),
        (pattern(r"\b(tokio::time::)?sleep\s*\("), "sleep"),
    ]
});
static RUST_TESTS: LazyLock<Regex> = LazyLock::new(|| pattern(r"(^|/)crates/[^/]+/tests/.*\.rs$"));
static RUST_SRC: LazyLock<Regex> = LazyLock::new(|| pattern(r"(^|/)crates/[^/]+/src/.*\.rs$"));
static HASKELL_TESTS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(^|/)haskell/[^/]+/test/.*\.hs$"));

/// A pattern written in this file, which the tests compile.
fn pattern(text: &str) -> Regex {
    Regex::new(text).unwrap_or_else(|err| unreachable!("a fixed pattern compiles: {err}"))
}

/// A test that sleeps.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Sleep {
    /// The file.
    pub(crate) path: PathBuf,
    /// The line, from 1.
    pub(crate) line: usize,
    /// The sleep it calls.
    pub(crate) name: &'static str,
}

impl Refusal for Sleep {
    const CHECK: &'static str = "no-sleep";

    fn place(&self) -> String {
        format!("{}:{}", self.path.display(), self.line)
    }

    fn what(&self) -> String {
        format!("a test calls {}.", self.name)
    }

    fn fix(&self) -> String {
        "Wait on the event itself, or use the fake clock; never sleep in a test. Rules: docs/agents/testing.md.".to_owned()
    }
}

/// Why `no-sleep` could not run.
#[derive(Debug, Error)]
pub(crate) enum NoSleepError {
    /// The source files could not be listed.
    #[error(transparent)]
    List(#[from] ListError),
    /// A test file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
}

/// Check `paths`, or every file under `crates/` and `haskell/` that git
/// knows about when there are none. Only test code is read.
///
/// # Errors
///
/// Fails when the files cannot be listed, or a test file cannot be read.
pub(crate) fn run(paths: &[PathBuf]) -> Result<Vec<Sleep>, NoSleepError> {
    let listed;
    let paths = if paths.is_empty() {
        listed = files::git_files(Path::new("."), &["crates", "haskell"])?;
        &listed
    } else {
        paths
    };
    let mut refusals = Vec::new();
    for path in paths {
        let name = path.to_string_lossy();
        let whole = RUST_TESTS.is_match(&name) || HASKELL_TESTS.is_match(&name);
        if whole || RUST_SRC.is_match(&name) {
            refusals.extend(check(path, &files::read(path)?, whole));
        }
    }
    Ok(refusals)
}

/// The sleeps in one file's test code: all of it when `whole`, else the
/// lines from the first `#[cfg(test)]` on.
fn check(path: &Path, text: &str, whole: bool) -> Vec<Sleep> {
    let lines = files::splitlines(text);
    let first = if whole {
        Some(0)
    } else {
        lines
            .iter()
            .position(|line| line.trim().starts_with("#[cfg(test)]"))
    };
    let Some(first) = first else {
        return Vec::new();
    };
    lines
        .iter()
        .enumerate()
        .skip(first)
        .filter_map(|(index, line)| {
            SLEEPS
                .iter()
                .find(|(sleep, _)| sleep.is_match(line))
                .map(|&(_, name)| Sleep {
                    path: path.to_path_buf(),
                    line: index + 1,
                    name,
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::refusal::report;

    /// Fixture text with each `{sleep}`, `{delay}` and `{with_cases}` filled
    /// in at run time, so this file never holds a sleep the check would
    /// refuse.
    fn fixture(text: &str) -> String {
        text.replace("{sleep}", "sle\u{65}p")
            .replace("{delay}", "thread\u{44}elay")
    }

    /// Run the check on one file at `path` under a fresh root.
    fn refusals(path: &str, text: &str) -> Vec<Sleep> {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        run(&[file]).unwrap()
    }

    fn names(found: &[Sleep]) -> Vec<&str> {
        found.iter().map(|s| s.name).collect()
    }

    #[test]
    fn a_test_that_waits_on_nothing_passes() {
        assert_eq!(refusals("crates/x/tests/a.rs", "#[test]\nfn t() {}\n"), []);
    }

    #[test]
    fn a_sleep_outside_the_tests_passes() {
        let text = "pub fn wait() { std::thread::{sleep}(d); }\n";
        assert_eq!(refusals("crates/x/src/lib.rs", &fixture(text)), []);
    }

    #[test]
    fn thread_sleep_in_a_test_file_is_refused() {
        let found = refusals(
            "crates/x/tests/a.rs",
            &fixture("#[test]\nfn t() { std::thread::{sleep}(d); }\n"),
        );
        assert_eq!(names(&found), [fixture("std::thread::{sleep}").as_str()]);
        assert_eq!(found[0].line, 2);
        assert!(report(&found).ends_with(&fixture(
            ":2: a test calls std::thread::{sleep}.\n    Wait on the event itself, or use the fake clock; never sleep in a test. Rules: docs/agents/testing.md."
        )));
    }

    #[test]
    fn thread_sleep_under_cfg_test_is_refused() {
        let text = "pub fn f() {}\n#[cfg(test)]\nmod tests {\n    fn t() { std::thread::{sleep}(d); }\n}\n";
        let found = refusals("crates/x/src/lib.rs", &fixture(text));
        assert_eq!(names(&found), [fixture("std::thread::{sleep}").as_str()]);
        assert_eq!(found[0].line, 4);
    }

    #[test]
    fn a_sleep_before_cfg_test_passes() {
        let text = "fn f() { std::thread::{sleep}(d); }\n#[cfg(test)]\nmod tests {}\n";
        assert_eq!(refusals("crates/x/src/lib.rs", &fixture(text)), []);
    }

    #[test]
    fn thread_delay_in_a_haskell_test_is_refused() {
        let found = refusals("haskell/x/test/ATest.hs", &fixture("t = {delay} 1000\n"));
        assert_eq!(names(&found), [fixture("{delay}").as_str()]);
    }

    #[test]
    fn a_bare_sleep_call_is_refused() {
        let found = refusals(
            "crates/x/tests/a.rs",
            &fixture("async fn t() { {sleep}(d).await; }\n"),
        );
        assert_eq!(names(&found), ["sleep"]);
    }

    #[test]
    fn a_tokio_sleep_is_refused_once() {
        let found = refusals(
            "crates/x/tests/a.rs",
            &fixture("tokio::time::{sleep} (d);\n"),
        );
        assert_eq!(names(&found), ["sleep"]);
    }

    #[test]
    fn haskell_source_outside_the_tests_passes() {
        assert_eq!(
            refusals("haskell/x/src/A.hs", &fixture("t = {delay} 1000\n")),
            []
        );
    }

    #[test]
    fn a_word_that_contains_sleep_passes() {
        let text = "fn t() { asleep(d); thread::sleepy(); }\n";
        assert_eq!(refusals("crates/x/tests/a.rs", &fixture(text)), []);
    }
}
