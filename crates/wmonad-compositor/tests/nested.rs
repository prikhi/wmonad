//! The nested backend in a real window, with Mesa's software renderer
//! (#570, #595): on Xvfb, an X11 host, and on wmonad's own headless
//! compositor, a Wayland host. Its event loop must serve the WM between
//! frames: a manage cycle's round trip, which the compositor logs as
//! `comp.wm.cycle` at debug, measures the WM and the socket, not frames.
//! Before #570's fix the loop went from frame to frame, and a cycle took
//! a frame or more. Each window asks for a frame callback, so the test
//! also sees that the compositor drew: a run that drew nothing proves
//! nothing.
//!
//! This test binary, started again in the role test below, is the WM:
//! it answers every cycle with the column layout.

use std::process::Command;
use std::time::Duration;

use serde_json::json;
use test_assert::{assert_ok, assert_some, assert_that, hint};
use wmonad_comp::log::{Draft, Level, Value};
use wmonad_test_support::binary::{Binary, wayland_socket};
use wmonad_test_support::control::Control;
use wmonad_test_support::log::{field, read_session_log, session_log_file};
use wmonad_test_support::wm::FakeWmProgram;
use wmonad_test_support::wm::modes::serve_as_wm;
use wmonad_test_support::xvfb::Xvfb;

/// The role test's path, as libtest's `--exact` takes it.
const ROLE: &str = "role_the_wm";

/// How many windows open, one at a time: each brings a manage cycle.
const WINDOWS: usize = 20;

/// The median cycle must take less than the median frame's draw divided
/// by this. Measured here (2026-12-25), idle and with the test and 8 or 32
/// busy processes on four cores: after #570's fix the median cycle was
/// 0.003 to 0.06 of the median draw, and before it 2.0 to 2.7, since the
/// loop drew frame after frame and read the WM's answer only between them.
/// Both come from one run, so a slower or busier machine slows them alike:
/// in CI, with the fix, the median cycle was 1.6 to 3 ms, over a fixed
/// bound of 1 ms.
const DRAWS_PER_CYCLE: u64 = 2;

/// How long a start or a reply may take: far above what each takes. A
/// hang in one wait leaves the others their usual time, so the hung one
/// and the exit wait after it end below the harness's 30 s for a
/// `waits_` test.
const WAIT: Duration = Duration::from_secs(10);

/// How long a compositor whose wait failed may take to exit and say why,
/// before the test reads its stderr anyway.
const EXIT_WAIT: Duration = Duration::from_secs(5);

/// The WM, when the test starts this binary as one; else nothing.
#[test]
#[ignore = "the test's WM: the test starts this binary again to run it"]
fn role_the_wm() {
    let _played = serve_as_wm();
}

/// Send `request` on `control` to `compositor`, which runs on `host`,
/// and return its reply. A wait that fails reports the compositor's
/// state and stderr, then the host's.
#[track_caller]
fn ask(
    compositor: &mut Binary,
    host: &Host,
    control: &mut Control,
    request: &serde_json::Value,
) -> serde_json::Value {
    compositor.ask_waiting(control, &request.to_string(), WAIT, EXIT_WAIT, || {
        host_note(host)
    })
}

/// What a failed wait adds about the host: its stderr, and whether
/// `LD_LIBRARY_PATH` is set.
fn host_note(host: &Host) -> String {
    format!(
        "the host's stderr:\n{}\nLD_LIBRARY_PATH set: {}",
        host.stderr(),
        std::env::var_os("LD_LIBRARY_PATH").is_some()
    )
}

/// The `took_us` of each record among `records` that says `message`, in
/// microseconds, sorted.
fn took_us(records: &[Draft], message: &str) -> Vec<u64> {
    let mut times: Vec<u64> = records
        .iter()
        .filter(|draft| draft.message == message)
        .filter_map(|draft| match field(draft, "took_us") {
            Some(Value::Uint(took)) => Some(*took),
            _ => None,
        })
        .collect();
    times.sort_unstable();
    times
}

/// Where the nested compositor's window opens.
enum Host {
    /// An X server with no screen.
    X11(Xvfb),
    /// wmonad's own compositor, headless, as a Wayland host.
    Wayland(Binary),
}

impl Host {
    /// Point the nested compositor's `command` at this host, and at no
    /// other display.
    fn show_on(&mut self, command: &mut Command) {
        match self {
            Self::X11(xvfb) => {
                command.env("DISPLAY", xvfb.display());
            }
            Self::Wayland(host) => {
                command
                    .env("WAYLAND_DISPLAY", wayland_socket(&host.socket(WAIT)))
                    .env_remove("DISPLAY");
            }
        }
    }

    /// Check that the nested window opened on this host. Only wmonad's own
    /// host can say which windows it holds; Xvfb's cannot open elsewhere,
    /// with no other display set.
    #[track_caller]
    fn holds_the_nested_window(&mut self) {
        if let Self::Wayland(host) = self {
            let mut control = Control::connect(&host.socket(WAIT));
            let state = host.ask_waiting(
                &mut control,
                &json!({"request": "dump-state"}).to_string(),
                WAIT,
                EXIT_WAIT,
                String::new,
            );
            let titles: Vec<&serde_json::Value> = state["windows"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|window| &window["title"])
                .collect();
            assert_eq!(titles, [&json!("wmonad")], "the host's windows: {state}");
        }
    }

    /// What the host wrote to its stderr, for a failure's message.
    fn stderr(&self) -> String {
        match self {
            Self::X11(xvfb) => xvfb.stderr(),
            Self::Wayland(host) => host.stderr(),
        }
    }
}

#[test]
fn waits_on_x11_the_nested_compositor_reads_the_wm_answer_between_frames() {
    reads_the_wm_answer_between_frames(Host::X11(Xvfb::start(WAIT)));
}

#[test]
fn waits_on_wayland_the_nested_compositor_reads_the_wm_answer_between_frames() {
    let host = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command.args(["--headless", "1"]);
    });
    reads_the_wm_answer_between_frames(Host::Wayland(host));
}

/// Open the nested compositor on `host` with this binary as its WM, open
/// windows one at a time, and check from its session log that the WM's
/// answers were read between frames and that it drew.
fn reads_the_wm_answer_between_frames(mut host: Host) {
    let scratch = assert_ok!("a scratch folder", tempfile::tempdir());
    let state = scratch.path().join("state");
    let wm = FakeWmProgram::this_test(ROLE, &scratch.path().join("pids")).command_under_child();
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        host.show_on(command);
        command
            .arg("--nested")
            .arg("--wm")
            .arg(&wm.program)
            .args(&wm.args)
            .env("XDG_STATE_HOME", &state)
            .env("LIBGL_ALWAYS_SOFTWARE", "1");
    });
    let socket = compositor.socket(WAIT);
    let mut control = Control::connect(&socket);
    // The control socket listens before the window opens: a compositor
    // whose window cannot open drops the connection, and its stderr says
    // why.
    let set = ask(
        &mut compositor,
        &host,
        &mut control,
        &json!({"request": "log-level", "set": "comp.wm.cycle=debug,comp.nested=trace"}),
    );
    assert_eq!(set["reply"], "log-level", "{set}");

    let mut client = compositor.connect_waiting(&wayland_socket(&socket), WAIT, EXIT_WAIT, || {
        host_note(&host)
    });
    let settled = json!({"request": "settled"});
    for _ in 0..WINDOWS {
        client.open_drawn_window((640, 480));
        assert_eq!(
            ask(&mut compositor, &host, &mut control, &settled),
            json!({"reply": "settled"})
        );
    }
    // The last window's frame comes with the next frame drawn.
    client.wait_until(WAIT, |seen| seen.frames >= WINDOWS);
    let frames = client.seen().frames;
    host.holds_the_nested_window();
    assert_eq!(
        ask(
            &mut compositor,
            &host,
            &mut control,
            &json!({"request": "quit"})
        )["reply"],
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
    let records = read_session_log(&session_log_file(&state));
    // winit's clipboard code logs an error for each selection that has no
    // owner, and Xvfb, with no other client, owns none. Its other errors
    // still count.
    let errors: Vec<(&str, &str)> = records
        .iter()
        .filter(|draft| draft.level == Level::Error)
        .filter(|draft| {
            draft.target.as_str() != "smithay.winit_x11.data_transfer"
                || !draft.message.starts_with("Unable to request TARGETS for ")
        })
        .map(|draft| (draft.target.as_str(), draft.message.as_str()))
        .collect();
    assert_eq!(errors, Vec::new(), "the session's error records");
    let cycles = took_us(&records, "the WM answered the cycle");
    assert_that(
        &hint!("the manage cycles the compositor logged"),
        &hint!("one or more for each window"),
        &cycles.len(),
        |count| *count >= WINDOWS,
    );
    let draws = took_us(&records, "drew the nested output");
    let median_cycle = cycles[cycles.len() / 2];
    let median_draw = assert_some!("the median frame's draw", draws.get(draws.len() / 2));
    assert_that(
        &hint!("the median cycle, in microseconds, of")
            .with(format_args!("{cycles:?}, against the draws {draws:?}")),
        &hint!("under half the median draw: the answer read between frames"),
        &median_cycle,
        |median| median * DRAWS_PER_CYCLE < *median_draw,
    );
}
