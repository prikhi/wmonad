//! The `xtask` binary end to end: its exit codes and what it prints.

#![expect(
    clippy::expect_used,
    reason = "the helper is test code and should fail loudly"
)]

mod checks;
mod diff_tasks;
#[path = "../support/mod.rs"]
mod support;

use std::path::Path;
use std::process::{Command, Output};

use crate::support::without_git_env;

#[track_caller]
fn xtask(args: &[&str]) -> Output {
    xtask_in(None, args)
}

/// Run the xtask binary with `args`, in `dir` when given, with no inherited
/// `GIT_*` variables.
#[track_caller]
fn xtask_in(dir: Option<&Path>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
    without_git_env(&mut command).args(args);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command.output().expect("xtask runs")
}
