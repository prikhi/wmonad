//! The real compositor binary, headless, ended by a signal. The test
//! reads no log: it waits for the socket where the code puts it,
//! `$XDG_RUNTIME_DIR/wmonad/<display>.sock`, in a runtime directory it
//! owns, sends a signal, and checks the exit status and the socket's
//! path. The in-process tests of `wmonad-comp` read the log records.

use std::process::ExitStatus;
use std::time::Duration;

use rustix::process::Signal;
use test_assert::{assert_that, hint};
use wmonad_test_support::binary::Binary;

/// How long the compositor may take to listen, and then to exit after a
/// signal. Far above a normal start and exit, and both waits together
/// below the harness's 30 s for a `waits_` test, so a stall reports
/// itself.
const LISTEN_DEADLINE: Duration = Duration::from_secs(10);
const EXIT_DEADLINE: Duration = Duration::from_secs(10);

#[test]
fn waits_sigint_ends_the_session_and_removes_the_socket() {
    signal_ends_the_session("SIGINT", Signal::INT);
}

#[test]
fn waits_sigterm_ends_the_session_and_removes_the_socket() {
    signal_ends_the_session("SIGTERM", Signal::TERM);
}

#[test]
fn waits_sighup_ends_the_session_and_removes_the_socket() {
    signal_ends_the_session("SIGHUP", Signal::HUP);
}

/// A second signal right after the first still ends the session
/// cleanly: the loop stops on the first, and the second changes
/// nothing.
#[test]
fn waits_two_signals_end_the_session_and_remove_the_socket() {
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command.args(["--headless", "1"]);
    });

    let path = compositor.socket(LISTEN_DEADLINE);
    compositor
        .signal(Signal::TERM)
        .unwrap_or_else(|err| panic!("sending SIGTERM to the compositor: {err}"));
    // A refusal here only means the first signal already ended the
    // process, which is what the checks below prove.
    drop(compositor.signal(Signal::TERM));
    check_ended("SIGTERM twice", &mut compositor, &path);
}

/// Start the headless compositor, send `signal` to it, and check it
/// exits cleanly with its socket removed.
#[track_caller]
fn signal_ends_the_session(name: &str, signal: Signal) {
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command.args(["--headless", "1"]);
    });

    let path = compositor.socket(LISTEN_DEADLINE);
    compositor
        .signal(signal)
        .unwrap_or_else(|err| panic!("sending {name} to the compositor: {err}"));
    check_ended(name, &mut compositor, &path);
}

/// Check that `compositor`, ended by `name`, exits cleanly within the
/// exit deadline and leaves no socket at `path`.
#[track_caller]
fn check_ended(name: &str, compositor: &mut Binary, path: &std::path::Path) {
    let Some(status) = compositor.exited_within(EXIT_DEADLINE) else {
        panic!(
            "{name}: the compositor had not exited after {EXIT_DEADLINE:?}; its stderr:\n{}",
            compositor.stderr()
        );
    };
    assert_that(
        &hint!("the compositor's exit status after").with(name),
        &hint!("a success"),
        &status,
        ExitStatus::success,
    );
    assert_that(
        &hint!("the socket's path after").with(name),
        &hint!("a path that does not exist"),
        &path,
        |path| !path.exists(),
    );
}
