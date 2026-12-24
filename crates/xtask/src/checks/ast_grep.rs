//! `ast-grep-call-stack` and `ast-grep-fake-wm`: ast-grep with a rule
//! that holds a line of `docs/agents/testing.md`, "Rules".
//!
//! `checks/ast-grep-call-stack.yaml` finds a Haskell function of the
//! tests that can fail an assertion but has no `HasCallStack`, and
//! `checks/ast-grep-fake-wm.yaml` a compositor test that writes the WM it
//! starts by hand. Each check runs ast-grep with its rule on the files in
//! its scope, as [`outside::run`] does.

use std::path::PathBuf;

use check_engine::{Input, Ran};

use super::outside::{self, Found, Reading, Tool, ToolError};

/// The rule of `ast-grep-call-stack`, from the root.
const CALL_STACK: &str = "checks/ast-grep-call-stack.yaml";
/// The rule of `ast-grep-fake-wm`, from the root.
const FAKE_WM: &str = "checks/ast-grep-fake-wm.yaml";

/// ast-grep's `scan`, given one rule file with `--rule`.
const AST_GREP: Tool = Tool {
    name: "ast-grep",
    finds: "matches",
    fix: "Follow the note under each match.",
    args: |rule| {
        [
            "scan",
            "--rule",
            rule,
            "--report-style",
            "medium",
            "--color",
            "never",
        ]
        .map(str::to_owned)
        .to_vec()
    },
    read,
};

/// `ast-grep-call-stack` over `paths`, from the root.
///
/// # Errors
///
/// As [`outside::run`].
pub(crate) fn call_stack(input: &Input<'_>, paths: &[PathBuf]) -> Result<Vec<Found>, ToolError> {
    outside::run(input, paths, &AST_GREP, CALL_STACK)
}

/// `ast-grep-fake-wm` over `paths`, from the root.
///
/// # Errors
///
/// As [`outside::run`].
pub(crate) fn fake_wm(input: &Input<'_>, paths: &[PathBuf]) -> Result<Vec<Found>, ToolError> {
    outside::run(input, paths, &AST_GREP, FAKE_WM)
}

/// What a run of ast-grep says. ast-grep exits 1 when a rule of severity
/// error matches, 6 when it cannot read the rule and 8 when it cannot
/// parse it. A file it cannot read it reports on stderr, and still exits
/// 0, so that run is a failure too.
fn read(ran: &Ran) -> Reading {
    match ran.code {
        Some(0) if ran.stderr.trim().is_empty() => Reading::Clean,
        Some(1) if !ran.stdout.trim().is_empty() => Reading::Found,
        _ => Reading::Failed,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use check_engine::{Detail, Place, Program, Refusal};
    use check_engine_test_support::Scripted;
    use test_assert::{assert_err, assert_matches, assert_ok};

    use super::*;

    const FOUND: &str = "haskell/wmonad/test/ATest.hs:3:1: error[call-stack]: helper can fail an assertion, but its signature has no HasCallStack, so a failure names this line, not the test's.\n = Add HasCallStack to its signature (docs/agents/testing.md, \"Rules\").\n";

    fn input(runner: &Scripted) -> Input<'_> {
        check_engine_test_support::input(Path::new("/the/root"), runner)
    }

    fn sources() -> Vec<PathBuf> {
        vec![
            PathBuf::from("haskell/wmonad/test/ATest.hs"),
            PathBuf::from("haskell/wmonad/test/BTest.hs"),
        ]
    }

    #[test]
    fn each_check_runs_ast_grep_with_its_rule_on_its_files_at_the_root() {
        type Check = fn(&Input<'_>, &[PathBuf]) -> Result<Vec<Found>, ToolError>;
        let checks: [(Check, &str); 2] = [(call_stack, CALL_STACK), (fake_wm, FAKE_WM)];
        for (check, rule) in checks {
            let runner = Scripted::new().exits(0, "");
            assert_eq!(
                assert_ok!("a clean run", check(&input(&runner), &sources())),
                []
            );
            assert_eq!(
                runner.calls(),
                [Program::new("ast-grep", "/the/root")
                    .args([
                        "scan",
                        "--rule",
                        rule,
                        "--report-style",
                        "medium",
                        "--color",
                        "never",
                    ])
                    .args(sources())]
            );
        }
    }

    #[test]
    fn matches_are_refused_with_what_ast_grep_printed() {
        let runner = Scripted::new().ran(Ran {
            code: Some(1),
            stdout: FOUND.to_owned(),
            stderr: "Error: 1 error(s) found in code.\n".to_owned(),
        });
        let found = assert_ok!(
            "a run with a match",
            call_stack(&input(&runner), &sources())
        );
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            Refusal::new(
                Place::Nowhere,
                "ast-grep with checks/ast-grep-call-stack.yaml finds matches.",
                "Follow the note under each match."
            )
            .with(Detail::ToolOutput(FOUND.to_owned()))
        );
    }

    #[test]
    fn a_file_it_could_not_read_could_not_run() {
        let runner = Scripted::new().ran(Ran {
            code: Some(0),
            stdout: String::new(),
            stderr: "ERROR: haskell/wmonad/test/ATest.hs: No such file or directory (os error 2)\n"
                .to_owned(),
        });
        let err = assert_err!(
            "a run on a missing file",
            call_stack(&input(&runner), &sources())
        );
        assert_matches!(
            "the error of a run on a missing file",
            err,
            ToolError::Failed { tool: "ast-grep", code: Some(0), stderr } if stderr == "ERROR: haskell/wmonad/test/ATest.hs: No such file or directory (os error 2)"
        );
    }

    #[test]
    fn a_failure_with_nothing_on_stdout_could_not_run() {
        let runner = Scripted::new().ran(Ran {
            code: Some(1),
            stdout: String::new(),
            stderr: "Error: Cannot parse rule\n".to_owned(),
        });
        assert_matches!(
            "the error of a run with a rule it cannot parse",
            call_stack(&input(&runner), &sources()),
            Err(ToolError::Failed { code: Some(1), .. })
        );
    }

    #[test]
    fn another_exit_code_or_a_signal_could_not_run() {
        for code in [Some(6), Some(8), None] {
            let runner = Scripted::new().ran(Ran {
                code,
                stdout: FOUND.to_owned(),
                stderr: String::new(),
            });
            assert_matches!(
                "the error of a run that ended oddly",
                call_stack(&input(&runner), &sources()),
                Err(ToolError::Failed { code: c, .. }) if c == code
            );
        }
    }
}
