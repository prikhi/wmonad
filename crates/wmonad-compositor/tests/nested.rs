//! The nested backend in a real window, on Xvfb with Mesa's software
//! renderer (#570, #595). Its event loop must serve the WM between
//! frames: a manage cycle's round trip, which the compositor logs as
//! `comp.wm.cycle` at debug, measures the WM and the socket, not frames.
//! Before #570's fix the loop went from frame to frame, and a cycle took
//! a frame or more. Each window asks for a frame callback, so the test
//! also sees that the compositor drew: a run that drew nothing proves
//! nothing.
//!
//! This test binary, started again in the role test below, is the WM:
//! it answers every cycle with the column layout.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;
use test_assert::{assert_ok, assert_that, hint};
use wmonad_comp::log::{Value, read_line};
use wmonad_test_support::binary::Binary;
use wmonad_test_support::client::Client;
use wmonad_test_support::control::Control;
use wmonad_test_support::wm::FakeWmProgram;
use wmonad_test_support::wm::modes::serve_as_wm;
use wmonad_test_support::xvfb::Xvfb;

/// The role test's path, as libtest's `--exact` takes it.
const ROLE: &str = "role_the_wm";

/// How many windows open, one at a time: each brings a manage cycle.
const WINDOWS: usize = 20;

/// The most a cycle may take at the median. Measured here (2026-12-25):
/// before #570's fix the median was 4 to 6 ms and the shortest cycle
/// 2.3 ms, a frame of the software renderer; after it, 0.05 ms. With the
/// test and eight busy processes on four cores, 17 to 20 ms before the fix
/// and 0.3 ms after it. A slower machine draws its frames slower too, so
/// the pre-fix cycles only grow. The test runs with no other test beside
/// it (`.config/nextest.toml`).
const MEDIAN_MOST_US: u64 = 1_000;

/// How long a start or a reply may take: far above what each takes, and
/// all of them together below the harness's 30 s for a `waits_` test.
const WAIT: Duration = Duration::from_secs(10);

/// The WM, when the test starts this binary as one; else nothing.
#[test]
#[ignore = "the test's WM: the test starts this binary again to run it"]
fn role_the_wm() {
    let _played = serve_as_wm();
}

/// Send `request` on `control` and return its reply.
#[track_caller]
fn ask(control: &mut Control, request: &serde_json::Value) -> serde_json::Value {
    control.ask_waiting(&request.to_string(), WAIT)
}

/// The round trip of each manage cycle in the session log `file`, in
/// microseconds, oldest first.
#[track_caller]
fn cycle_times(file: &Path) -> Vec<u64> {
    let text = assert_ok!("the session log", std::fs::read_to_string(file));
    let mut times = Vec::new();
    for line in text.lines() {
        let stored = assert_ok!("a line of the session log", read_line(line));
        let draft = stored.record.draft();
        if draft.target.as_str() != "comp.wm.cycle" {
            continue;
        }
        for (name, value) in &draft.fields {
            if let ("took_us", Value::Uint(took)) = (name.as_str(), value) {
                times.push(*took);
            }
        }
    }
    times
}

#[test]
fn waits_the_nested_compositor_reads_the_wm_answer_between_frames() {
    let xvfb = Xvfb::start(WAIT);
    let scratch = assert_ok!("a scratch folder", tempfile::tempdir());
    let state = scratch.path().join("state");
    let wm = FakeWmProgram::this_test(ROLE, &scratch.path().join("pids")).command_under_child();
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command
            .arg("--nested")
            .arg("--wm")
            .arg(&wm.program)
            .args(&wm.args)
            .env("DISPLAY", xvfb.display())
            .env("XDG_STATE_HOME", &state)
            .env("LIBGL_ALWAYS_SOFTWARE", "1");
    });
    let socket = compositor.socket(WAIT);
    let mut control = Control::connect(&socket);
    // The control socket listens before the window opens: a compositor
    // whose window cannot open drops the connection, and its stderr says
    // why.
    let set = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ask(
            &mut control,
            &json!({"request": "log-level", "set": "comp.wm.cycle=debug"}),
        )
    }))
    .unwrap_or_else(|_| {
        let status = compositor.wait();
        panic!(
            "the compositor went away ({status:?}); its stderr:\n{}\nXvfb's stderr:\n{}\nLD_LIBRARY_PATH set: {}",
            compositor.stderr(),
            xvfb.stderr(),
            std::env::var_os("LD_LIBRARY_PATH").is_some()
        )
    });
    assert_eq!(set["reply"], "log-level", "{set}");

    // The Wayland socket sits in the runtime folder, named as the control
    // socket is without its extension.
    let wayland: PathBuf = assert_ok!(
        "the runtime folder",
        socket
            .parent()
            .and_then(Path::parent)
            .zip(socket.file_stem())
            .map(|(runtime, name)| runtime.join(name))
            .ok_or("the control socket's path has no runtime folder")
    );
    let mut client = Client::connect_to(&wayland);
    let settled = json!({"request": "settled"});
    for _ in 0..WINDOWS {
        client.open_drawn_window((640, 480));
        assert_eq!(ask(&mut control, &settled), json!({"reply": "settled"}));
    }
    // The last window's frame comes with the next frame drawn.
    client.wait_until(WAIT, |seen| seen.frames >= WINDOWS);
    let frames = client.seen().frames;
    assert_eq!(
        ask(&mut control, &json!({"request": "quit"}))["reply"],
        "quit"
    );
    let status = assert_ok!("the compositor's exit", compositor.wait());
    assert_that(
        &hint!("the compositor's exit, with its stderr").with(compositor.stderr()),
        &hint!("success"),
        &status,
        std::process::ExitStatus::success,
    );

    assert_that(
        &hint!("the frame callbacks the windows got"),
        &hint!("one or more for each window"),
        &frames,
        |frames| *frames >= WINDOWS,
    );
    let mut times = cycle_times(&state.join("wmonad/logs/latest.jsonl"));
    assert_that(
        &hint!("the manage cycles the compositor logged"),
        &hint!("one or more for each window"),
        &times.len(),
        |count| *count >= WINDOWS,
    );
    times.sort_unstable();
    let median = times[times.len() / 2];
    assert_that(
        &hint!("the median cycle, in microseconds, of").with(format_args!("{times:?}")),
        &hint!("under 1 ms: the WM's answer read between frames, not after one"),
        &median,
        |median| *median < MEDIAN_MOST_US,
    );
}
