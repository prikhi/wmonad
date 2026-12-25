//! The real compositor binary, headless, ended by a quit request on its
//! control socket. The test reads no log: it waits for the socket where the
//! code puts it, `$XDG_RUNTIME_DIR/wmonad/<display>.sock`, in a runtime
//! directory it owns. The in-process tests of `wmonad-comp` read the log
//! records.

use std::process::{Command, ExitStatus};
use std::time::Duration;

use serde_json::json;
use test_assert::assert_that;
use wmonad_test_support::binary::Binary;
use wmonad_test_support::control::Control;

/// How long the compositor may take to listen, and then to answer. Far
/// above a normal start, and both waits together below the harness's 30 s
/// for a `waits_` test, so a stall reports itself.
const LISTEN_DEADLINE: Duration = Duration::from_secs(10);

#[test]
fn waits_control_quit_ends_the_session_and_removes_the_socket() {
    let mut command = Command::new(env!("CARGO_BIN_EXE_wmonad-compositor"));
    command.args(["--headless", "1"]);
    let mut compositor = Binary::spawn(command);

    let path = compositor.socket(LISTEN_DEADLINE);
    let mut control = Control::connect(&path);
    let reply = control.ask_waiting(r#"{"request":"quit"}"#, LISTEN_DEADLINE);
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
