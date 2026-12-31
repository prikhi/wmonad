//! The real compositor binary, headless, ended by a quit request on its
//! control socket. The test reads no log: it waits for the socket where the
//! code puts it, `$XDG_RUNTIME_DIR/wmonad/<display>.sock`, in a runtime
//! directory it owns. The in-process tests of `wmonad-comp` read the log
//! records.

use std::process::ExitStatus;
use std::time::Duration;

use serde_json::json;
use test_assert::assert_that;
use wmonad_test_support::binary::Binary;
use wmonad_test_support::control::Control;

/// How long the compositor may take to listen, and then to answer. Far
/// above a normal start, and both waits and the exit wait together below
/// the harness's 30 s for a `waits_` test, so a stall reports itself.
const LISTEN_DEADLINE: Duration = Duration::from_secs(10);

/// How long a compositor that answered nothing may take to exit and say
/// why, before the test reads its stderr anyway.
const EXIT_WAIT: Duration = Duration::from_secs(5);

#[test]
fn waits_control_quit_ends_the_session_and_removes_the_socket() {
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command.args(["--headless", "1"]);
    });

    let path = compositor.socket(LISTEN_DEADLINE);
    let mut control = Control::connect(&path);
    let reply = compositor.ask_waiting(
        &mut control,
        r#"{"request":"quit"}"#,
        LISTEN_DEADLINE,
        EXIT_WAIT,
        String::new,
    );
    assert_eq!(reply, json!({"reply": "quit"}));

    let status = compositor.wait().expect("wait for the compositor");
    assert_that!(
        "the compositor's exit status after a quit request",
        "a success",
        &status,
        ExitStatus::success
    );
    assert_that!(
        "the socket's path after the compositor exits",
        "a path that does not exist",
        &path,
        |path| !path.exists()
    );
}
