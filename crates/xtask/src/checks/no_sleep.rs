//! `no-sleep`: refuse sleeps in tests (`docs/agents/testing.md`, "Rules").
//!
//! A test that sleeps is slow and flaky: it waits on time instead of the
//! thing it needs. Checks the Rust files under `crates/*/tests/`, the Rust
//! code after a `#[cfg(test)]` in `crates/*/src/` (one that only declares
//! an item kept elsewhere, such as `mod support;`, does not count), and the
//! Haskell files under `haskell/*/test/`.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use crate::files::{self, ListError, ReadError};
use crate::refusal::Refusal;
use crate::regexes::pattern;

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
    let paths = files::given_or_listed(Path::new("."), paths, &["crates", "haskell"])?;
    let mut refusals = Vec::new();
    for path in paths.iter() {
        let name = path.to_string_lossy();
        let whole = RUST_TESTS.is_match(&name) || HASKELL_TESTS.is_match(&name);
        if whole || RUST_SRC.is_match(&name) {
            refusals.extend(check(path, &files::read(path)?, whole));
        }
    }
    Ok(refusals)
}

/// Whether the item that the `#[cfg(test)]` on `from`'s first line applies
/// to is a declaration ending in `;`. Other attributes and comments before
/// the item are passed over.
fn declares_only(from: &[&str]) -> bool {
    let Some((attribute, after)) = from.split_first() else {
        return false;
    };
    let rest = attribute
        .trim()
        .strip_prefix("#[cfg(test)]")
        .unwrap_or_default();
    std::iter::once(rest)
        .chain(after.iter().copied())
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("#[") && !line.starts_with("//"))
        .is_some_and(|item| item.ends_with(';'))
}

/// The sleeps in one file's test code: all of it when `whole`, else the
/// lines from the first `#[cfg(test)]` on, unless that attribute only
/// declares an item kept elsewhere, such as `#[cfg(test)] mod support;`.
/// Anything else after it counts as test code, so a case this misreads is
/// checked, never skipped.
fn check(path: &Path, text: &str, whole: bool) -> Vec<Sleep> {
    let lines = files::splitlines(text);
    let first = if whole {
        Some(0)
    } else {
        lines.iter().enumerate().position(|(index, line)| {
            line.trim().starts_with("#[cfg(test)]") && !declares_only(&lines[index..])
        })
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
    use test_assert::{assert_ends_with, assert_len, hint};

    use super::*;
    use crate::refusal::report;
    use crate::support::{hide, tree};

    /// Fixture text with each `{sleep}`, `{delay}` and `{with_cases}` filled
    /// in at run time, so this file never holds a sleep the check would
    /// refuse.
    fn fixture(text: &str) -> String {
        hide(
            text,
            &[("sleep", "sle\u{65}p"), ("delay", "thread\u{44}elay")],
        )
    }

    /// Run the check on one file at `path` under a fresh root.
    #[track_caller]
    fn refusals(path: &str, text: &str) -> Vec<Sleep> {
        let dir = tree(&[(path, text)]);
        run(&[dir.path().join(path)]).unwrap()
    }

    fn names(found: &[Sleep]) -> Vec<&str> {
        found.iter().map(|s| s.name).collect()
    }

    #[test]
    fn a_test_only_module_declared_elsewhere_does_not_start_the_tests() {
        // `#[cfg(test)] mod support;` loads a file from elsewhere; the code
        // below it is not test code.
        let text = fixture(
            "#[cfg(test)]\n#[path = \"../tests/support/mod.rs\"]\nmod support;\n\nfn wait() {\n    std::thread::{sleep}(d);\n}\n",
        );
        assert_eq!(refusals("crates/x/src/main.rs", &text), []);
        // Positive control: an inline test module below still counts.
        let inline = format!(
            "{text}#[cfg(test)]\nmod tests {{\n    fn t() {{ std::thread::{}(d); }}\n}}\n",
            "sle\u{65}p"
        );
        assert_len!(
            "the refusals of a file with an inline test module below",
            1,
            &refusals("crates/x/src/main.rs", &inline)
        );
    }

    #[test]
    fn a_test_module_written_any_way_still_starts_the_tests() {
        let sleep = "sle\u{65}p";
        for head in [
            "#[cfg(test)] mod tests {",
            "#[cfg(test)]\n// The tests.\nmod tests {",
            "#[cfg(test)]\nmod tests { fn t() {} }",
            "#[cfg(test)]\nfn helper(\n    a: u8,\n) {",
        ] {
            let text = format!("{head}\nfn t() {{ std::thread::{sleep}(d); }}\n}}\n");
            assert_len(
                &hint!("the refusals of a file whose tests start with").with(head),
                1,
                &refusals("crates/x/src/lib.rs", &text),
            );
        }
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
        assert_ends_with!(
            "the report of the refusal",
            &fixture(
                ":2: a test calls std::thread::{sleep}.\n    Wait on the event itself, or use the fake clock; never sleep in a test. Rules: docs/agents/testing.md."
            ),
            &report(&found)
        );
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
