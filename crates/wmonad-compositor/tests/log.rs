//! `wmonad-compositor log`, which `wmonad log` runs: the last session's
//! log from `$XDG_STATE_HOME/wmonad/logs/latest.jsonl` on stdout, and what
//! it could not show on stderr.

#![expect(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::path::Path;
use std::process::{ExitStatus, Output};
use std::sync::Arc;
use std::time::Duration;

use test_assert::{assert_contains, assert_ends_with, assert_not_contains, assert_that};
use wmonad_comp::log::{Level, LogRecord};
use wmonad_test_support::binary::Binary;
use wmonad_test_support::log::{bare, json_text, plain_text, wall0, write_session_log};
use wmonad_test_support::process::{cleared_command, stderr_text, stdout_text};

/// A record from the WM with `message`.
fn record(message: &str) -> Arc<LogRecord> {
    bare(Level::Info, message)
}

fn json(record: &LogRecord) -> String {
    json_text(record, Some(wall0()))
}

fn text(record: &LogRecord) -> String {
    plain_text(record, wall0())
}

/// Run `wmonad-compositor log` with `args` and its state folder `state`,
/// in UTC and an otherwise cleared environment.
#[track_caller]
fn log(state: &Path, args: &[&str]) -> Output {
    cleared_command(env!("CARGO_BIN_EXE_wmonad-compositor"))
        .arg("log")
        .args(args)
        .env("XDG_STATE_HOME", state)
        .output()
        .expect("run wmonad-compositor log")
}

/// Fail unless the run exited 0.
#[track_caller]
fn succeeded(output: &Output) {
    assert_that!(
        "the exit status",
        "a success",
        &output.status,
        ExitStatus::success
    );
}

/// Run `wmonad-compositor log` with `args` on a session log of
/// `contents`.
fn log_of(contents: &str, args: &[&str]) -> Output {
    let state = tempfile::tempdir().unwrap();
    write_session_log(state.path(), contents.as_bytes());
    log(state.path(), args)
}

#[test]
fn waits_the_records_show_as_text_and_a_torn_line_is_named() {
    let (a, b) = (record("a"), record("b"));
    let torn = "{\"seq\":2,\"mo\n";
    let output = log_of(&[json(&a), torn.to_owned(), json(&b)].concat(), &[]);
    succeeded(&output);
    assert_eq!(stdout_text(&output), [text(&a), text(&b)].concat());
    assert_contains!(
        "the note on stderr",
        "wmonad log: warning: line 2 of ",
        &stderr_text(&output)
    );
    assert_contains!(
        "the note on stderr",
        "is not a log record and was left out.",
        &stderr_text(&output)
    );
}

#[test]
fn waits_a_control_character_in_a_note_shows_as_an_escape() {
    // The note names the log's path, and this state folder's name holds
    // an escape character: written raw, it would reach the terminal.
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("st\u{1b}ate");
    write_session_log(&state, b"{\"seq\":2,\"mo\n");
    let output = log(&state, &[]);
    succeeded(&output);
    let err = stderr_text(&output);
    assert_contains!("the note on stderr", "st\\u{001b}ate", &err);
    assert_not_contains!("the note on stderr", "\u{1b}", &err);
    // The positive control: the note's own newline prints as written.
    assert_ends_with!("the note on stderr", ".\n", &err);
}

#[test]
fn waits_json_and_last_print_the_newest_line_as_written() {
    let (a, b) = (record("a"), record("b"));
    let output = log_of(&[json(&a), json(&b)].concat(), &["--json", "--last", "1"]);
    succeeded(&output);
    assert_eq!(stdout_text(&output), json(&b));
    assert_eq!(stderr_text(&output), "");
}

#[test]
fn waits_no_log_yet_says_where_it_looked_and_fails() {
    let state = tempfile::tempdir().unwrap();
    let output = log(state.path(), &[]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stdout_text(&output), "");
    let err = stderr_text(&output);
    assert_contains!("the error", "wmonad log: error: no session log at", &err);
    assert_contains!("the error", "wmonad/logs/latest.jsonl", &err);
    assert_contains!("the error", "wmonad --nested", &err);
}

#[test]
fn waits_a_wrong_flag_shows_the_usage_and_exits_2() {
    let state = tempfile::tempdir().unwrap();
    let output = log(state.path(), &["--tail"]);
    assert_eq!(output.status.code(), Some(2));
    let err = stderr_text(&output);
    assert_contains!("the error", "unexpected argument '--tail'", &err);
    assert_contains!("the error", "Usage: wmonad log", &err);
}

#[test]
fn waits_help_shows_the_usage() {
    let state = tempfile::tempdir().unwrap();
    let output = log(state.path(), &["--help"]);
    succeeded(&output);
    let help = stdout_text(&output);
    assert_contains!("the help", "Usage: wmonad log [OPTIONS]", &help);
    for flag in [
        "--follow",
        "--filter",
        "--json",
        "--last",
        "--since",
        "--event",
        "--since-event",
        "--window",
    ] {
        assert_contains!("the help", flag, &help);
    }
}

#[test]
fn waits_log_shows_the_running_sessions_ring() {
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command.args(["--headless", "1"]);
    });
    let socket = compositor.socket(Duration::from_secs(10));
    let display = socket.file_stem().expect("the socket's display");
    let runtime = socket
        .parent()
        .and_then(Path::parent)
        .expect("the runtime folder");
    // No session file: what shows comes from the running session's ring.
    let state = tempfile::tempdir().unwrap();
    let output = cleared_command(env!("CARGO_BIN_EXE_wmonad-compositor"))
        .args(["log", "--json"])
        .env("XDG_RUNTIME_DIR", runtime)
        .env("WAYLAND_DISPLAY", display)
        .env("XDG_STATE_HOME", state.path())
        .output()
        .expect("run wmonad-compositor log");
    succeeded(&output);
    assert_contains!(
        "the running session's log",
        "control socket listening",
        &stdout_text(&output)
    );
}
