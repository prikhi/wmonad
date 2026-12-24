//! Repository tasks: the schema code generator and repository checks.
//!
//! `xtask check` runs the checks of the registry (ADR 0037), and `xtask
//! check NAME` runs one. Some checks are also subcommands of their own.
//! A check prints each thing it refuses to stderr, with where it is, what
//! is wrong and how to fix it, and exits 1. It exits 2 when it cannot run
//! at all, and xtask exits 64 on a command line it cannot parse.

#![forbid(unsafe_code)]

mod checks;
mod codegen;
mod command;
mod console;
mod files;
mod regexes;
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use check_engine::cli::{self, Config};
use check_engine::registry::{Given, Options, Selection};
use check_engine::report::USAGE;
use check_engine::{CouldNotRun, Refusal, Rules, refusals};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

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
    /// Refuse em-dashes in Markdown.
    NoEmDash {
        /// The files to check; with none, every Markdown file git knows.
        files: Vec<PathBuf>,
    },
    /// Keep the agent rule files short enough to be read whole.
    AgentFiles {
        /// The repository root.
        #[arg(default_value = ".")]
        root: PathBuf,
    },
    /// Refuse a log target written by hand in Rust.
    LogTargets {
        /// The files to check; with none, every Rust file git knows under
        /// `crates/`.
        files: Vec<PathBuf>,
    },
    /// Refuse writing to stdout or stderr outside a console module.
    ConsolePlaces {
        /// The files to check; with none, every Rust file git knows under
        /// `crates/`.
        files: Vec<PathBuf>,
    },
    /// Refuse sleeps in tests.
    NoSleep {
        /// The files to check; with none, every file git knows under
        /// `crates/` and `haskell/`.
        files: Vec<PathBuf>,
    },
    /// Refuse a property that sets more cases than the limit.
    PropertyCaps {
        /// The files to check; with none, every Rust and Haskell file git
        /// knows.
        files: Vec<PathBuf>,
    },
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
    /// Keep the rule files to current rules: no history in them.
    RuleHistory {
        /// The rule files to check; with none, every rule file git knows.
        files: Vec<PathBuf>,
    },
    /// Hold the Markdown prose to the plain-language rules.
    Prose {
        /// The repository root.
        root: PathBuf,
        /// The files to check, from the root; with none, every file in its
        /// scope that git lists.
        files: Vec<PathBuf>,
    },
    /// Keep the Haskell in the docs for people in files that typecheck.
    DocSnippets {
        /// The repository root.
        #[arg(default_value = ".")]
        root: PathBuf,
    },
    /// Check a commit message: the commit-msg hook.
    CommitMsg {
        /// The file git wrote the message to.
        file: PathBuf,
    },
    /// Refuse a branch that changes what users see with no changelog
    /// fragment.
    Changelog {
        /// The branch this one merges into, such as origin/master.
        base: String,
    },
    /// Refuse a branch that changes or removes a line of
    /// protocol/versions.lock.
    VersionsLock {
        /// The branch this one merges into, such as origin/master.
        base: String,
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
    /// Keep every ADR in one shape.
    Adr {
        /// The ADRs to check; with none, every ADR git knows.
        files: Vec<PathBuf>,
    },
    /// Keep the pure core out of the public library.
    CoreReexports {
        /// The repository root.
        #[arg(default_value = ".")]
        root: PathBuf,
    },
    /// Fence every `X.Internal` tree in hlint.
    InternalFences {
        /// The repository root.
        #[arg(default_value = ".")]
        root: PathBuf,
    },
    /// Refuse a shipped crate's direct dependency that contains `unsafe`
    /// and is not on the allow list in docs/agents/rust.md.
    UnsafeCrates {
        /// Read `<crate>.json` reports from this folder instead of running
        /// cargo-geiger.
        #[arg(long)]
        reports: Option<PathBuf>,
        /// Check nothing unless the branch changes a manifest, the lock
        /// file or the allow list since it left this base.
        #[arg(long)]
        since: Option<String>,
        /// The repository root.
        #[arg(default_value = ".")]
        root: PathBuf,
    },
    /// Generate the protocol codecs from the schema under protocol/.
    Gen {
        /// The rustfmt that lays out the Rust.
        #[arg(long, default_value = "rustfmt")]
        rustfmt: PathBuf,
        /// The fourmolu that lays out the Haskell.
        #[arg(long, default_value = "fourmolu")]
        fourmolu: PathBuf,
        /// The repository root.
        #[arg(default_value = ".")]
        root: PathBuf,
    },
    /// Keep `unsafe` Rust in wmonad-backend.
    UnsafePlacement {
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
    match Cli::from_arg_matches(&matches) {
        Ok(cli) => run(cli.task),
        Err(err) => {
            console::report(&format!("{err}\n"));
            ExitCode::from(USAGE)
        }
    }
}

/// Run one of the tasks that is not `check`.
fn run(task: Task) -> ExitCode {
    match task {
        Task::NoEmDash { files } => registered("no-em-dash", Path::new("."), &files),
        Task::AgentFiles { root } => registered("agent-files", &root, &[]),
        Task::LogTargets { files } => registered("log-targets", Path::new("."), &files),
        Task::NoSleep { files } => registered("no-sleep", Path::new("."), &files),
        Task::ConsolePlaces { files } => registered("console-places", Path::new("."), &files),
        Task::PropertyCaps { files } => registered("property-caps", Path::new("."), &files),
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
        Task::RuleHistory { files } => registered("rule-history", Path::new("."), &files),
        Task::Prose { root, files } => registered("prose", &root, &files),
        Task::DocSnippets { root } => registered("doc-snippets", &root, &[]),
        Task::CommitMsg { file } => one(
            "commit-msg",
            Path::new("."),
            Given {
                message: Some(&file),
                ..Given::default()
            },
        ),
        Task::Changelog { base } => one("changelog", Path::new("."), with_base(&base)),
        Task::VersionsLock { base } => one("versions-lock", Path::new("."), with_base(&base)),
        Task::MutateConfigs { root } => finish(
            "mutate-configs",
            LINT_RULES,
            refusals(checks::mutate_configs::run(&root)),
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
        Task::Adr { files } => registered("adr", Path::new("."), &files),
        Task::CoreReexports { root } => registered("core-reexports", &root, &[]),
        Task::InternalFences { root } => registered("internal-fences", &root, &[]),
        Task::UnsafeCrates {
            reports,
            since,
            root,
        } => {
            let options = reports.map_or_else(Options::new, |dir| {
                Options::new().with(checks::unsafe_crates::REPORTS.name, dir)
            });
            let given = Given {
                base: since.as_deref(),
                ..Given::default()
            };
            ExitCode::from(cli::run_checks(
                REGISTRY,
                &root,
                Selection::One {
                    name: "unsafe-crates",
                    given,
                },
                &options,
            ))
        }
        Task::Gen {
            rustfmt,
            fourmolu,
            root,
        } => match codegen::run(
            &root,
            &codegen::Formatters {
                rustfmt: &rustfmt,
                fourmolu: &fourmolu,
            },
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => fail("gen", GEN_RULES, err),
        },
        Task::UnsafePlacement { root } => registered("unsafe-placement", &root, &[]),
    }
}

/// Run the check `name` of the registry at `root` over `files`, as `xtask
/// check NAME FILES` does.
fn registered(name: &str, root: &Path, files: &[PathBuf]) -> ExitCode {
    let given = Given {
        files,
        ..Given::default()
    };
    one(name, root, given)
}

/// What a Branch check gets: the base alone.
fn with_base(base: &str) -> Given<'_> {
    Given {
        base: Some(base),
        ..Given::default()
    }
}

/// Run the check `name` of the registry at `root` with `given`.
fn one(name: &str, root: &Path, given: Given<'_>) -> ExitCode {
    ExitCode::from(cli::run_checks(
        REGISTRY,
        root,
        Selection::One { name, given },
        &Options::new(),
    ))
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
