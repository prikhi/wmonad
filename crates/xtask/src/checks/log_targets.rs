//! `log-targets`: refuse a log target written by hand in Rust
//! (`docs/agents/logging.md`, "Rust").
//!
//! The log hub records each event under the target it maps from the
//! module path, but the filter matches the target tracing gives it. A
//! `target:` in a tracing macro, or a `target =` in `#[instrument]`, makes
//! the two disagree, so an event is filtered under one name and shown
//! under another. Checks every Rust file under `crates/`.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use crate::files::{self, ListError, ReadError};
use crate::refusal::Refusal;

/// A tracing macro with `target:` first, or after a `name:` (tracing takes
/// it in those two places only), or `#[instrument]` with `target =` among
/// its own arguments. The `target` group is the word itself. The `log` group marks
/// a `log::` macro, which a test may call to stand in for a dependency.
static HAND_TARGET: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?P<log>\blog::)?\b(?:(?:trace|debug|info|warn|error)(?:_span)?|(?:event_|span_)?enabled|event|span)!\s*\(\s*(?:name\s*:\s*(?:"(?:[^"\\]|\\.)*"|[^,]*),\s*)?(?P<target>target)\s*:(?:[^:]|$)|#\[\s*(?:tracing::)?instrument\s*\((?:[^()]|\([^()]*\))*?\b(?P<attr>target)\s*="#,
    )
});
static RUST_FILE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(^|/)crates/.*\.rs$"));
static RUST_TESTS: LazyLock<Regex> = LazyLock::new(|| pattern("(^|/)crates/[^/]+/tests/"));

/// A pattern written in this file, which the tests compile.
fn pattern(text: &str) -> Regex {
    Regex::new(text).unwrap_or_else(|err| unreachable!("a fixed pattern compiles: {err}"))
}

/// A log target written by hand.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct HandTarget {
    /// The file.
    pub(crate) path: PathBuf,
    /// The line of the word `target`, from 1.
    pub(crate) line: usize,
}

impl Refusal for HandTarget {
    const CHECK: &'static str = "log-targets";

    fn place(&self) -> String {
        format!("{}:{}", self.path.display(), self.line)
    }

    fn what(&self) -> String {
        "a log target is written by hand.".to_owned()
    }

    fn fix(&self) -> String {
        "Drop the target; the log hub maps the module path to it. Rules: docs/agents/logging.md, \"Rust\".".to_owned()
    }
}

/// Why `log-targets` could not run.
#[derive(Debug, Error)]
pub(crate) enum LogTargetsError {
    /// The source files could not be listed.
    #[error(transparent)]
    List(#[from] ListError),
    /// A Rust file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
}

/// Check `paths`, or every Rust file under `crates/` that git knows about
/// when there are none.
///
/// # Errors
///
/// Fails when the files cannot be listed, or a Rust file cannot be read.
pub(crate) fn run(paths: &[PathBuf]) -> Result<Vec<HandTarget>, LogTargetsError> {
    let listed;
    let paths = if paths.is_empty() {
        listed = files::git_files(Path::new("."), &["crates"])?;
        &listed
    } else {
        paths
    };
    let mut refusals = Vec::new();
    for path in paths {
        if RUST_FILE.is_match(&path.to_string_lossy()) {
            refusals.extend(check(path, &files::read(path)?));
        }
    }
    Ok(refusals)
}

/// The hand-written targets in one file.
fn check(path: &Path, text: &str) -> Vec<HandTarget> {
    let in_tests = RUST_TESTS.is_match(&path.to_string_lossy());
    HAND_TARGET
        .captures_iter(text)
        .filter(|found| !(in_tests && found.name("log").is_some()))
        .filter_map(|found| found.name("target").or_else(|| found.name("attr")))
        .map(|word| HandTarget {
            path: path.to_path_buf(),
            line: text
                .get(..word.start())
                .map_or(0, |before| before.matches('\n').count())
                + 1,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::refusal::report;

    /// Fixture text with each `{t}` filled in at run time, so this file
    /// never holds a target the check would refuse.
    fn fixture(text: &str) -> String {
        text.replace("{t}", "t\u{61}rget")
    }

    /// Run the check on one file at `path` under a fresh root.
    fn refusals(path: &str, text: &str) -> Vec<HandTarget> {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, fixture(text)).unwrap();
        run(&[file]).unwrap()
    }

    fn lines(found: &[HandTarget]) -> Vec<usize> {
        found.iter().map(|t| t.line).collect()
    }

    #[test]
    fn a_macro_without_a_target_passes() {
        let text = "fn f() {\n    info!(win = %id, \"mapped\");\n    tracing::debug!(\"x\");\n}\n";
        assert_eq!(refusals("crates/a/src/lib.rs", text), []);
    }

    #[test]
    fn a_target_field_or_variable_passes() {
        // A field named after the word, and a struct field, are no target.
        let text = "fn f() {\n    info!({t} = %t, \"x\");\n    let s = S { {t}: 1 };\n}\n";
        assert_eq!(refusals("crates/a/src/lib.rs", text), []);
    }

    #[test]
    fn each_macro_with_a_target_is_refused() {
        let text = "fn f() {\n    info!({t}: \"a\", \"x\");\n    tracing::warn!( {t} : \"a\", \"x\");\n    event!({t}: \"a\", Level::INFO, \"x\");\n    let _s = debug_span!({t}: \"a\", \"s\");\n    let _t = span!({t}: \"a\", Level::INFO, \"s\");\n    error!({t}: \"a\", \"x\");\n    trace!({t}: \"a\", \"x\");\n}\n";
        assert_eq!(
            lines(&refusals("crates/a/src/lib.rs", text)),
            [2, 3, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn a_target_after_a_name_is_refused() {
        // tracing takes `name:` before `target:` in every event macro.
        let text = "fn f() {\n    info!(name: \"n\", {t}: \"a\", \"x\");\n    event!(\n        name: \"n\",\n        {t}: \"a\",\n        Level::INFO,\n        \"x\"\n    );\n}\n";
        assert_eq!(lines(&refusals("crates/a/src/lib.rs", text)), [2, 5]);
    }

    #[test]
    fn a_comma_in_the_name_hides_no_target() {
        let text = "fn f() { info!(name: \"a, \\\"b\\\", c\", {t}: \"t\", \"x\"); }\n";
        assert_eq!(lines(&refusals("crates/a/src/lib.rs", text)), [1]);
    }

    #[test]
    fn a_target_on_the_next_line_is_refused_on_its_line() {
        let text = "fn f() {\n    info!(\n        {t}: \"a\",\n        \"x\"\n    );\n}\n";
        let found = refusals("crates/a/src/lib.rs", text);
        assert_eq!(lines(&found), [3]);
        assert!(report(&found).ends_with(
            ":3: a log target is written by hand.\n    Drop the target; the log hub maps the module path to it. Rules: docs/agents/logging.md, \"Rust\"."
        ));
    }

    #[test]
    fn a_log_crate_macro_passes_only_in_tests() {
        // The hub's tests call `log::` the way a dependency does.
        let text = "fn t() { log::warn!({t}: \"calloop::sources\", \"x\"); }\n";
        assert_eq!(refusals("crates/a/tests/b.rs", text), []);
        assert_eq!(lines(&refusals("crates/a/src/lib.rs", text)), [1]);
    }

    #[test]
    fn enabled_macros_with_a_target_are_refused() {
        let text = "fn f() {\n    enabled!({t}: \"a\", Level::INFO);\n    event_enabled!({t}: \"a\", Level::INFO);\n    span_enabled!({t}: \"a\", Level::INFO);\n}\n";
        assert_eq!(lines(&refusals("crates/a/src/lib.rs", text)), [2, 3, 4]);
    }

    #[test]
    fn a_path_through_a_target_module_passes() {
        let text = "fn f() { info!({t}::NAME, \"x\"); }\n";
        assert_eq!(refusals("crates/a/src/lib.rs", text), []);
    }

    #[test]
    fn instrument_with_a_target_is_refused() {
        let text = "#[instrument(skip(x), {t} = \"a\")]\nfn f() {}\n#[tracing::instrument({t}=\"a\")]\nfn g() {}\n#[instrument(skip(x))]\nfn h() {}\n#[instrument(fields(a = v[0]), {t} = \"a\")]\nfn i() {}\n";
        assert_eq!(lines(&refusals("crates/a/src/lib.rs", text)), [1, 3, 7]);
    }

    #[test]
    fn a_target_field_in_instrument_passes() {
        let text = "#[instrument(fields({t} = %t))]\nfn f() {}\n";
        assert_eq!(refusals("crates/a/src/lib.rs", text), []);
    }

    #[test]
    fn tests_and_other_files_are_read_too() {
        let text = "fn t() { info!({t}: \"a\", \"x\"); }\n";
        assert_eq!(lines(&refusals("crates/a/tests/b.rs", text)), [1]);
        assert_eq!(refusals("docs/a.rs.md", text), []);
        assert_eq!(refusals("haskell/a/A.rs", text), []);
    }
}
