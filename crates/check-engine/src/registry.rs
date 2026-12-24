//! The registry: one entry per check, and running them.
//!
//! An entry's kind decides what the check gets and where it runs, so no
//! entry can ask for an input that is missing where it runs. A Files check
//! gets the files in its scope: in a commit hook the staged ones, else all
//! the files git lists.

use std::fmt;
use std::path::{Path, PathBuf};

use regex::Regex;
use thiserror::Error;

use crate::files;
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
    /// over the files git lists. Either way only the files in its scope.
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

    /// Run the checks that `selection` picks. A check that refuses does not
    /// stop the others. A name that is no check's runs nothing.
    #[must_use]
    pub fn run(&self, input: &Input<'_>, selection: Selection<'_>) -> Report {
        let picked: Vec<usize> = match selection {
            Selection::All => (0..self.entries.len()).collect(),
            Selection::One { name, .. } => self.position(name).into_iter().collect(),
        };
        let given = match selection {
            Selection::One { files, .. } if !files.is_empty() => Some(Ok(files.to_vec())),
            _ => None,
        };
        let listed = given.unwrap_or_else(|| files::list(input.root));
        let checked = picked
            .into_iter()
            .map(|index| {
                let entry = &self.entries[index];
                let Kind::Files { check, .. } = entry.kind;
                let outcome = match &listed {
                    Ok(all) => {
                        let mine: Vec<PathBuf> = all
                            .iter()
                            .filter(|path| self.matchers[index].picks(path))
                            .cloned()
                            .collect();
                        Outcome::of(check(input, &mine))
                    }
                    Err(err) => Outcome::CouldNotRun(CouldNotRun::from(err.clone())),
                };
                Checked {
                    name: entry.name,
                    rules: entry.rules,
                    outcome,
                }
            })
            .collect();
        Report::new(checked)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use test_assert::{assert_err, assert_matches, assert_ok, assert_one};

    use super::*;
    use crate::refusal::Place;
    use crate::runner::System;

    const RULES: Rules = Rules {
        file: "rules.md",
        section: None,
    };

    /// A Files check that refuses each file it gets.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the signature of a Files check"
    )]
    fn each_file(_: &Input<'_>, files: &[PathBuf]) -> Result<Vec<Refusal>, CouldNotRun> {
        Ok(files
            .iter()
            .map(|path| Refusal::new(Place::File(path.clone()), "got", "fix"))
            .collect())
    }

    /// A Files check that cannot run.
    fn broken(_: &Input<'_>, _: &[PathBuf]) -> Result<Vec<Refusal>, CouldNotRun> {
        Err(CouldNotRun::from(std::io::Error::other("broken")))
    }

    const fn files(name: &'static str, takes: &'static str, check: FilesCheck) -> Entry {
        Entry {
            name,
            description: "a check",
            rules: RULES,
            kind: Kind::Files {
                scope: Scope {
                    takes,
                    leaves_out: None,
                },
                check,
            },
        }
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
        assert!(matcher.picks(Path::new("docs/a.md")));
        assert!(!matcher.picks(Path::new("docs/snippets/a.md")));
        assert!(!matcher.picks(Path::new("docs/a.rs")));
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
        assert!(open.picks(Path::new("docs/snippets/a.md")));
    }

    #[test]
    fn given_files_are_narrowed_to_the_scope() {
        let entries = [files("md", r"\.md$", each_file)];
        let registry = assert_ok!("the registry", Registry::new(&entries));
        let given = [PathBuf::from("a.md"), PathBuf::from("b.rs")];
        let report = registry.run(
            &input(Path::new("/nonexistent")),
            Selection::One {
                name: "md",
                files: &given,
            },
        );
        assert_eq!(refused(&report), [("md", vec!["a.md".to_owned()])]);
    }

    #[test]
    fn a_run_of_all_goes_on_after_a_check_cannot_run() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.md", "b.rs"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let out = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        test_assert::assert_exit(&test_assert::hint!("git init"), 0, &out);
        let entries = [
            files("broken", ".", broken),
            files("md", r"\.md$", each_file),
            files("rs", r"\.rs$", each_file),
        ];
        let registry = assert_ok!("the registry", Registry::new(&entries));
        let report = registry.run(&input(dir.path()), Selection::All);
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
    fn a_listing_that_fails_stops_every_check_from_running() {
        let dir = tempfile::tempdir().unwrap();
        let entries = [files("md", r"\.md$", each_file)];
        let registry = assert_ok!("the registry", Registry::new(&entries));
        let report = registry.run(&input(dir.path()), Selection::All);
        let only = assert_one!("the checks run outside a repository", report.checked());
        assert_matches!(
            "the outcome outside a repository",
            &only.outcome,
            Outcome::CouldNotRun(why) if why.to_string().contains("could not list")
        );
    }

    #[test]
    fn one_check_runs_alone() {
        let entries = [
            files("broken", ".", broken),
            files("md", r"\.md$", each_file),
        ];
        let registry = assert_ok!("the registry", Registry::new(&entries));
        let given = [PathBuf::from("a.md")];
        let report = registry.run(
            &input(Path::new("/nonexistent")),
            Selection::One {
                name: "md",
                files: &given,
            },
        );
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
        let registry = assert_ok!("the registry", Registry::new(&entries));
        let given = [PathBuf::from("x")];
        let report = registry.run(
            &input(Path::new("/the/root")),
            Selection::One {
                name: "rec",
                files: &given,
            },
        );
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
        assert!(registry.picks("md", Path::new("a.md")));
        assert!(!registry.picks("md", Path::new("a.rs")));
        assert!(!registry.picks("other", Path::new("a.md")));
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
