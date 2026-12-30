//! The real compositor binary, headless, ended by a signal. The test
//! reads no log: it waits for the socket where the code puts it,
//! `$XDG_RUNTIME_DIR/wmonad/<display>.sock`, in a runtime directory it
//! owns, sends one signal, and checks the exit status and the socket's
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
fn waits_a_signal_ends_the_session_and_removes_the_socket() {
    for (name, signal) in [
        ("SIGINT", Signal::INT),
        ("SIGTERM", Signal::TERM),
        ("SIGHUP", Signal::HUP),
    ] {
        let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
            command.args(["--headless", "1"]);
        });

        let path = compositor.socket(LISTEN_DEADLINE);
        compositor
            .signal(signal)
            .unwrap_or_else(|err| panic!("sending {name} to the compositor: {err}"));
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
}
