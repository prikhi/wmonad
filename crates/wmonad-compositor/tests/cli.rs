//! The compositor's command line: its help, and a wrong command line read
//! as a usage error before anything starts. The `log` command's own are in
//! `log.rs`.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::process::Output;

use test_assert::{assert_contains, assert_exit, assert_not_contains, assert_starts_with};
use wmonad_test_support::process::{cleared_command, stderr_text, stdout_text};

/// Run `wmonad-compositor` with `args` in a cleared environment.
#[track_caller]
fn compositor(args: &[&str]) -> Output {
    cleared_command(env!("CARGO_BIN_EXE_wmonad-compositor"))
        .args(args)
        .output()
        .expect("run wmonad-compositor")
}

#[test]
fn waits_a_wrong_flag_after_the_backend_is_a_usage_error() {
    let output = compositor(&["--nested", "--verbose"]);
    assert_exit!("the run with an unknown flag", 2, &output);
    assert_contains!("the refusal", "--verbose", &stderr_text(&output));
    // Nothing started, so nothing stopped.
    assert_not_contains!(
        "the refusal",
        "the compositor stopped",
        &stderr_text(&output)
    );
}

#[test]
fn waits_no_backend_is_a_usage_error() {
    let output = compositor(&[]);
    assert_exit!("the run with no arguments", 2, &output);
    assert_not_contains!(
        "the refusal",
        "the compositor stopped",
        &stderr_text(&output)
    );
}

#[test]
fn waits_the_help_names_every_command_and_flag() {
    let output = compositor(&["--help"]);
    assert_exit!("the help", 0, &output);
    let help = stdout_text(&output);
    for name in [
        "--nested",
        "--headless",
        "--build",
        "--build-failed",
        "--wm",
        "--version",
        "log",
    ] {
        assert_contains!("the help", name, &help);
    }
}

#[test]
fn waits_the_version_is_one_line_naming_the_protocol() {
    let output = compositor(&["--version"]);
    assert_exit!("the version", 0, &output);
    let version = stdout_text(&output);
    // The front door's `wmonad version` shows this one line as it is.
    assert_starts_with!("the version", "wmonad-compositor ", &version);
    assert_contains!("the version", ", protocol ", &version);
    assert_eq!(
        version.lines().count(),
        1,
        "the version's lines: {version:?}"
    );
}
