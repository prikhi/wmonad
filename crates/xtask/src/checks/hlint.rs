//! `hlint-core` and `hlint-runtime`: hlint with the settings that fence a
//! sublibrary (`docs/agents/haskell.md`, "Design").
//!
//! `checks/hlint-core.yaml` keeps clocks and random sources out of the
//! pure core, and `checks/hlint-runtime.yaml` keeps the runtime's threads
//! in effectful. Each check runs hlint with its settings on the files in
//! its scope, as [`outside::run`] does.

use std::path::PathBuf;

use check_engine::{Input, Ran};

use super::outside::{self, Found, Reading, Tool, ToolError};

/// The settings of `hlint-core`, from the root.
const CORE: &str = "checks/hlint-core.yaml";
/// The settings of `hlint-runtime`, from the root.
const RUNTIME: &str = "checks/hlint-runtime.yaml";

/// hlint, given one settings file with `--hint`.
const HLINT: Tool = Tool {
    name: "hlint",
    finds: "hints",
    fix: "Follow each hint. Its note says where the rule is written.",
    args: |settings| vec![format!("--hint={settings}")],
    read,
};

/// `hlint-core` over `paths`, from the root.
///
/// # Errors
///
/// Fails when hlint cannot start, or fails without a finding.
pub(crate) fn core(input: &Input<'_>, paths: &[PathBuf]) -> Result<Vec<Found>, ToolError> {
    outside::run(input, paths, &HLINT, CORE)
}

/// `hlint-runtime` over `paths`, from the root.
///
/// # Errors
///
/// Fails when hlint cannot start, or fails without a finding.
pub(crate) fn runtime(input: &Input<'_>, paths: &[PathBuf]) -> Result<Vec<Found>, ToolError> {
    outside::run(input, paths, &HLINT, RUNTIME)
}

/// What a run of hlint says. hlint exits 1 both when it finds something
/// and when it cannot run. A finding goes to stdout, and a failure to run
/// goes to stderr with nothing on stdout.
fn read(ran: &Ran) -> Reading {
    match ran.code {
        Some(0) => Reading::Clean,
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

    const FOUND: &str = "haskell/wmonad/core/A.hs:3:5: Warning: Avoid restricted function\nFound:\n  getCurrentTime\n\n1 hint\n";

    fn input(runner: &Scripted) -> Input<'_> {
        check_engine_test_support::input(Path::new("/the/root"), runner)
    }

    fn sources() -> Vec<PathBuf> {
        vec![
            PathBuf::from("haskell/wmonad/core/A.hs"),
            PathBuf::from("haskell/wmonad/core/B.hs"),
        ]
    }

    #[test]
    fn each_check_runs_hlint_with_its_settings_on_its_files_at_the_root() {
        type Check = fn(&Input<'_>, &[PathBuf]) -> Result<Vec<Found>, ToolError>;
        let checks: [(Check, &str); 2] = [(core, CORE), (runtime, RUNTIME)];
        for (check, settings) in checks {
            let runner = Scripted::new().exits(0, "No hints\n");
            assert_eq!(
                assert_ok!("a clean run", check(&input(&runner), &sources())),
                []
            );
            assert_eq!(
                runner.calls(),
                [Program::new("hlint", "/the/root")
                    .args([format!("--hint={settings}")])
                    .args(sources())]
            );
        }
    }

    #[test]
    fn hints_are_refused_with_what_hlint_printed() {
        let runner = Scripted::new().exits(1, FOUND);
        let found = assert_ok!("a run with a hint", core(&input(&runner), &sources()));
        assert_eq!(
            Refusal::from(found.into_iter().next().unwrap()),
            Refusal::new(
                Place::Nowhere,
                "hlint with checks/hlint-core.yaml finds hints.",
                "Follow each hint. Its note says where the rule is written."
            )
            .with(Detail::ToolOutput(FOUND.to_owned()))
        );
    }

    #[test]
    fn a_failure_with_nothing_on_stdout_could_not_run() {
        let runner = Scripted::new().ran(Ran {
            code: Some(1),
            stdout: String::new(),
            stderr: "user error (Failed to find requested hint files)\n".to_owned(),
        });
        let err = assert_err!(
            "a run with no settings file",
            core(&input(&runner), &sources())
        );
        assert_matches!(
            "the error of a run with no settings file",
            err,
            ToolError::Failed { tool: "hlint", code: Some(1), stderr } if stderr == "user error (Failed to find requested hint files)"
        );
    }

    #[test]
    fn another_exit_code_or_a_signal_could_not_run() {
        for code in [Some(2), None] {
            let runner = Scripted::new().ran(Ran {
                code,
                stdout: FOUND.to_owned(),
                stderr: String::new(),
            });
            assert_matches!(
                "the error of a run that ended oddly",
                core(&input(&runner), &sources()),
                Err(ToolError::Failed { code: c, .. }) if c == code
            );
        }
    }
}
