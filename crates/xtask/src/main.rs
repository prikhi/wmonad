//! Repository tasks: the schema code generator and repository checks.
//!
//! `xtask check` runs the checks of the registry (ADR 0037), and `xtask
//! check NAME` runs one.
//! A check prints each thing it refuses to stderr, with where it is, what
//! is wrong and how to fix it, and exits 1. It exits 2 when it cannot run
//! at all, and xtask exits 64 on a command line it cannot parse.

#![forbid(unsafe_code)]

mod changed_tests;
mod checks;
mod codegen;
mod console;
mod coverage_diff;
mod diff;
mod files;
mod hpc_lcov;
mod regexes;
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use check_engine::cli::{self, Config};
use check_engine::{CouldNotRun, Refusal, Rules, System, refusals};
use clap::{CommandFactory, Parser, Subcommand};

use crate::checks::{HOOKS_FILE, REGISTRY};

/// wmonad's repository tasks.
#[derive(Debug, Parser)]
#[command(name = "xtask")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

/// One task.
#[derive(Debug, Subcommand)]
enum Task {
    /// Run a test tier's command and fail it when it takes too long.
    Budget {
        /// The tier, such as check-fast.
        tier: String,
        /// The size of the run, for a tier that grows with it, such as
        /// the number of mutants.
        #[arg(long)]
        units: Option<u32>,
        /// The command, after `--`.
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Turn off each lint setting in turn and confirm checks/test-checks
    /// catches it.
    MutateConfigs {
        /// The repository root.
        #[arg(default_value = ".")]
        root: PathBuf,
    },
    /// Print `yes` when the branch, with its uncommitted files, changes
    /// a lint setting, `checks/` or what the lint mutants depend on since
    /// it left BASE, and `no` when not.
    LintSettingsChanged {
        /// The branch this one merges into, such as origin/master.
        base: String,
    },
    /// Print the tests the branch adds or changes since it left BASE, one
    /// per line, for CI's stress loop: `rust NAME` or `haskell LABEL`.
    ChangedTests {
        /// The branch this one merges into, such as origin/master.
        base: String,
    },
    /// Print the Rust and Haskell lines whose coverage differs
    /// between BASE and this branch, inside and outside the diff.
    /// BASE's side was measured in `base_dir`, such as `just
    /// _base-tree` prints.
    CoverageDiff {
        /// The checkout measured for BASE.
        base_dir: PathBuf,
        /// The exact commit measured for BASE.
        base: String,
    },
    /// Write the Haskell per-line report from hpc's summed tix
    /// file and the mix files in each `--hpcdir` folder, as `just
    /// coverage` runs it.
    HpcLcov {
        /// The checkout root.
        root: PathBuf,
        /// The summed tix file.
        tix: PathBuf,
        /// The lcov report to write.
        output: PathBuf,
        /// A folder holding mix files, one per build way. Repeat
        /// it for each `--hpcdir` folder.
        #[arg(long, required = true)]
        hpcdir: Vec<PathBuf>,
    },
    /// Generate the protocol codecs from the schema under protocol/, and
    /// the keysym modules from the header that `WMONAD_XKB_KEYSYMS` names.
    Gen {
        /// The repository root.
        #[arg(default_value = ".")]
        root: PathBuf,
    },
}

fn main() -> ExitCode {
    let command = Cli::command().subcommand(cli::command(REGISTRY));
    let matches = match cli::parse(command, std::env::args_os()) {
        Ok(matches) => matches,
        Err(code) => return ExitCode::from(code),
    };
    if let Some((cli::NAME, check)) = matches.subcommand() {
        let config = Config {
            entries: REGISTRY,
            hooks_file: Path::new(HOOKS_FILE),
        };
        return ExitCode::from(cli::run(&config, Path::new("."), check));
    }
    match cli::typed::<Cli>(&matches) {
        Ok(cli) => run(cli.task),
        Err(code) => ExitCode::from(code),
    }
}

/// Run one of the tasks that is not `check`.
fn run(task: Task) -> ExitCode {
    match task {
        Task::Budget {
            tier,
            units,
            command,
        } => match checks::budget::run(Path::new(BUDGETS), &tier, units, &command) {
            Ok(checks::budget::Outcome::Failed(code)) => ExitCode::from(code),
            Ok(checks::budget::Outcome::Ran(found)) => finish(
                "budget",
                BUDGET_RULES,
                Ok(found.into_iter().map(Refusal::from).collect()),
            ),
            Err(err) => fail("budget", BUDGET_RULES, err),
        },
        Task::MutateConfigs { root } => finish(
            "mutate-configs",
            LINT_RULES,
            refusals(checks::mutate_configs::run(&root, &System)),
        ),
        Task::LintSettingsChanged { base } => {
            match checks::mutate_configs::settings_changed(Path::new("."), &base) {
                Ok(changed) => {
                    let text = if changed { "yes\n" } else { "no\n" };
                    match console::answer(text) {
                        Ok(()) => ExitCode::SUCCESS,
                        Err(err) => fail("lint-settings-changed", LINT_RULES, err),
                    }
                }
                Err(err) => fail("lint-settings-changed", LINT_RULES, err),
            }
        }
        Task::ChangedTests { base } => match changed_tests::run(Path::new("."), &base) {
            Ok(found) => match console::answer(&found.render()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => fail("changed-tests", STRESS_RULES, err),
            },
            Err(err) => fail("changed-tests", STRESS_RULES, err),
        },
        Task::CoverageDiff { base_dir, base } => {
            match coverage_diff::run(Path::new("."), &base_dir, &base) {
                Ok(text) => match console::answer(&text) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(err) => fail("coverage-diff", COVERAGE_RULES, err),
                },
                Err(err) => fail("coverage-diff", COVERAGE_RULES, err),
            }
        }
        Task::HpcLcov {
            root,
            tix,
            output,
            hpcdir,
        } => match hpc_lcov::run(&root, &tix, &hpcdir, &output) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => fail("hpc-lcov", COVERAGE_RULES, err),
        },
        Task::Gen { root } => match codegen::run(
            &root,
            std::env::var_os(codegen::keysyms::HEADER_VAR)
                .map(PathBuf::from)
                .as_deref(),
            &System,
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => fail("gen", GEN_RULES, err),
        },
    }
}

/// The file that holds the `[tiers]` budgets, from the root.
const BUDGETS: &str = "checks/test-budgets.toml";
/// The rules of `budget`.
const BUDGET_RULES: Rules = Rules {
    file: "docs/agents/testing.md",
    section: Some("Time budgets"),
};
/// The rules of `mutate-configs` and `lint-settings-changed`.
const LINT_RULES: Rules = Rules {
    file: "docs/agents/testing.md",
    section: Some("Rules"),
};
/// The rules of `changed-tests`.
const STRESS_RULES: Rules = Rules {
    file: "docs/agents/testing.md",
    section: Some("Stress runs"),
};
/// The rules of `coverage-diff` and `hpc-lcov`.
const COVERAGE_RULES: Rules = Rules {
    file: "docs/agents/benchmarks.md",
    section: None,
};
/// The rules of `gen`.
const GEN_RULES: Rules = Rules {
    file: "docs/agents/protocol.md",
    section: None,
};

/// Show the outcome of the task `name`, which is no check of the
/// registry, through the engine's report, and pick the exit code.
fn finish(name: &'static str, rules: Rules, result: Result<Vec<Refusal>, CouldNotRun>) -> ExitCode {
    ExitCode::from(cli::finish(name, rules, result))
}

/// Report that the task `name` could not run, and exit 2.
fn fail(name: &'static str, rules: Rules, err: impl Error + Send + Sync + 'static) -> ExitCode {
    finish(name, rules, Err(CouldNotRun::from(err)))
}
