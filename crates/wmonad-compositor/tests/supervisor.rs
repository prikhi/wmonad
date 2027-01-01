//! The real compositor binary, headless, supervising a WM it cannot start.
//! The event loop blocks between events, so only the binary shows a step
//! of the supervisor that waits for some other event. The test waits on
//! the control socket's `settled`, which answers once the supervisor has
//! given up. It sends the request in the same write as its connect, so the
//! client wakes the loop fewer times than giving up takes starts: a start
//! that waits for another event never gives up, and the reply never comes.

use std::time::Duration;

use serde_json::json;
use wmonad_test_support::binary::{Binary, START_DEADLINE};
use wmonad_test_support::clock::Budget;
use wmonad_test_support::control::Control;

/// How long the supervisor may take to give up on a WM that never starts:
/// three failed spawns and a step down, far above what they take. It and
/// the start's wait come from one [`Budget`], below the harness's 30 s for
/// a `waits_` test.
const GIVE_UP_DEADLINE: Duration = Duration::from_secs(10);

/// The `settled` request, as one line.
const SETTLED: &str = r#"{"request":"settled"}"#;

#[test]
fn waits_a_wm_that_cannot_spawn_is_given_up_on_with_no_other_event() {
    let budget = Budget::start();
    let scratch = tempfile::tempdir().expect("a folder for the missing WM");
    let missing = scratch.path().join("no-such-wm");
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command.args(["--headless", "1", "--wm"]).arg(&missing);
    });

    let path = compositor.socket(budget.up_to(START_DEADLINE));
    let mut control = Control::connect_sending(&path, &format!("{SETTLED}\n"));
    let reply = control.reply_waiting(SETTLED, budget.up_to(GIVE_UP_DEADLINE));
    assert_eq!(reply, json!({"reply": "settled"}));
}
