//! The registry: one entry per check, and running them.
//!
//! An entry's kind decides what the check gets and where it runs, so no
//! entry can ask for an input that is missing where it runs:
//!
//! - A Files check gets the files in its scope: in a commit hook the staged
//!   ones, else all the files git lists.
//! - A Tree check gets the root, and the base when the run has one. It may
//!   use the base only to skip slow work when nothing it reads changed.
//! - A Branch check gets the root and the base, and runs only with a base.
//! - A Message check gets a commit message file, and runs only when named.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use regex::Regex;
use thiserror::Error;

use crate::files::{self, ListError};
use crate::refusal::{CouldNotRun, Refusal};
use crate::report::{Checked, Outcome, Report};
use crate::runner::Runner;

/// One check.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    /// Its name: the mode of `check` that runs it, and its hook's id.
    pub name: &'static str,
    /// What it keeps, for people: its line in `check --help` and its
    /// hook's label.
    pub description: &'static str,
    /// The rule it enforces, named after its refusals.
    pub rules: Rules,
    /// The options its mode takes, which only a caller has.
    pub options: &'static [Opt],
    /// What it gets and where it runs.
    pub kind: Kind,
}

/// An option of one check's mode, which takes a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opt {
    /// The long name, without the dashes.
    pub name: &'static str,
    /// The name of its value in the help, such as `DIR`.
    pub value: &'static str,
    /// What it gives the check, for the help.
    pub help: &'static str,
}

/// Where a check's rule is written: a file, and a section of it if the
/// rule is not the whole file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// The file, as a path from the root.
    pub file: &'static str,
    /// The section's heading, if any.
    pub section: Option<&'static str>,
}

impl fmt::Display for Rules {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.section {
            None => f.write_str(self.file),
            Some(section) => write!(f, "{}, \"{section}\"", self.file),
        }
    }
}

/// What a check gets and where it runs.
#[derive(Debug, Clone, Copy)]
pub enum Kind {
    /// A check over the files in its scope.
    Files {
        /// Its files.
        scope: Scope,
        /// The check itself.
        check: FilesCheck,
    },
    /// A check over the whole root.
    Tree {
        /// Whether, and on which staged files, its commit hook runs.
        hook: Hook,
        /// The check itself.
        check: TreeCheck,
    },
    /// A check of what a branch changes since its base.
    Branch {
        /// The check itself.
        check: BranchCheck,
    },
    /// A check of a commit message, in the commit-msg hook.
    Message {
        /// The check itself.
        check: MessageCheck,
    },
}

/// Whether a Tree check runs in the commit hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hook {
    /// It runs when a staged file is in this scope.
    On(Scope),
    /// It stays out of the hook, for this reason, and runs in CI on its own.
    Out(&'static str),
}

/// The files a check takes, as two regular expressions over paths from
/// the root.
///
/// A file is in scope when `takes` matches somewhere in its path
/// and `leaves_out`, if any, does not. Both use only what the `regex`
/// crate and the hook runner read alike: no look-around and no
/// back-references.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    /// The files the check takes.
    pub takes: &'static str,
    /// The files among them that it leaves out.
    pub leaves_out: Option<&'static str>,
}

/// A Files check: what it refuses in `files`, paths from the root that are
/// all in its scope.
pub type FilesCheck = fn(&Input<'_>, &[PathBuf]) -> Result<Vec<Refusal>, CouldNotRun>;

/// A Tree check: what it refuses under the root. `base` is the run's base,
/// if it has one.
pub type TreeCheck = fn(&Input<'_>, Option<&str>) -> Result<Vec<Refusal>, CouldNotRun>;

/// A Branch check: what it refuses in what the branch changes since `base`.
pub type BranchCheck = fn(&Input<'_>, &str) -> Result<Vec<Refusal>, CouldNotRun>;

/// A Message check: what it refuses in the commit message file `message`.
pub type MessageCheck = fn(&Input<'_>, &Path) -> Result<Vec<Refusal>, CouldNotRun>;

/// The values a caller gave a mode's options, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options(BTreeMap<&'static str, OsString>);

impl Options {
    /// No options.
    #[must_use]
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// These options with `name` set to `value`.
    #[must_use]
    pub fn with(mut self, name: &'static str, value: impl Into<OsString>) -> Self {
        self.0.insert(name, value.into());
        self
    }

    /// The value given for `name`, if any.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&OsStr> {
        self.0.get(name).map(OsString::as_os_str)
    }
}

/// What every check gets: the root it reads its files from, the runner it
/// starts outside programs with, and its mode's options.
#[derive(Debug, Clone, Copy)]
pub struct Input<'a> {
    /// The repository root.
    pub root: &'a Path,
    /// The runner for outside programs.
    pub runner: &'a dyn Runner,
    /// The values of the mode's options, empty in a run of every check.
    pub options: &'a Options,
}

/// The names `check` itself takes, and the names of a mode's own files and
/// message file, which no mode's option may repeat.
pub const RESERVED: [&str; 6] = [
    "base",
    "branch-only",
    "write-hooks",
    "help",
    "files",
    "message",
];

/// Stop the build when a mode's option repeats an option of `check` itself
/// or another option of the same mode. Call it in a `const` item over the
/// registry.
///
/// ```compile_fail
/// use check_engine::registry::{assert_options, Entry, Hook, Kind, Opt, Rules, Scope};
///
/// const BASE: Opt = Opt { name: "base", value: "REF", help: "a base" };
/// const ENTRIES: &[Entry] = &[Entry {
///     name: "tree",
///     description: "a check",
///     rules: Rules { file: "r.md", section: None },
///     options: &[BASE],
///     kind: Kind::Tree {
///         hook: Hook::Out("slow"),
///         check: |_, _| Ok(Vec::new()),
///     },
/// }];
/// const _: () = assert_options(ENTRIES);
/// ```
///
/// # Panics
///
/// While the build runs, with a message that names the check, the option
/// and the fix.
pub const fn assert_options(entries: &[Entry]) {
    let mut entries = entries;
    while let [entry, later_entries @ ..] = entries {
        let mut options = entry.options;
        while let [option, later @ ..] = options {
            let mut reserved: &[&str] = &RESERVED;
            while let [name, rest @ ..] = reserved {
                if same(option.name, name) {
                    const_panic::concat_panic!(
                        "check `",
                        display: entry.name,
                        "`: its option --",
                        display: option.name,
                        " is already an option of `check` itself. Rename the option."
                    );
                }
                reserved = rest;
            }
            let mut others = later;
            while let [other, rest @ ..] = others {
                if same(option.name, other.name) {
                    const_panic::concat_panic!(
                        "check `",
                        display: entry.name,
                        "`: it declares the option --",
                        display: option.name,
                        " twice. Remove one."
                    );
                }
                others = rest;
            }
            options = later;
        }
        entries = later_entries;
    }
}

/// Whether two texts are the same, at compile time.
const fn same(a: &str, b: &str) -> bool {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a, b) {
            ([], []) => return true,
            ([x, rest_a @ ..], [y, rest_b @ ..]) if *x == *y => {
                a = rest_a;
                b = rest_b;
            }
            _ => return false,
        }
    }
}

/// A registry that cannot run.
#[derive(Debug, Error)]
pub enum RegistryError {
    /// Two entries have the same name.
    #[error("two checks are named {0}")]
    Duplicate(&'static str),
    /// A scope's expression is not a regular expression the engine reads.
    #[error("check {check}: {pattern:?} is not a regular expression the engine reads: {source}")]
    Scope {
        /// The check's name.
        check: &'static str,
        /// The expression.
        pattern: &'static str,
        /// What the `regex` crate said.
        source: Box<regex::Error>,
    },
}

/// A run that could not start any check.
#[derive(Debug, Error)]
pub enum NotRun {
    /// The selection names no check of the registry.
    #[error("no check is named {0}")]
    NoSuchCheck(String),
    /// A Branch check was named with no base.
    #[error("{0} checks a branch against its base: give it with --base")]
    NoBase(&'static str),
    /// `--branch-only` was given with no base.
    #[error("--branch-only needs a --base")]
    BranchOnly,
    /// A Message check was named with no message file.
    #[error("{0} checks a commit message: give the file it is in")]
    NoMessage(&'static str),
    /// Git could not list the files.
    #[error(transparent)]
    List(#[from] ListError),
}

/// A scope, compiled.
#[derive(Debug)]
struct Matcher {
    takes: Regex,
    leaves_out: Option<Regex>,
}

impl Matcher {
    fn new(check: &'static str, scope: Scope) -> Result<Self, RegistryError> {
        let compile = |pattern| {
            Regex::new(pattern).map_err(|source| RegistryError::Scope {
                check,
                pattern,
                source: Box::new(source),
            })
        };
        Ok(Self {
            takes: compile(scope.takes)?,
            leaves_out: scope.leaves_out.map(compile).transpose()?,
        })
    }

    fn picks(&self, path: &Path) -> bool {
        let path = path.to_string_lossy();
        self.takes.is_match(&path) && !self.leaves_out.as_ref().is_some_and(|r| r.is_match(&path))
    }
}

/// The scope an entry's files or hook have, if any.
const fn scope(kind: &Kind) -> Option<Scope> {
    match kind {
        Kind::Files { scope, .. }
        | Kind::Tree {
            hook: Hook::On(scope),
            ..
        } => Some(*scope),
        Kind::Tree {
            hook: Hook::Out(_), ..
        }
        | Kind::Branch { .. }
        | Kind::Message { .. } => None,
    }
}

/// Which checks a run runs.
#[derive(Debug, Clone, Copy)]
#[expect(
    variant_size_differences,
    reason = "One carries a Given with files, base and message; the other selections carry only a base"
)]
pub enum Selection<'a> {
    /// Every Files and Tree check, in registry order, and every Branch
    /// check too when the run has a base.
    All {
        /// The branch's base, such as `origin/master`.
        base: Option<&'a str>,
    },
    /// Every Branch check, in registry order, and no other kind. Needs a
    /// base.
    BranchOnly {
        /// The branch's base, such as `HEAD^1`.
        base: Option<&'a str>,
    },
    /// The check named `name` alone.
    One {
        /// The check's name.
        name: &'a str,
        /// What the check gets besides the root.
        given: Given<'a>,
    },
}

/// What a run of one check gives it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Given<'a> {
    /// A Files check's files, as paths from the root, which may start with
    /// `./`. With none, git lists them. Either way only the files in its
    /// scope reach it.
    pub files: &'a [PathBuf],
    /// The base, which a Branch check needs and a Tree check may use.
    pub base: Option<&'a str>,
    /// The commit message file, which a Message check needs.
    pub message: Option<&'a Path>,
}

/// The checks of one repository, ready to run.
#[derive(Debug)]
pub struct Registry<'a> {
    entries: &'a [Entry],
    matchers: Vec<Option<Matcher>>,
}

impl<'a> Registry<'a> {
    /// The registry of `entries`.
    ///
    /// # Errors
    ///
    /// Fails when two entries share a name, or a scope does not compile.
    pub fn new(entries: &'a [Entry]) -> Result<Self, RegistryError> {
        let mut matchers = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            if entries[..index].iter().any(|e| e.name == entry.name) {
                return Err(RegistryError::Duplicate(entry.name));
            }
            matchers.push(
                scope(&entry.kind)
                    .map(|scope| Matcher::new(entry.name, scope))
                    .transpose()?,
            );
        }
        Ok(Self { entries, matchers })
    }

    /// The entries, in order.
    #[must_use]
    pub const fn entries(&self) -> &'a [Entry] {
        self.entries
    }

    /// Whether `path` is in the scope of the check named `name`: its files,
    /// or the files whose staging runs its hook. A name that is no check's,
    /// or a check with no scope, takes nothing.
    #[must_use]
    pub fn picks(&self, name: &str, path: &Path) -> bool {
        self.position(name)
            .and_then(|index| self.matchers[index].as_ref())
            .is_some_and(|matcher| matcher.picks(path))
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.name == name)
    }

    /// Run the checks that `selection` picks. A check that refuses, or
    /// cannot run, does not stop the others.
    ///
    /// # Errors
    ///
    /// Fails, running nothing, when the selection names no check, names a
    /// check without what it needs, or git cannot list the files.
    pub fn run(&self, input: &Input<'_>, selection: Selection<'_>) -> Result<Report, NotRun> {
        let (picked, given) = match selection {
            Selection::All { base } => {
                let picked = (0..self.entries.len())
                    .filter(|&index| match self.entries[index].kind {
                        Kind::Files { .. } | Kind::Tree { .. } => true,
                        Kind::Branch { .. } => base.is_some(),
                        Kind::Message { .. } => false,
                    })
                    .collect();
                (
                    picked,
                    Given {
                        base,
                        ..Given::default()
                    },
                )
            }
            Selection::BranchOnly { base } => {
                let Some(base) = base else {
                    return Err(NotRun::BranchOnly);
                };
                let picked = (0..self.entries.len())
                    .filter(|&index| matches!(self.entries[index].kind, Kind::Branch { .. }))
                    .collect();
                (
                    picked,
                    Given {
                        base: Some(base),
                        ..Given::default()
                    },
                )
            }
            Selection::One { name, given } => {
                let index = self
                    .position(name)
                    .ok_or_else(|| NotRun::NoSuchCheck(name.to_owned()))?;
                let entry = &self.entries[index];
                match entry.kind {
                    Kind::Branch { .. } if given.base.is_none() => {
                        return Err(NotRun::NoBase(entry.name));
                    }
                    Kind::Message { .. } if given.message.is_none() => {
                        return Err(NotRun::NoMessage(entry.name));
                    }
                    _ => {}
                }
                (vec![index], given)
            }
        };
        let wants_list = given.files.is_empty()
            && picked
                .iter()
                .any(|&index| matches!(self.entries[index].kind, Kind::Files { .. }));
        let files: Vec<PathBuf> = if wants_list {
            files::list(input.root)?
        } else {
            given
                .files
                .iter()
                .map(PathBuf::as_path)
                .map(from_root)
                .collect()
        };
        let checked = picked
            .into_iter()
            .map(|index: usize| {
                let entry = &self.entries[index];
                let result = match entry.kind {
                    Kind::Files { check, .. } => {
                        let mine: Vec<PathBuf> = files
                            .iter()
                            .filter(|path| self.picks(entry.name, path))
                            .cloned()
                            .collect();
                        check(input, &mine)
                    }
                    Kind::Tree { check, .. } => check(input, given.base),
                    Kind::Branch { check } => check(input, given.base.unwrap_or_default()),
                    Kind::Message { check } => {
                        check(input, given.message.unwrap_or_else(|| Path::new("")))
                    }
                };
                Checked {
                    name: entry.name,
                    rules: entry.rules,
                    outcome: Outcome::of(result),
                }
            })
            .collect();
        Ok(Report::new(checked))
    }
}

/// `path` with any `./` taken out, so that it reads as the scopes do.
fn from_root(path: &Path) -> PathBuf {
    path.components()
        .filter(|part| !matches!(part, Component::CurDir))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use test_assert::{assert_err, assert_matches, assert_ok};

    use super::*;
    use crate::runner::System;
    use crate::testing::{RULES, each_file, entry, run_git, takes, tree};

    /// A Files check that cannot run.
    fn broken(_: &Input<'_>, _: &[PathBuf]) -> Result<Vec<Refusal>, CouldNotRun> {
        Err(CouldNotRun::from(std::io::Error::other("broken")))
    }

    const fn files(name: &'static str, scope: &'static str, check: FilesCheck) -> Entry {
        entry(name, "a check", takes(scope), check)
    }

    /// The report of the check `name` of `entries` run alone at `root` over
    /// `given`.
    #[track_caller]
    fn run_given(entries: &[Entry], root: &Path, name: &str, given: &[&str]) -> Report {
        let registry = assert_ok!("the registry", Registry::new(entries));
        let given: Vec<PathBuf> = given.iter().map(PathBuf::from).collect();
        assert_ok!(
            "the run",
            registry.run(
                &input(root),
                Selection::One {
                    name,
                    given: Given {
                        files: &given,
                        ..Given::default()
                    }
                }
            )
        )
    }

    /// The files each check of `report` refused, by check.
    fn refused(report: &Report) -> Vec<(&'static str, Vec<String>)> {
        report
            .checked()
            .iter()
            .map(|checked| {
                let places = match &checked.outcome {
                    Outcome::Refused(found) => {
                        found.iter().map(|r| r.place().to_string()).collect()
                    }
                    Outcome::Passed | Outcome::CouldNotRun(_) => Vec::new(),
                };
                (checked.name, places)
            })
            .collect()
    }

    static NO_OPTIONS: Options = Options::new();

    fn input(root: &Path) -> Input<'_> {
        Input {
            root,
            runner: &System,
            options: &NO_OPTIONS,
        }
    }

    #[test]
    fn a_scope_takes_what_it_matches_less_what_it_leaves_out() {
        let scope = Scope {
            takes: r"\.md$",
            leaves_out: Some("(^|/)snippets/"),
        };
        let matcher = assert_ok!("the compiled scope", Matcher::new("c", scope));
        let paths = ["docs/a.md", "docs/snippets/a.md", "docs/a.rs"];
        assert_eq!(
            paths.map(|path| matcher.picks(Path::new(path))),
            [true, false, false]
        );
        let open = assert_ok!(
            "a scope that leaves nothing out",
            Matcher::new(
                "c",
                Scope {
                    leaves_out: None,
                    ..scope
                }
            )
        );
        assert_eq!(
            paths.map(|path| open.picks(Path::new(path))),
            [true, true, false]
        );
    }

    #[test]
    fn given_files_are_narrowed_to_the_scope() {
        let entries = [files("md", r"\.md$", each_file)];
        let report = run_given(&entries, Path::new("/nonexistent"), "md", &["a.md", "b.rs"]);
        assert_eq!(refused(&report), [("md", vec!["a.md".to_owned()])]);
    }

    #[test]
    fn a_given_path_may_start_from_the_current_folder() {
        let entries = [files("md", r"^docs/.*\.md$", each_file)];
        let report = run_given(&entries, Path::new("/nonexistent"), "md", &["./docs/a.md"]);
        assert_eq!(refused(&report), [("md", vec!["docs/a.md".to_owned()])]);
    }

    #[test]
    fn a_run_of_all_goes_on_after_a_check_cannot_run() {
        let dir = tree(&[("a.md", ""), ("b.rs", "")]);
        run_git(dir.path(), &["init", "-q"]);
        let entries = [
            files("broken", ".", broken),
            files("md", r"\.md$", each_file),
            files("rs", r"\.rs$", each_file),
        ];
        let registry = assert_ok!("the registry", Registry::new(&entries));
        let report = assert_ok!(
            "the run",
            registry.run(&input(dir.path()), Selection::All { base: None })
        );
        assert_eq!(
            refused(&report),
            [
                ("broken", vec![]),
                ("md", vec!["a.md".to_owned()]),
                ("rs", vec!["b.rs".to_owned()]),
            ]
        );
        assert_matches!(
            "the outcome of the check that cannot run",
            &report.checked()[0].outcome,
            Outcome::CouldNotRun(_)
        );
    }

    #[test]
    fn a_listing_that_fails_runs_no_check() {
        let dir = tempfile::tempdir().unwrap();
        let entries = [
            files("md", r"\.md$", each_file),
            files("rs", r"\.rs$", each_file),
        ];
        let registry = assert_ok!("the registry", Registry::new(&entries));
        for selection in [
            Selection::All { base: None },
            Selection::One {
                name: "md",
                given: Given::default(),
            },
        ] {
            assert_matches!(
                "the run outside a repository",
                registry.run(&input(dir.path()), selection),
                Err(NotRun::List(_))
            );
        }
    }

    #[test]
    fn a_name_that_is_no_check_s_runs_nothing() {
        let entries = [files("md", r"\.md$", each_file)];
        let registry = assert_ok!("the registry", Registry::new(&entries));
        let given = [PathBuf::from("a.md")];
        let err = assert_err!(
            "the run of a check that is not there",
            registry.run(
                &input(Path::new("/nonexistent")),
                Selection::One {
                    name: "rs",
                    given: Given {
                        files: &given,
                        ..Given::default()
                    },
                }
            )
        );
        assert_eq!(err.to_string(), "no check is named rs");
    }

    #[test]
    fn one_check_runs_alone() {
        let entries = [
            files("broken", ".", broken),
            files("md", r"\.md$", each_file),
        ];
        let report = run_given(&entries, Path::new("/nonexistent"), "md", &["a.md"]);
        assert_eq!(refused(&report), [("md", vec!["a.md".to_owned()])]);
    }

    #[test]
    fn a_check_reads_from_the_root_it_is_given() {
        thread_local! {
            static SEEN: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
        }
        #[expect(
            clippy::unnecessary_wraps,
            reason = "it has the signature of a Files check"
        )]
        fn record(input: &Input<'_>, _: &[PathBuf]) -> Result<Vec<Refusal>, CouldNotRun> {
            SEEN.set(Some(input.root.to_path_buf()));
            Ok(Vec::new())
        }
        let entries = [files("rec", ".", record)];
        let report = run_given(&entries, Path::new("/the/root"), "rec", &["x"]);
        assert_matches!(
            "the outcome of a check that refuses nothing",
            &report.checked()[0].outcome,
            Outcome::Passed
        );
        assert_eq!(SEEN.take(), Some(PathBuf::from("/the/root")));
    }

    #[test]
    fn two_entries_with_one_name_are_refused() {
        let entries = [files("md", ".", each_file), files("md", ".", each_file)];
        assert_matches!(
            "the registry of two checks named md",
            Registry::new(&entries),
            Err(RegistryError::Duplicate("md"))
        );
    }

    #[test]
    fn a_scope_that_does_not_compile_is_refused_with_its_check() {
        // Look-ahead, which the hook runner reads and the engine does not.
        let entries = [files("ahead", "^(?!x)", each_file)];
        let err = assert_err!("the registry of a bad scope", Registry::new(&entries));
        assert_matches!(
            "the error of a bad scope",
            &err,
            RegistryError::Scope { check: "ahead", .. }
        );
    }

    #[test]
    fn picks_answers_for_a_named_check() {
        let entries = [files("md", r"\.md$", each_file)];
        let registry = assert_ok!("the registry", Registry::new(&entries));
        let asked = [("md", "a.md"), ("md", "a.rs"), ("other", "a.md")];
        assert_eq!(
            asked.map(|(name, path)| registry.picks(name, Path::new(path))),
            [true, false, false]
        );
    }

    #[test]
    fn rules_show_their_section_when_they_have_one() {
        assert_eq!(RULES.to_string(), "rules.md");
        let section = Rules {
            file: "a.md",
            section: Some("Rust"),
        };
        assert_eq!(section.to_string(), "a.md, \"Rust\"");
    }

    thread_local! {
        static BASES: RefCell<Vec<(&'static str, Option<String>)>> = const { RefCell::new(Vec::new()) };
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the signature of a Tree check"
    )]
    fn tree_seen(input: &Input<'_>, base: Option<&str>) -> Result<Vec<Refusal>, CouldNotRun> {
        let reports = input
            .options
            .get("reports")
            .map(|v| v.to_string_lossy().into_owned());
        BASES.with_borrow_mut(|seen| seen.push(("tree", base.map(str::to_owned).or(reports))));
        Ok(Vec::new())
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the signature of a Branch check"
    )]
    fn branch_seen(_: &Input<'_>, base: &str) -> Result<Vec<Refusal>, CouldNotRun> {
        BASES.with_borrow_mut(|seen| seen.push(("branch", Some(base.to_owned()))));
        Ok(Vec::new())
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the signature of a Branch check"
    )]
    fn branch_seen_second(_: &Input<'_>, base: &str) -> Result<Vec<Refusal>, CouldNotRun> {
        BASES.with_borrow_mut(|seen| seen.push(("branch-two", Some(base.to_owned()))));
        Ok(Vec::new())
    }

    /// A Branch check that cannot run.
    fn branch_broken(_: &Input<'_>, _: &str) -> Result<Vec<Refusal>, CouldNotRun> {
        Err(CouldNotRun::from(std::io::Error::other("broken")))
    }

    /// A Branch check that refuses one thing.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the signature of a Branch check"
    )]
    fn branch_refuses(_: &Input<'_>, _: &str) -> Result<Vec<Refusal>, CouldNotRun> {
        Ok(vec![Refusal::new(
            crate::refusal::Place::Nowhere,
            "bad.",
            "Fix it.",
        )])
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the signature of a Message check"
    )]
    fn message_seen(_: &Input<'_>, message: &Path) -> Result<Vec<Refusal>, CouldNotRun> {
        let file = message.to_string_lossy().into_owned();
        BASES.with_borrow_mut(|seen| seen.push(("message", Some(file))));
        Ok(Vec::new())
    }

    const KINDS: [Entry; 3] = [
        crate::testing::with_kind(
            "tree",
            "a tree check",
            Kind::Tree {
                hook: Hook::Out("slow"),
                check: tree_seen,
            },
        ),
        crate::testing::with_kind(
            "branch",
            "a branch check",
            Kind::Branch { check: branch_seen },
        ),
        crate::testing::with_kind(
            "msg",
            "a message check",
            Kind::Message {
                check: message_seen,
            },
        ),
    ];

    /// What each check of `KINDS` got in a run of `selection`.
    #[track_caller]
    fn seen(selection: Selection<'_>, options: &Options) -> Vec<(&'static str, Option<String>)> {
        BASES.take();
        let registry = assert_ok!("the registry", Registry::new(&KINDS));
        let input = Input {
            root: Path::new("/nonexistent"),
            runner: &System,
            options,
        };
        assert_ok!("the run", registry.run(&input, selection));
        BASES.take()
    }

    #[test]
    fn a_run_of_all_runs_tree_checks_and_branch_checks_only_with_a_base() {
        // No Files check, so no listing: the root needs no git.
        assert_eq!(
            seen(Selection::All { base: None }, &NO_OPTIONS),
            [("tree", None)]
        );
        assert_eq!(
            seen(
                Selection::All {
                    base: Some("origin/master")
                },
                &NO_OPTIONS
            ),
            [
                ("tree", Some("origin/master".to_owned())),
                ("branch", Some("origin/master".to_owned()))
            ]
        );
    }

    /// The report of `entries` run `BranchOnly` against `HEAD^1`, at a
    /// root with no git: a Branch-only run lists nothing.
    #[track_caller]
    fn branch_only(entries: &[Entry]) -> Report {
        let registry = assert_ok!("the registry", Registry::new(entries));
        assert_ok!(
            "the branch-only run",
            registry.run(
                &input(Path::new("/nonexistent")),
                Selection::BranchOnly {
                    base: Some("HEAD^1")
                }
            )
        )
    }

    #[test]
    fn a_branch_only_run_runs_only_the_branch_checks_in_registry_order() {
        // The Files entry would list the root, which has no git, and the
        // Tree and Message entries record if they ran: only the two
        // Branch checks record, in registry order.
        BASES.take();
        let entries = [
            files("md", ".", each_file),
            crate::testing::with_kind(
                "tree",
                "a tree check",
                Kind::Tree {
                    hook: Hook::Out("slow"),
                    check: tree_seen,
                },
            ),
            crate::testing::with_kind(
                "first",
                "a branch check",
                Kind::Branch { check: branch_seen },
            ),
            crate::testing::with_kind(
                "second",
                "a branch check",
                Kind::Branch {
                    check: branch_seen_second,
                },
            ),
            crate::testing::with_kind(
                "msg",
                "a message check",
                Kind::Message {
                    check: message_seen,
                },
            ),
        ];
        let report = branch_only(&entries);
        assert_eq!(
            BASES.take(),
            [
                ("branch", Some("HEAD^1".to_owned())),
                ("branch-two", Some("HEAD^1".to_owned()))
            ]
        );
        assert_eq!(
            report
                .checked()
                .iter()
                .map(|checked| checked.name)
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
    }

    #[test]
    fn a_branch_only_run_goes_on_after_a_check_cannot_run() {
        let entries = [
            crate::testing::with_kind(
                "broken",
                "a branch check",
                Kind::Branch {
                    check: branch_broken,
                },
            ),
            crate::testing::with_kind(
                "second",
                "a branch check",
                Kind::Branch {
                    check: branch_seen_second,
                },
            ),
        ];
        let report = branch_only(&entries);
        assert_matches!(
            "the outcome of the check that cannot run",
            &report.checked()[0].outcome,
            Outcome::CouldNotRun(_)
        );
        assert_matches!(
            "the outcome of the check after it",
            &report.checked()[1].outcome,
            Outcome::Passed
        );
    }

    #[test]
    fn a_branch_only_run_goes_on_after_a_check_refuses() {
        BASES.take();
        let entries = [
            crate::testing::with_kind(
                "refusing",
                "a branch check",
                Kind::Branch {
                    check: branch_refuses,
                },
            ),
            crate::testing::with_kind(
                "second",
                "a branch check",
                Kind::Branch {
                    check: branch_seen_second,
                },
            ),
        ];
        let report = branch_only(&entries);
        assert_matches!(
            "the outcome of the check that refuses",
            &report.checked()[0].outcome,
            Outcome::Refused(found) if found.len() == 1
        );
        assert_matches!(
            "the outcome of the check after it",
            &report.checked()[1].outcome,
            Outcome::Passed
        );
        assert_eq!(BASES.take(), [("branch-two", Some("HEAD^1".to_owned()))]);
    }

    #[test]
    fn a_branch_only_run_without_a_base_runs_nothing() {
        let registry = assert_ok!("the registry", Registry::new(&KINDS));
        let err = assert_err!(
            "a branch-only run with no base",
            registry.run(
                &input(Path::new("/nonexistent")),
                Selection::BranchOnly { base: None }
            )
        );
        assert_matches!(
            "the error of a branch-only run with no base",
            &err,
            NotRun::BranchOnly
        );
        assert_eq!(err.to_string(), "--branch-only needs a --base");
    }

    #[test]
    fn one_check_gets_its_base_message_and_options() {
        let one = |name, given| Selection::One { name, given };
        let base = Given {
            base: Some("HEAD^1"),
            ..Given::default()
        };
        assert_eq!(
            seen(one("branch", base), &NO_OPTIONS),
            [("branch", Some("HEAD^1".to_owned()))]
        );
        let message = Given {
            message: Some(Path::new(".git/COMMIT_EDITMSG")),
            ..Given::default()
        };
        assert_eq!(
            seen(one("msg", message), &NO_OPTIONS),
            [("message", Some(".git/COMMIT_EDITMSG".to_owned()))]
        );
        let reports = Options::new().with("reports", "/nix/store/r");
        assert_eq!(
            seen(one("tree", Given::default()), &reports),
            [("tree", Some("/nix/store/r".to_owned()))]
        );
    }

    #[test]
    fn a_branch_or_message_check_without_its_input_runs_nothing() {
        let registry = assert_ok!("the registry", Registry::new(&KINDS));
        let input = input(Path::new("/nonexistent"));
        let one = |name| Selection::One {
            name,
            given: Given::default(),
        };
        assert_matches!(
            "a branch check with no base",
            registry.run(&input, one("branch")),
            Err(NotRun::NoBase("branch"))
        );
        assert_matches!(
            "a message check with no file",
            registry.run(&input, one("msg")),
            Err(NotRun::NoMessage("msg"))
        );
    }

    #[test]
    fn a_tree_check_s_hook_scope_is_its_scope() {
        let entries = [crate::testing::with_kind(
            "fences",
            "a tree check",
            Kind::Tree {
                hook: Hook::On(takes("^haskell/")),
                check: tree_seen,
            },
        )];
        let registry = assert_ok!("the registry", Registry::new(&entries));
        let asked = ["haskell/A.hs", "crates/a.rs"];
        assert_eq!(
            asked.map(|path| registry.picks("fences", Path::new(path))),
            [true, false]
        );
        let out = assert_ok!("the registry", Registry::new(&KINDS));
        assert_eq!(
            [out.picks("tree", Path::new("haskell/A.hs"))],
            [false],
            "a tree check out of the hook takes no file"
        );
    }

    #[test]
    fn same_compares_whole_texts() {
        assert_eq!(
            [
                same("base", "base"),
                same("base", "bases"),
                same("base", "bise"),
                same("", "")
            ],
            [true, false, false, true]
        );
    }

    const fn with_options(options: &'static [Opt]) -> Entry {
        let mut entry = crate::testing::with_kind(
            "tree",
            "a tree check",
            Kind::Tree {
                hook: Hook::Out("slow"),
                check: tree_seen,
            },
        );
        entry.options = options;
        entry
    }

    const fn opt(name: &'static str) -> Opt {
        Opt {
            name,
            value: "V",
            help: "an option",
        }
    }

    #[test]
    fn options_that_clash_with_nothing_pass() {
        const CLEAN: &[Opt] = &[opt("reports"), opt("since")];
        assert_options(&[with_options(CLEAN)]);
    }

    #[test]
    #[should_panic(
        expected = "check `tree`: its option --base is already an option of `check` itself. Rename the option."
    )]
    fn an_option_of_check_itself_stops_the_build() {
        const CLASH: &[Opt] = &[opt("reports"), opt("base")];
        assert_options(&[with_options(CLASH)]);
    }

    #[test]
    #[should_panic(
        expected = "check `tree`: its option --branch-only is already an option of `check` itself. Rename the option."
    )]
    fn a_branch_only_option_stops_the_build() {
        const CLASH: &[Opt] = &[opt("reports"), opt("branch-only")];
        assert_options(&[with_options(CLASH)]);
    }

    #[test]
    #[should_panic(expected = "check `tree`: it declares the option --reports twice. Remove one.")]
    fn an_option_declared_twice_stops_the_build() {
        const TWICE: &[Opt] = &[opt("reports"), opt("reports")];
        assert_options(&[with_options(TWICE)]);
    }
}
