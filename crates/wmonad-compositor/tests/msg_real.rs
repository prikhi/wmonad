//! The real `wmonad msg` client against the real compositor binary
//! (#630). The control socket's JSON is written by hand on both sides,
//! so a request or reply field renamed on one side fails here, not for
//! a user. The Haskell client prints an answered reply whole and a
//! refusal's kind and message, so this test checks what it prints.
//!
//! The compositor runs through `Binary`, not the in-process fixture:
//! an in-process compositor answers only while the test thread
//! dispatches, and the client gives up after five seconds, and the
//! fixture sets no log filter, so `log-level` would be refused. The
//! real binary answers on its own event loop and starts with a live
//! filter (`WMONAD_LOG=info`).
//!
//! The test needs the real front door, `wmonad`, on `PATH`, so it is
//! ignored here and runs in the Nix check `wmonad-msg-real`
//! (`nix build .#checks.x86_64-linux.wmonad-msg-real`).

use std::time::Duration;

use serde_json::{Value, json};
use test_assert::{assert_contains, assert_exit, assert_that};
use wmonad_test_support::binary::Binary;
use wmonad_test_support::clock::Budget;
use wmonad_test_support::process::stderr_text;

/// How long one `wmonad msg` call may take: above the client's own
/// five-second give-up, so a call that times out in the client ends as
/// its exit 3, not as this wait's end. Each call's wait and the start's
/// come from one [`Budget`], so they end below the harness's 30 s for a
/// `waits_` test, and a stall reports itself.
const MSG_WAIT: Duration = Duration::from_secs(10);

#[test]
#[ignore = "needs the real wmonad front door on PATH: the Nix check wmonad-msg-real runs it"]
fn waits_wmonad_msg_prints_version_log_level_refusal_reset_and_settled_replies() {
    let budget = Budget::start();
    let (mut compositor, socket) =
        Binary::headless(env!("CARGO_BIN_EXE_wmonad-compositor"), &budget);

    // No WM is joined: the compositor runs with no `--wm`.
    let version = compositor.msg(&socket, &["msg", "version"], budget.up_to(MSG_WAIT));
    assert_that!(
        "the `reply` field of the printed version reply",
        "\"version\"",
        &version.get("reply"),
        |field| *field == Some(&json!("version"))
    );
    assert_eq!(
        version.get("compositor"),
        Some(&json!(env!("CARGO_PKG_VERSION"))),
        "the `compositor` field of the printed version reply"
    );
    assert_that!(
        "the `wm` field of the printed version reply",
        "null, with no WM joined",
        &version.get("wm"),
        |field| *field == Some(&Value::Null)
    );

    // `Binary` starts the filter at `info`; setting `comp=debug` adds
    // that target and keeps the default, as `Directives` shows it.
    let log_level = compositor.msg(
        &socket,
        &["msg", "log-level", "comp=debug"],
        budget.up_to(MSG_WAIT),
    );
    assert_that!(
        "the `reply` field of the printed log-level reply",
        "\"log-level\"",
        &log_level.get("reply"),
        |field| *field == Some(&json!("log-level"))
    );
    assert_that!(
        "the `directives` field of the printed log-level reply",
        "\"info,comp=debug\"",
        &log_level.get("directives"),
        |field| *field == Some(&json!("info,comp=debug"))
    );

    // A directive the compositor refuses: the client exits 1 and
    // prints the refusal's `error` and `message` on stderr.
    let refused = compositor.msg_output(
        &socket,
        &["msg", "log-level", "comp=verbose"],
        budget.up_to(MSG_WAIT),
    );
    assert_exit!(
        "the output of `wmonad msg log-level comp=verbose`",
        1,
        &refused
    );
    assert_eq!(
        refused.stdout, b"",
        "a refused call prints nothing on stdout"
    );
    let refusal = stderr_text(&refused);
    assert_contains!(
        "the refusal printed on stderr",
        "wmonad msg: error: the compositor refused it (directive):",
        &refusal
    );
    assert_contains!(
        "the refusal printed on stderr",
        "\"comp=verbose\"",
        &refusal
    );

    // `--reset` sends `reset` and restores the filter `Binary` started.
    let reset = compositor.msg(
        &socket,
        &["msg", "log-level", "--reset"],
        budget.up_to(MSG_WAIT),
    );
    assert_that!(
        "the `reply` field of the printed reset reply",
        "\"log-level\"",
        &reset.get("reply"),
        |field| *field == Some(&json!("log-level"))
    );
    assert_that!(
        "the `directives` field of the printed reset reply",
        "\"info\"",
        &reset.get("directives"),
        |field| *field == Some(&json!("info"))
    );

    let settled = compositor.msg(&socket, &["msg", "settled"], budget.up_to(MSG_WAIT));
    assert_that!(
        "the `reply` field of the printed settled reply",
        "\"settled\"",
        &settled.get("reply"),
        |field| *field == Some(&json!("settled"))
    );
}
