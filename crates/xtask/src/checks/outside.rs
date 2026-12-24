//! What the checks that run an outside tool share (ADR 0037, "Outside
//! tools"): each runs the tool with one settings file on the files in its
//! scope, through the runner the engine hands it. What the tool prints
//! when it finds something becomes the refusal, as the tool printed it.
//!
//! A tool module says how to call its tool and how to read the run, in a
//! [`Tool`], and keeps its own tests of both.

use std::path::PathBuf;

use check_engine::{Detail, Input, Place, Program, Ran, Refusal, RunError};
use thiserror::Error;

/// An outside tool, and how a check reads its run.
#[derive(Debug)]
pub(crate) struct Tool {
    /// The program's name, found on `PATH`.
    pub(crate) name: &'static str,
    /// What the tool calls what it finds, in the plural, such as `hints`.
    pub(crate) finds: &'static str,
    /// What to do about what it found, the refusal's last line.
    pub(crate) fix: &'static str,
    /// The arguments before the files, given the settings file.
    pub(crate) args: fn(&'static str) -> Vec<String>,
    /// Whether a run found nothing. A run that is not clean found
    /// something when it exits 1 with something on stdout, and else could
    /// not check the files.
    pub(crate) clean: fn(&Ran) -> bool,
}

/// What a run of a tool says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// It found nothing.
    Clean,
    /// It found something and printed it on stdout.
    Found,
    /// It could not check the files.
    Failed,
}

/// What a tool found with one settings file, as it printed it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Found {
    /// The tool that found it.
    pub(crate) tool: &'static str,
    /// What the tool calls what it finds.
    pub(crate) finds: &'static str,
    /// What to do about it.
    pub(crate) fix: &'static str,
    /// The settings file, from the root.
    pub(crate) settings: &'static str,
    /// What the tool printed on stdout.
    pub(crate) output: String,
}

impl From<Found> for Refusal {
    fn from(found: Found) -> Self {
        Self::new(
            Place::Nowhere,
            format!(
                "{} with {} finds {}.",
                found.tool, found.settings, found.finds
            ),
            found.fix,
        )
        .with(Detail::ToolOutput(found.output))
    }
}

/// Why a tool could not check the files.
#[derive(Debug, Error)]
pub(crate) enum ToolError {
    /// The tool could not start.
    #[error(transparent)]
    Start(#[from] RunError),
    /// The run did not say whether the files pass: see [`Reading::Failed`].
    #[error("{tool} failed with exit code {code:?}: {stderr}")]
    Failed {
        /// The tool.
        tool: &'static str,
        /// Its exit code, or `None` when a signal ended it.
        code: Option<i32>,
        /// What it printed on stderr, trimmed.
        stderr: String,
    },
}

/// `tool` with `settings` over `paths`, from the root.
///
/// # Errors
///
/// Fails when the tool cannot start, or its run reads as
/// [`Reading::Failed`].
pub(crate) fn run(
    input: &Input<'_>,
    paths: &[PathBuf],
    tool: &Tool,
    settings: &'static str,
) -> Result<Vec<Found>, ToolError> {
    // With no file, a tool would check the whole folder it runs in.
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let program = Program::new(tool.name, input.root)
        .args((tool.args)(settings))
        .args(paths);
    let ran = input.runner.run(&program)?;
    match read(tool, &ran) {
        Reading::Clean => Ok(Vec::new()),
        Reading::Found => Ok(vec![Found {
            tool: tool.name,
            finds: tool.finds,
            fix: tool.fix,
            settings,
            output: ran.stdout,
        }]),
        Reading::Failed => Err(ToolError::Failed {
            tool: tool.name,
            code: ran.code,
            stderr: ran.stderr.trim().to_owned(),
        }),
    }
}

/// What a run of `tool` says.
fn read(tool: &Tool, ran: &Ran) -> Reading {
    if (tool.clean)(ran) {
        Reading::Clean
    } else if ran.code == Some(1) && !ran.stdout.trim().is_empty() {
        Reading::Found
    } else {
        Reading::Failed
    }
}

/// The input of an outside tool's test: the root `/the/root`, where the
/// tool is asked to run, and `runner`.
#[cfg(test)]
pub(crate) fn test_input(runner: &check_engine_test_support::Scripted) -> Input<'_> {
    check_engine_test_support::input(std::path::Path::new("/the/root"), runner)
}

#[cfg(test)]
mod tests {
    use check_engine_test_support::Scripted;
    use test_assert::{assert_err, assert_matches, assert_ok};

    use super::*;

    /// A tool whose clean run exits 0.
    const TOOL: Tool = Tool {
        name: "lint",
        finds: "lints",
        fix: "Fix each lint.",
        args: |settings| vec![format!("--settings={settings}")],
        clean: |ran| ran.code == Some(0),
    };

    fn sources() -> Vec<PathBuf> {
        vec![PathBuf::from("a.hs"), PathBuf::from("b.hs")]
    }

    #[test]
    fn runs_the_tool_at_the_root_with_its_arguments_then_the_files() {
        let runner = Scripted::new().exits(0, "");
        assert_eq!(
            assert_ok!(
                "a clean run",
                run(&test_input(&runner), &sources(), &TOOL, "lint.yaml")
            ),
            []
        );
        assert_eq!(
            runner.calls(),
            [Program::new("lint", "/the/root")
                .args(["--settings=lint.yaml"])
                .args(sources())]
        );
    }

    #[test]
    fn a_finding_is_refused_with_what_the_tool_printed() {
        let runner = Scripted::new().exits(1, "a.hs:1: a lint\n");
        let found = assert_ok!(
            "a run with a finding",
            run(&test_input(&runner), &sources(), &TOOL, "lint.yaml")
        );
        assert_eq!(
            found,
            [Found {
                tool: "lint",
                finds: "lints",
                fix: "Fix each lint.",
                settings: "lint.yaml",
                output: "a.hs:1: a lint\n".to_owned()
            }]
        );
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            Refusal::new(
                Place::Nowhere,
                "lint with lint.yaml finds lints.",
                "Fix each lint."
            )
            .with(Detail::ToolOutput("a.hs:1: a lint\n".to_owned()))
        );
    }

    #[test]
    fn no_files_runs_no_tool() {
        let runner = Scripted::new();
        assert_eq!(
            assert_ok!(
                "a run on no files",
                run(&test_input(&runner), &[], &TOOL, "lint.yaml")
            ),
            []
        );
        assert_eq!(runner.calls(), []);
    }

    #[test]
    fn a_failed_reading_is_an_error_with_the_trimmed_stderr() {
        let runner = Scripted::new().ran(Ran {
            code: Some(2),
            stdout: String::new(),
            stderr: "no settings file\n".to_owned(),
        });
        let err = assert_err!(
            "a run that failed",
            run(&test_input(&runner), &sources(), &TOOL, "lint.yaml")
        );
        assert_eq!(
            err.to_string(),
            "lint failed with exit code Some(2): no settings file"
        );
    }

    #[test]
    fn a_tool_that_cannot_start_is_an_error() {
        let runner = Scripted::new().cannot_start();
        assert_matches!(
            "the error of a missing tool",
            run(&test_input(&runner), &sources(), &TOOL, "lint.yaml"),
            Err(ToolError::Start(_))
        );
    }
}
