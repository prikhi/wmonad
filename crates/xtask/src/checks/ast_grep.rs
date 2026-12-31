//! `ast-grep-call-stack`, `ast-grep-fake-wm` and
//! `ast-grep-smithay-boundary`: ast-grep with a rule that holds a line of
//! `docs/agents/testing.md`, "Rules", or a decision of ADR 0043.
//!
//! `checks/ast-grep-call-stack.yaml` finds a Haskell function of the
//! tests that can fail an assertion but has no `HasCallStack`,
//! `checks/ast-grep-fake-wm.yaml` a compositor test that writes the WM it
//! starts by hand, and `checks/ast-grep-smithay-boundary.yaml` a path into
//! Smithay's protocol code outside the protocols' adapters. Each check
//! runs ast-grep with its rule on the files in its scope, as
//! [`outside::run`] does.

use std::path::PathBuf;

use check_engine::Input;

use super::outside::{self, Found, Tool, ToolError};

/// The rule of `ast-grep-call-stack`, from the root.
const CALL_STACK: &str = "checks/ast-grep-call-stack.yaml";
/// The rule of `ast-grep-fake-wm`, from the root.
const FAKE_WM: &str = "checks/ast-grep-fake-wm.yaml";
/// The rule of `ast-grep-smithay-boundary`, from the root.
const SMITHAY_BOUNDARY: &str = "checks/ast-grep-smithay-boundary.yaml";

/// ast-grep's `scan`, given one rule file with `--rule`. ast-grep exits 1
/// when a rule of severity error matches, 6 when it cannot read the rule
/// and 8 when it cannot parse it. A file it cannot read it reports on
/// stderr, and still exits 0, so that run is not clean.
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
    clean: |ran| ran.code == Some(0) && ran.stderr.trim().is_empty(),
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

/// `ast-grep-smithay-boundary` over `paths`, from the root.
///
/// # Errors
///
/// As [`outside::run`].
pub(crate) fn smithay_boundary(
    input: &Input<'_>,
    paths: &[PathBuf],
) -> Result<Vec<Found>, ToolError> {
    outside::run(input, paths, &AST_GREP, SMITHAY_BOUNDARY)
}

#[cfg(test)]
mod tests {
    use check_engine::{Detail, Place, Program, Ran, Refusal};
    use check_engine_test_support::Scripted;
    use test_assert::{assert_err, assert_matches, assert_ok};

    use super::*;
    use crate::checks::outside::test_input;

    const FOUND: &str = "haskell/wmonad/test/ATest.hs:3:1: error[call-stack]: helper can fail an assertion, but its signature has no HasCallStack, so a failure names this line, not the test's.\n = Add HasCallStack to its signature (docs/agents/testing.md, \"Rules\").\n";

    fn sources() -> Vec<PathBuf> {
        vec![
            PathBuf::from("haskell/wmonad/test/ATest.hs"),
            PathBuf::from("haskell/wmonad/test/BTest.hs"),
        ]
    }

    #[test]
    fn each_check_runs_ast_grep_with_its_rule_on_its_files_at_the_root() {
        type Check = fn(&Input<'_>, &[PathBuf]) -> Result<Vec<Found>, ToolError>;
        let checks: [(Check, &str); 3] = [
            (call_stack, CALL_STACK),
            (fake_wm, FAKE_WM),
            (smithay_boundary, SMITHAY_BOUNDARY),
        ];
        for (check, rule) in checks {
            let runner = Scripted::new().exits(0, "");
            assert_eq!(
                assert_ok!("a clean run", check(&test_input(&runner), &sources())),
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
            call_stack(&test_input(&runner), &sources())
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
            call_stack(&test_input(&runner), &sources())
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
            call_stack(&test_input(&runner), &sources()),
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
                call_stack(&test_input(&runner), &sources()),
                Err(ToolError::Failed { code: c, .. }) if c == code
            );
        }
    }
}
