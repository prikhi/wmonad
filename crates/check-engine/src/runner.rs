//! Starting the outside programs that a check runs.
//!
//! A check never starts a program itself. It asks the [`Runner`] that the
//! engine hands it, so a test can hand it a scripted one instead.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::Command;

use thiserror::Error;

/// A program to run, with its arguments, in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// The program's name, found on `PATH`, or its path.
    pub name: OsString,
    /// Its arguments.
    pub args: Vec<OsString>,
    /// The folder it runs in.
    pub dir: PathBuf,
    /// Variables set in its environment, on top of the ones it inherits.
    pub env: Vec<(OsString, OsString)>,
}

impl Program {
    /// `name` with no arguments, run in `dir`.
    #[must_use]
    pub fn new(name: impl Into<OsString>, dir: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            args: Vec::new(),
            dir: dir.into(),
            env: Vec::new(),
        }
    }

    /// This program with `name` set to `value` in its environment.
    #[must_use]
    pub fn env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    /// This program with `args` added after the arguments it has.
    #[must_use]
    pub fn args<I, A>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = A>,
        A: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }
}

/// What a program did once it ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// Its exit code, or `None` when a signal ended it.
    pub code: Option<i32>,
    /// What it printed on stdout, with any bytes that are not UTF-8
    /// replaced.
    pub stdout: String,
    /// What it printed on stderr, the same way.
    pub stderr: String,
}

/// A program that could not start.
#[derive(Debug, Error)]
#[error("could not start {name}: {source}", name = .name.to_string_lossy())]
pub struct RunError {
    /// The program's name.
    pub name: OsString,
    /// Why it could not start.
    pub source: io::Error,
}

/// Runs programs for the checks. A check may run several programs at once,
/// from several threads.
pub trait Runner: std::fmt::Debug + Sync {
    /// Run `program` to its end and return what it did.
    ///
    /// # Errors
    ///
    /// Fails when the program cannot start.
    fn run(&self, program: &Program) -> Result<Ran, RunError>;
}

/// The runner that starts real programs.
#[derive(Debug, Clone, Copy, Default)]
pub struct System;

impl Runner for System {
    fn run(&self, program: &Program) -> Result<Ran, RunError> {
        let out = Command::new(&program.name)
            .args(&program.args)
            .envs(program.env.iter().map(|(name, value)| (name, value)))
            .current_dir(&program.dir)
            .output()
            .map_err(|source| RunError {
                name: program.name.clone(),
                source,
            })?;
        Ok(Ran {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_err, assert_ok, assert_starts_with};

    use super::*;

    #[test]
    fn the_system_runner_gives_the_code_and_both_outputs() {
        let dir = tempfile::tempdir().unwrap();
        let program = Program::new("sh", dir.path())
            .args(["-c", "pwd; echo \"$CHECK_ENV\" >&2; exit 3"])
            .env("CHECK_ENV", "err");
        let ran = assert_ok!("the run of a script", System.run(&program));
        assert_eq!(ran.code, Some(3));
        assert_eq!(ran.stderr, "err\n");
        // The script ran in the folder it was given.
        let here = dir.path().canonicalize().unwrap();
        assert_eq!(ran.stdout, format!("{}\n", here.display()));
    }

    #[test]
    fn a_program_that_cannot_start_names_itself() {
        let err = assert_err!(
            "the run of a program that is not there",
            System.run(&Program::new("/nonexistent/program", "."))
        );
        assert_eq!(err.source.kind(), io::ErrorKind::NotFound);
        assert_starts_with!(
            "the reason a missing program gives",
            "could not start /nonexistent/program: ",
            &err.to_string()
        );
    }

    #[test]
    fn args_are_added_in_order() {
        let program = Program::new("p", "d").args(["a"]).args(["b", "c"]);
        assert_eq!(program.args, ["a", "b", "c"]);
    }
}
