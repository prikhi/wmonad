//! Shared helpers for the tests of checks that `check-engine` runs.
//!
//! - [`Scripted`] stands in for the runner: it answers each program a
//!   check starts from a script, and records what it was asked to run.
//! - [`tree`] makes a scratch root that holds the files a test names.
//! - [`run_one`] runs one entry through the engine, as `check NAME FILES`
//!   does, and gives back the typed report.
//! - [`at_line`] is the refusal a test expects at a line of a file.
//! - [`input`] is a check's input with no options.
//!
//! These helpers use only the engine's public interface. A helper about one
//! check stays in that check's tests.

#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use check_engine::registry::{Given, Options, Registry, Selection};
use check_engine::{Entry, Input, Place, Program, Ran, Refusal, Report, RunError, Runner};
use tempfile::TempDir;

/// No options, for an input that needs none.
static NO_OPTIONS: Options = Options::new();

/// The input of a check at `root` with `runner` and no options.
#[must_use]
pub fn input<'a>(root: &'a Path, runner: &'a dyn Runner) -> Input<'a> {
    Input {
        root,
        runner,
        options: &NO_OPTIONS,
    }
}

/// The value behind `mutex`. A test that panicked while it held the lock
/// already failed, so the value is taken as it is.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // `wmonad_test_support::clock::lock` is the same line. It stays apart:
    // that crate depends on the compositor, which the checks never build,
    // and `test-assert` holds only assertions.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a [`Scripted`] runner answers past its script.
type Rule = dyn Fn(&Program) -> Ran + Send + Sync;

/// A runner that answers from a script, in order, and records each program
/// it was asked to run. Once the script is used up, its rule answers, if
/// it has one. A call with no answer fails the test.
#[derive(Default)]
pub struct Scripted {
    answers: Mutex<VecDeque<Answer>>,
    rule: Option<Box<Rule>>,
    calls: Mutex<Vec<Program>>,
}

impl std::fmt::Debug for Scripted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scripted")
            .field("answers", &self.answers)
            .field("rule", &self.rule.as_ref().map(|_| "a rule"))
            .field("calls", &self.calls)
            .finish()
    }
}

/// One scripted answer.
#[derive(Debug)]
enum Answer {
    Ran(Ran),
    CannotStart,
}

impl Scripted {
    /// A runner with no answers yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// This runner, with the next program it runs exiting with `code` after
    /// it prints `stdout` and nothing on stderr.
    #[must_use]
    pub fn exits(self, code: i32, stdout: &str) -> Self {
        lock(&self.answers).push_back(Answer::Ran(Ran {
            code: Some(code),
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }));
        self
    }

    /// This runner, with the next program it runs doing what `ran` says.
    #[must_use]
    pub fn ran(self, ran: Ran) -> Self {
        lock(&self.answers).push_back(Answer::Ran(ran));
        self
    }

    /// This runner, with the next program it runs failing to start, as a
    /// program that is not installed does.
    #[must_use]
    pub fn cannot_start(self) -> Self {
        lock(&self.answers).push_back(Answer::CannotStart);
        self
    }

    /// This runner, answering every call past the script with what `rule`
    /// makes of the program.
    #[must_use]
    pub fn answering(mut self, rule: impl Fn(&Program) -> Ran + Send + Sync + 'static) -> Self {
        self.rule = Some(Box::new(rule));
        self
    }

    /// The programs it was asked to run, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<Program> {
        lock(&self.calls).clone()
    }
}

impl Runner for Scripted {
    fn run(&self, program: &Program) -> Result<Ran, RunError> {
        lock(&self.calls).push(program.clone());
        let next = lock(&self.answers).pop_front();
        match next {
            Some(Answer::Ran(ran)) => Ok(ran),
            Some(Answer::CannotStart) => Err(RunError {
                name: program.name.clone(),
                source: io::Error::from(io::ErrorKind::NotFound),
            }),
            None => self.rule.as_ref().map_or_else(
                || panic!("the script has no answer left for {program:?}"),
                |rule| Ok(rule(program)),
            ),
        }
    }
}

/// Write `text` to `path`, making its folders first.
///
/// # Panics
///
/// When the folders or the file cannot be written.
#[track_caller]
pub fn write_file(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|err| panic!("make the file's folders: {err}"));
    }
    fs::write(path, text).unwrap_or_else(|err| panic!("write {}: {err}", path.display()));
}

/// A fresh scratch root holding `files`, each a path under the root and its
/// text.
///
/// # Panics
///
/// When the folder or a file cannot be made.
#[track_caller]
#[must_use]
pub fn tree(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("make a scratch folder: {err}"));
    for (path, text) in files {
        write_file(&dir.path().join(path), text);
    }
    dir
}

/// The report of `entry` run alone at `root` over `files` (paths from the
/// root), with `runner`, as `check NAME FILES` runs it.
///
/// Only the files in the entry's scope reach the check. With no files, git lists them under
/// the root, as for `check NAME`.
///
/// # Panics
///
/// When the entry's scope does not compile, or git cannot list the files.
#[track_caller]
pub fn run_one(entry: &Entry, root: &Path, runner: &dyn Runner, files: &[&str]) -> Report {
    let entries = std::slice::from_ref(entry);
    let registry =
        Registry::new(entries).unwrap_or_else(|err| panic!("the entry cannot run: {err}"));
    let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    registry
        .run(
            &input(root, runner),
            Selection::One {
                name: entry.name,
                given: Given {
                    files: &files,
                    ..Given::default()
                },
            },
        )
        .unwrap_or_else(|err| panic!("the entry did not run: {err}"))
}

/// The refusal at line `line` of `path` (from the root) that says `what`
/// is wrong and how to `fix` it, with no details.
#[must_use]
pub fn at_line(
    path: &str,
    line: usize,
    what: impl Into<String>,
    fix: impl Into<String>,
) -> Refusal {
    Refusal::new(Place::Line(PathBuf::from(path), line), what, fix)
}
