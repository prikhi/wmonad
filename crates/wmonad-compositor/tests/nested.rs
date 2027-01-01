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

use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use serde_json::json;
use test_assert::{assert_ok, assert_some, assert_that, hint};
use wayland_protocols::wp::presentation_time::client::wp_presentation;
use wmonad_comp::log::{Draft, Level, Value};
use wmonad_test_support::binary::{Binary, START_DEADLINE, wayland_socket};
use wmonad_test_support::client::{Client, DrawnWindow};
use wmonad_test_support::clock::Budget;
use wmonad_test_support::control::Control;
use wmonad_test_support::log::{field, read_session_log, session_log_file};
use wmonad_test_support::wm::FakeWmProgram;
use wmonad_test_support::wm::modes::serve_as_wm;
use wmonad_test_support::xvfb::{Xvfb, is_clipboard_error};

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

/// How long a start, a reply or a Wayland round trip may take: far above
/// what each takes. Each wait is cut to what is left of the test's
/// [`Budget`]. Those waits and the exit wait after a failed one end below
/// the harness's 30 s for a `waits_` test.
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
/// and return its reply, waiting as `budget` allows. A wait that fails
/// reports the compositor's state and stderr, then the host's.
#[track_caller]
fn ask(
    compositor: &mut Binary,
    host: &Host,
    budget: &Budget,
    control: &mut Control,
    request: &serde_json::Value,
) -> serde_json::Value {
    compositor.ask_waiting(
        control,
        &request.to_string(),
        budget.up_to(WAIT),
        Budget::exit(EXIT_WAIT),
        || host_note(host),
    )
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
    /// wmonad's own compositor, headless, as a Wayland host, with its
    /// control socket.
    Wayland(Binary, PathBuf),
}

impl Host {
    /// Point the nested compositor's `command` at this host, and at no
    /// other display.
    fn show_on(&self, command: &mut Command) {
        match self {
            Self::X11(xvfb) => {
                command.env("DISPLAY", xvfb.display());
            }
            Self::Wayland(_, socket) => {
                command
                    .env("WAYLAND_DISPLAY", wayland_socket(socket))
                    .env_remove("DISPLAY");
            }
        }
    }

    /// Check that the nested window opened on this host. Only wmonad's own
    /// host can say which windows it holds; Xvfb's cannot open elsewhere,
    /// with no other display set. It waits as `budget` allows.
    #[track_caller]
    fn holds_the_nested_window(&mut self, budget: &Budget) {
        if let Self::Wayland(host, socket) = self {
            let mut control = Control::connect(socket);
            let state = host.ask_waiting(
                &mut control,
                &json!({"request": "dump-state"}).to_string(),
                budget.up_to(WAIT),
                Budget::exit(EXIT_WAIT),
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
            Self::Wayland(host, _) => host.stderr(),
        }
    }
}

#[test]
fn waits_on_x11_the_nested_compositor_reads_the_wm_answer_between_frames() {
    let budget = Budget::start();
    let host = Host::X11(Xvfb::start(budget.up_to(WAIT)));
    reads_the_wm_answer_between_frames(host, &budget);
}

#[test]
fn waits_on_wayland_the_nested_compositor_reads_the_wm_answer_between_frames() {
    let budget = Budget::start();
    let (host, socket) = Binary::headless(env!("CARGO_BIN_EXE_wmonad-compositor"), &budget);
    reads_the_wm_answer_between_frames(Host::Wayland(host, socket), &budget);
}

/// Draw two more frames of `window`, one after the other, each with its
/// presentation feedback, and check that the second's refresh count is
/// past the first's, as the nested frame timer keeps them a period apart.
/// It waits as `budget` allows; a failed wait says which frame it was,
/// with `compositor`'s stderr.
#[track_caller]
fn two_frames_count_refreshes_apart(
    compositor: &mut Binary,
    host: &Host,
    client: &mut Client,
    window: &DrawnWindow,
    budget: &Budget,
) {
    let presentation: wp_presentation::WpPresentation = client.bind("wp_presentation");
    let mut counts = Vec::new();
    for count in 1..=2 {
        let _feedback = presentation.feedback(&window.surface, &client.queue_handle(), ());
        client.draw_next_frame(window);
        compositor.with_failure_report(
            Budget::exit(EXIT_WAIT),
            || {
                format!(
                    "waiting for the presentation of extra frame {count} of 2\n{}",
                    host_note(host)
                )
            },
            || client.wait_until(budget.up_to(WAIT), |seen| seen.presented >= count),
        );
        let frame = assert_some(&hint!("the presented frame"), client.seen().last_presented);
        counts.push(frame.seq);
    }
    assert_that(
        &hint!("the two frames' refresh counts").with(format_args!("{counts:?}")),
        &hint!("the later one past the first"),
        &counts,
        |counts| counts[1] > counts[0],
    );
}

/// Open [`WINDOWS`] windows of `client` on `compositor`, which runs on
/// `host`, one at a time, each with the manage cycle it brings settled,
/// and return the last. Each window's round trips and each `settled` wait
/// as `budget` allows; a failed round trip says how many windows were
/// open before it.
#[track_caller]
fn open_windows(
    compositor: &mut Binary,
    host: &Host,
    budget: &Budget,
    control: &mut Control,
    client: &mut Client,
) -> DrawnWindow {
    let settled = json!({"request": "settled"});
    let mut last = None;
    for opened in 0..WINDOWS {
        last = Some(compositor.with_failure_report(
            Budget::exit(EXIT_WAIT),
            || {
                format!(
                    "windows open before this one: {opened} of {WINDOWS}\n{}",
                    host_note(host)
                )
            },
            || client.open_drawn_window((640, 480), budget.up_to(WAIT)),
        ));
        assert_eq!(
            ask(compositor, host, budget, control, &settled),
            json!({"reply": "settled"})
        );
    }
    assert_some(&hint!("the last window"), last)
}

/// Open the nested compositor on `host` with this binary as its WM, open
/// windows one at a time, and check from its session log that the WM's
/// answers were read between frames and that it drew, and that two more
/// frames of the last window count refreshes apart. Every wait draws
/// from `budget`, the Wayland round trips that open the windows included.
fn reads_the_wm_answer_between_frames(mut host: Host, budget: &Budget) {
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
    // The control socket appears only once the window is open and the
    // event loop that answers it runs, so this wait takes the whole start.
    // A compositor whose window cannot open exits first, and the wait
    // fails with its stderr.
    let socket = compositor.socket(budget.up_to(START_DEADLINE));
    let mut control = Control::connect(&socket);
    let set = ask(
        &mut compositor,
        &host,
        budget,
        &mut control,
        &json!({"request": "log-level", "set": "comp.wm.cycle=debug,comp.nested=trace"}),
    );
    assert_eq!(set["reply"], "log-level", "{set}");

    let mut client = compositor.connect_waiting(
        &wayland_socket(&socket),
        budget.up_to(WAIT),
        Budget::exit(EXIT_WAIT),
        || host_note(&host),
    );
    let window = open_windows(&mut compositor, &host, budget, &mut control, &mut client);
    // The last window's frame comes with the next frame drawn.
    compositor.with_failure_report(
        Budget::exit(EXIT_WAIT),
        || {
            format!(
                "all {WINDOWS} windows open; waiting for a frame callback of each\n{}",
                host_note(&host)
            )
        },
        || client.wait_until(budget.up_to(WAIT), |seen| seen.frames >= WINDOWS),
    );
    let frames = client.seen().frames;
    // The two frames below draw without the trace, so their quick draws
    // stay out of the draw times checked against the cycles below.
    let quiet = json!({"request": "log-level", "set": "comp.wm.cycle=debug,comp.nested=info"});
    assert_eq!(
        ask(&mut compositor, &host, budget, &mut control, &quiet)["reply"],
        "log-level"
    );
    two_frames_count_refreshes_apart(&mut compositor, &host, &mut client, &window, budget);
    host.holds_the_nested_window(budget);
    assert_eq!(
        ask(
            &mut compositor,
            &host,
            budget,
            &mut control,
            &json!({"request": "quit"})
        )["reply"],
        "quit"
    );
    let exited = compositor.exited_within(budget.up_to(WAIT));
    let status = assert_some(
        &hint!("the compositor's exit after quit, within the budget, with its stderr")
            .with(compositor.stderr()),
        exited,
    );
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
    // winit's clipboard errors on Xvfb are no fault of the compositor's.
    // Its other errors still count.
    let errors: Vec<(&str, &str)> = records
        .iter()
        .filter(|draft| draft.level == Level::Error && !is_clipboard_error(draft))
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
