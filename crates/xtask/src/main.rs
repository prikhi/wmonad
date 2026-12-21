//! Repository tasks: the schema code generator and repository checks.
//!
//! Each check is a subcommand. It prints each thing it refuses to stderr,
//! with where it is, what is wrong and how to fix it, and exits 1. It
//! exits 2 when it cannot run at all.

#![forbid(unsafe_code)]

mod checks;
mod files;
mod refusal;

use std::io::{self, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use crate::refusal::{Refusal, report};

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
    /// Refuse sleeps in tests.
    NoSleep {
        /// The files to check; with none, every file git knows under
        /// `crates/` and `haskell/`.
        files: Vec<PathBuf>,
    },
    /// Refuse a property that sets more cases than the limit.
    PropertyCaps {
        /// The file that holds `[properties] max-cases`.
        #[arg(long, default_value = "checks/test-budgets.toml")]
        budgets: PathBuf,
        /// The files to check; with none, every Rust and Haskell file git
        /// knows.
        files: Vec<PathBuf>,
    },
    /// Keep `unsafe` Rust in wmonad-backend.
    UnsafePlacement {
        /// The repository root.
        #[arg(default_value = ".")]
        root: PathBuf,
    },
}

fn main() -> ExitCode {
    match Cli::parse().task {
        Task::NoEmDash { files } => finish(checks::no_em_dash::run(&files)),
        Task::AgentFiles { root } => finish(checks::agent_files::run(&root)),
        Task::NoSleep { files } => finish(checks::no_sleep::run(&files)),
        Task::PropertyCaps { budgets, files } => {
            finish(checks::property_caps::run(&budgets, &files))
        }
        Task::UnsafePlacement { root } => finish(checks::unsafe_placement::run(&root)),
    }
}

/// Print a check's refusals or its error, and pick the exit code.
fn finish<R: Refusal, E: std::error::Error>(result: Result<Vec<R>, E>) -> ExitCode {
    let (text, code) = match result {
        Ok(refusals) if refusals.is_empty() => return ExitCode::SUCCESS,
        Ok(refusals) => (format!("{}\n{}", report(&refusals), R::TRAILER), 1),
        Err(err) => (format!("{}: {err}\n", R::CHECK), 2),
    };
    // Nothing is left to do when stderr itself is gone.
    io::stderr().write_all(text.as_bytes()).unwrap_or_default();
    ExitCode::from(code)
}
