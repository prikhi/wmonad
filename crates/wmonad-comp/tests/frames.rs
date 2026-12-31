//! Frame callbacks carry the compositor's clock, not Smithay's: on
//! a fake clock moved to a known time, the `done` a test client
//! receives carries that time in milliseconds, and moving the clock
//! moves it (`crates/wmonad-comp/src/protocols/presentation.rs`).

#![expect(
    clippy::expect_used,
    reason = "the test client's helpers are test code and should fail loudly"
)]

use std::time::Duration;

use wmonad_comp::headless::Headless;
use wmonad_test_support::client::Client;
use wmonad_test_support::clock::FakeClock;

#[test]
fn a_frame_callback_carries_the_compositor_clock_in_milliseconds() {
    let clock = FakeClock::at(jiff::Timestamp::UNIX_EPOCH);
    let mut headless = Headless::with_clock(1, clock.clone()).expect("headless");
    let mut client = Client::connect(&mut headless);
    clock.advance(Duration::from_millis(2500));
    let window = client.open_drawn_app(&mut headless, "term", (100, 100));
    headless.send_frames();
    client.exchange(&mut headless);
    assert_eq!(client.seen().frame_times, [2500]);

    // Moving the clock moves the next frame's time.
    clock.advance(Duration::from_millis(1500));
    client.draw_at_size(&mut headless, &window, (100, 100));
    headless.send_frames();
    client.exchange(&mut headless);
    assert_eq!(client.seen().frame_times, [2500, 4000]);
}
