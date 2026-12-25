//! `wmonad-compositor log`, which `wmonad log` runs: the last session's
//! log from `$XDG_STATE_HOME/wmonad/logs/latest.jsonl` on stdout, and what
//! it could not show on stderr.

#![expect(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::path::Path;
use std::process::{Command, ExitStatus, Output};
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use test_assert::{assert_contains, assert_that};
use wmonad_comp::log::{
    Draft, Hub, Level, LogRecord, Process, Target, TextStyle, json_line, text_line,
};
use wmonad_test_support::binary::Binary;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::log::write_session_log;
use wmonad_test_support::process::cleared_command;

/// 2026-12-21 08:00:00 UTC.
fn wall() -> Timestamp {
    "2026-12-21T08:00:00Z".parse().unwrap()
}

/// A record from the WM with `message`.
fn record(message: &str) -> LogRecord {
    let hub = Hub::new(FakeClock::at(wall()));
    let draft = Draft::new(
        Level::Info,
        Target::new("wm.layout").unwrap(),
        message.to_owned(),
    );
    hub.record(Process::Wm, draft);
    (*hub.ring().pop().unwrap()).clone()
}

fn json(record: &LogRecord) -> String {
    let mut out = String::new();
    json_line(&mut out, record, Some(wall()));
    out
}

fn text(record: &LogRecord) -> String {
    let mut out = String::new();
    let style = TextStyle {
        color: false,
        zone: TimeZone::UTC,
    };
    text_line(&mut out, record, wall(), &style);
    out
}

/// Run `wmonad-compositor log` with `args` and its state folder `state`,
/// in UTC and an otherwise cleared environment.
fn log(state: &Path, args: &[&str]) -> Output {
    cleared_command(env!("CARGO_BIN_EXE_wmonad-compositor"))
        .arg("log")
        .args(args)
        .env("XDG_STATE_HOME", state)
        .output()
        .expect("run wmonad-compositor log")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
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
fn the_records_show_as_text_and_a_torn_line_is_named() {
    let (a, b) = (record("a"), record("b"));
    let torn = "{\"seq\":2,\"mo\n";
    let output = log_of(&[json(&a), torn.to_owned(), json(&b)].concat(), &[]);
    succeeded(&output);
    assert_eq!(stdout(&output), [text(&a), text(&b)].concat());
    assert_contains!(
        "the note on stderr",
        "wmonad log: warning: line 2 of ",
        &stderr(&output)
    );
    assert_contains!(
        "the note on stderr",
        "is not a log record and was left out.",
        &stderr(&output)
    );
}

#[test]
fn json_and_last_print_the_newest_line_as_written() {
    let (a, b) = (record("a"), record("b"));
    let output = log_of(&[json(&a), json(&b)].concat(), &["--json", "--last", "1"]);
    succeeded(&output);
    assert_eq!(stdout(&output), json(&b));
    assert_eq!(stderr(&output), "");
}

#[test]
fn no_log_yet_says_where_it_looked_and_fails() {
    let state = tempfile::tempdir().unwrap();
    let output = log(state.path(), &[]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert_contains!("the error", "wmonad log: error: no session log at", &err);
    assert_contains!("the error", "wmonad/logs/latest.jsonl", &err);
    assert_contains!("the error", "wmonad --nested", &err);
}

#[test]
fn a_wrong_flag_shows_the_usage_and_exits_2() {
    let state = tempfile::tempdir().unwrap();
    let output = log(state.path(), &["--tail"]);
    assert_eq!(output.status.code(), Some(2));
    let err = stderr(&output);
    assert_contains!("the error", "wmonad log has no flag '--tail'", &err);
    assert_contains!("the error", "usage: wmonad log", &err);
}

#[test]
fn help_shows_the_usage() {
    let state = tempfile::tempdir().unwrap();
    let output = log(state.path(), &["--help"]);
    succeeded(&output);
    assert_contains!(
        "the help",
        "usage: wmonad log [--follow [--filter DIRECTIVES]] [--json] [--last N] [--since SPAN]",
        &stdout(&output)
    );
}

#[test]
fn waits_log_shows_the_running_sessions_ring() {
    let mut command = Command::new(env!("CARGO_BIN_EXE_wmonad-compositor"));
    command.args(["--headless", "1"]);
    let mut compositor = Binary::spawn(command);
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
        &stdout(&output)
    );
}
