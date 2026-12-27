//! The compositor's command line: its help, and a wrong command line read
//! as a usage error before anything starts. The `log` command's own are in
//! `log.rs`.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::process::Output;

use test_assert::{assert_contains, assert_exit, assert_not_contains};
use wmonad_test_support::process::cleared_command;

/// Run `wmonad-compositor` with `args` in a cleared environment.
fn compositor(args: &[&str]) -> Output {
    cleared_command(env!("CARGO_BIN_EXE_wmonad-compositor"))
        .args(args)
        .output()
        .expect("run wmonad-compositor")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn waits_a_wrong_flag_after_the_backend_is_a_usage_error() {
    let output = compositor(&["--nested", "--verbose"]);
    assert_exit!("the run with an unknown flag", 2, &output);
    assert_contains!("the refusal", "--verbose", &stderr(&output));
    // Nothing started, so nothing stopped.
    assert_not_contains!("the refusal", "the compositor stopped", &stderr(&output));
}

#[test]
fn waits_no_backend_is_a_usage_error() {
    let output = compositor(&[]);
    assert_exit!("the run with no arguments", 2, &output);
    assert_not_contains!("the refusal", "the compositor stopped", &stderr(&output));
}

#[test]
fn waits_the_help_names_every_command_and_flag() {
    let output = compositor(&["--help"]);
    assert_exit!("the help", 0, &output);
    let help = stdout(&output);
    for name in [
        "--nested",
        "--headless",
        "--build",
        "--wm",
        "--version",
        "log",
    ] {
        assert_contains!("the help", name, &help);
    }
}
