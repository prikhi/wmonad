//! The registry: one entry per check, and running them.
//!
//! An entry's kind decides what the check gets and where it runs, so no
//! entry can ask for an input that is missing where it runs. A Files check
//! gets the files in its scope: in a commit hook the staged ones, else all
//! the files git lists.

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
    /// What it gets and where it runs.
    pub kind: Kind,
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
    /// A check over the files in its scope, one file at a time or all
    /// together.
    Files {
        /// Its files.
        scope: Scope,
        /// The check itself.
        check: FilesCheck,
    },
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

/// What every check gets: the root it reads its files from, and the
/// runner it starts outside programs with.
#[derive(Debug, Clone, Copy)]
pub struct Input<'a> {
    /// The repository root.
    pub root: &'a Path,
    /// The runner for outside programs.
    pub runner: &'a dyn Runner,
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
    /// Git could not list the files.
    #[error(transparent)]
    List(#[from] ListError),
}

/// A Files check's scope, compiled.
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

/// Which checks a run runs.
#[derive(Debug, Clone, Copy)]
pub enum Selection<'a> {
    /// Every check, in registry order, over the files git lists.
    All,
    /// The check named `name` alone, over the files given, or, with none,
    /// over the files git lists. Either way only the files in its scope. A
    /// given path may start with `./`.
    One {
        /// The check's name.
        name: &'a str,
        /// The files, as paths from the root.
        files: &'a [PathBuf],
    },
}

/// The checks of one repository, ready to run.
#[derive(Debug)]
pub struct Registry<'a> {
    entries: &'a [Entry],
    matchers: Vec<Matcher>,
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
            let Kind::Files { scope, .. } = entry.kind;
            matchers.push(Matcher::new(entry.name, scope)?);
        }
        Ok(Self { entries, matchers })
    }

    /// The entries, in order.
    #[must_use]
    pub const fn entries(&self) -> &'a [Entry] {
        self.entries
    }

    /// Whether `path` is in the scope of the check named `name`. A name
    /// that is no check's takes nothing.
    #[must_use]
    pub fn picks(&self, name: &str, path: &Path) -> bool {
        self.position(name)
            .is_some_and(|index| self.matchers[index].picks(path))
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.name == name)
    }

    /// Run the checks that `selection` picks. A check that refuses, or
    /// cannot run, does not stop the others.
    ///
    /// # Errors
    ///
    /// Fails, running nothing, when the selection names no check, or git
    /// cannot list the files.
    pub fn run(&self, input: &Input<'_>, selection: Selection<'_>) -> Result<Report, NotRun> {
        let (picked, all) = match selection {
            Selection::All => ((0..self.entries.len()).collect(), files::list(input.root)?),
            Selection::One { name, files } => {
                let index = self
                    .position(name)
                    .ok_or_else(|| NotRun::NoSuchCheck(name.to_owned()))?;
                let all = if files.is_empty() {
                    files::list(input.root)?
                } else {
                    files.iter().map(PathBuf::as_path).map(from_root).collect()
                };
                (vec![index], all)
            }
        };
        let checked = picked
            .into_iter()
            .map(|index: usize| {
                let entry = &self.entries[index];
                let Kind::Files { check, .. } = entry.kind;
                let mine: Vec<PathBuf> = all
                    .iter()
                    .filter(|path| self.matchers[index].picks(path))
                    .cloned()
                    .collect();
                Checked {
                    name: entry.name,
                    rules: entry.rules,
                    outcome: Outcome::of(check(input, &mine)),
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
    use crate::testing::{RULES, each_file, entry, takes};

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
                    files: &given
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

    fn input(root: &Path) -> Input<'_> {
        Input {
            root,
            runner: &System,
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
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.md", "b.rs"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let out = files::git(dir.path())
            .args(["init", "-q"])
            .output()
            .unwrap();
        test_assert::assert_exit(&test_assert::hint!("git init"), 0, &out);
        let entries = [
            files("broken", ".", broken),
            files("md", r"\.md$", each_file),
            files("rs", r"\.rs$", each_file),
        ];
        let registry = assert_ok!("the registry", Registry::new(&entries));
        let report = assert_ok!("the run", registry.run(&input(dir.path()), Selection::All));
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
            Selection::All,
            Selection::One {
                name: "md",
                files: &[],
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
                    files: &given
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
}
