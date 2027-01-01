//! The compositor binary, headless, tells its clients when a frame has
//! passed, as a real output's repaint does: a client that asks for a frame
//! callback gets one, again and again, so a client that waits for one
//! before it draws its next frame keeps drawing, and a client that asks
//! for presentation feedback hears that its frame was presented.

use std::time::Duration;

use test_assert::{assert_ok, assert_some, assert_that, hint};
use wayland_protocols::wp::presentation_time::client::wp_presentation;
use wmonad_test_support::binary::{Binary, wayland_socket};
use wmonad_test_support::client::Client;
use wmonad_test_support::clock::Budget;

/// How long the client may take to connect, to open its window with its
/// round trips, to finish any other round trip and to see each frame. A
/// failed connect, round trip, window open or frame wait then waits for
/// the compositor to exit, as long as [`Budget::exit`] of this allows,
/// so that its stderr says why. These waits and the start's wait are cut
/// to what is left of the test's [`Budget`], so with the exit wait after
/// a failed one they end below the harness's 30 s for a `waits_` test,
/// and a stall reports itself.
const WAIT: Duration = Duration::from_secs(5);

/// The compositor binary with one headless output, and a client of it,
/// once the client has seen the globals, its waits drawn from `budget`.
/// The compositor ends with the first value.
#[track_caller]
fn headless_with_client(budget: &Budget) -> (Binary, Client) {
    let (mut compositor, socket) =
        Binary::headless(env!("CARGO_BIN_EXE_wmonad-compositor"), budget);
    let client = compositor.connect_waiting(
        &wayland_socket(&socket),
        budget.up_to(WAIT),
        Budget::exit(WAIT),
        String::new,
    );
    (compositor, client)
}

#[test]
fn waits_a_headless_client_gets_a_frame_callback_for_each_frame_it_asks_for() {
    let budget = Budget::start();
    let (mut compositor, mut client) = headless_with_client(&budget);
    let window = compositor.with_failure_report(
        Budget::exit(WAIT),
        || "the client is connected; opening its window".to_owned(),
        || client.open_drawn_window((640, 480), budget.up_to(WAIT)),
    );
    compositor.with_failure_report(
        Budget::exit(WAIT),
        || "the window is open; waiting for its first frame callback".to_owned(),
        || client.wait_until(budget.up_to(WAIT), |seen| seen.frames >= 1),
    );
    // A second frame, asked for once the first came, as a client that
    // draws each frame when the last was shown does.
    client.draw_next_frame(&window);
    compositor.with_failure_report(
        Budget::exit(WAIT),
        || "one frame callback came; waiting for the second".to_owned(),
        || client.wait_until(budget.up_to(WAIT), |seen| seen.frames >= 2),
    );
}

/// Now on `CLOCK_MONOTONIC`, the clock the compositor's presentation
/// times are on.
#[expect(
    clippy::disallowed_methods,
    reason = "real time: compares with Smithay's presentation times, which move onto the compositor's clock with #56"
)]
fn monotonic_now() -> Duration {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    let secs = assert_ok!("the clock's seconds", u64::try_from(now.tv_sec));
    let nanos = assert_ok!("the clock's nanoseconds", u32::try_from(now.tv_nsec));
    Duration::new(secs, nanos)
}

#[test]
fn waits_a_headless_client_hears_when_each_frame_was_presented_on_the_monotonic_clock() {
    let budget = Budget::start();
    let (mut compositor, mut client) = headless_with_client(&budget);
    let presentation: wp_presentation::WpPresentation = client.bind("wp_presentation");
    compositor.with_failure_report(
        Budget::exit(WAIT),
        || "the client is connected; waiting for the presentation clock".to_owned(),
        || client.roundtrip_within(budget.up_to(WAIT)),
    );
    // CLOCK_MONOTONIC, as clock_gettime numbers it.
    assert_eq!(client.seen().presentation_clock, Some(1));
    let window = compositor.with_failure_report(
        Budget::exit(WAIT),
        || "the presentation clock came; opening the window".to_owned(),
        || client.open_drawn_window((640, 480), budget.up_to(WAIT)),
    );
    let mut frames = Vec::new();
    for count in 1..=2 {
        let before = monotonic_now();
        let _feedback = presentation.feedback(&window.surface, &client.queue_handle(), ());
        client.draw_next_frame(&window);
        compositor.with_failure_report(
            Budget::exit(WAIT),
            || format!("the window is open; waiting for the presentation of frame {count} of 2"),
            || client.wait_until(budget.up_to(WAIT), |seen| seen.presented >= count),
        );
        let after = monotonic_now();
        let frame = assert_some!("the presented frame", client.seen().last_presented);
        assert_that(
            &hint!("the frame's presentation time").with(format_args!("{frame:?}")),
            &hint!("between the request and its answer")
                .with(format_args!("{before:?} to {after:?}")),
            &frame.time,
            |time| (before..=after).contains(time),
        );
        // One refresh of a 60 Hz made-up output.
        assert_eq!(frame.refresh, Duration::from_nanos(16_666_666));
        frames.push(frame);
    }
    assert_that(
        &hint!("the two frames' refresh counts").with(format_args!("{frames:?}")),
        &hint!("the later one past the first"),
        &frames,
        |frames| frames[1].seq > frames[0].seq,
    );
    assert_eq!(client.seen().discarded, 0);
}
