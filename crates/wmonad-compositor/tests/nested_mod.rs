//! `wmonad-compositor --nested` reads the nested window's mod from
//! `WMONAD_NESTED_MOD` before it opens the window: a value that names no
//! mod stops it with a message that says what the variable takes.

use std::process::ExitStatus;

use test_assert::{assert_contains, assert_that};
use wmonad_test_support::process::cleared_command;

#[test]
fn waits_a_nested_mod_that_names_no_modifier_stops_the_compositor_with_what_it_takes() {
    let state = tempfile::tempdir().expect("a state folder");
    // No DISPLAY or WAYLAND_DISPLAY: a run that got past the variable
    // would fail on the window instead, with another message.
    let output = cleared_command(env!("CARGO_BIN_EXE_wmonad-compositor"))
        .arg("--nested")
        .env("XDG_STATE_HOME", state.path())
        .env("WMONAD_NESTED_MOD", "meta")
        .output()
        .expect("run wmonad-compositor --nested");
    assert_that!(
        "the exit status",
        "a failure",
        &output.status,
        |status: &ExitStatus| !status.success()
    );
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 on stderr");
    assert_contains!(
        "the compositor's stderr",
        "WMONAD_NESTED_MOD is 'meta': 'meta' is no modifier: use super, alt or ctrl, joined by +, such as super+alt",
        &stderr
    );
}
