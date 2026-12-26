//! The compositor binary, headless, tells its clients when a frame has
//! passed, as a real output's repaint does: a client that asks for a frame
//! callback gets one, again and again, so a client that waits for one
//! before it draws its next frame keeps drawing.

use std::time::Duration;

use wmonad_test_support::binary::{Binary, wayland_socket};
use wmonad_test_support::client::Client;

/// How long the compositor may take to listen, and the client to see each
/// frame. The three waits together stay below the harness's 30 s for a
/// `waits_` test, so a stall reports itself.
const WAIT: Duration = Duration::from_secs(5);

#[test]
fn waits_a_headless_client_gets_a_frame_callback_for_each_frame_it_asks_for() {
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command.args(["--headless", "1"]);
    });
    let socket = compositor.socket(WAIT);
    let mut client = Client::connect_to(&wayland_socket(&socket));
    let window = client.open_drawn_window((640, 480));
    client.wait_until(WAIT, |seen| seen.frames >= 1);
    // A second frame, asked for once the first came, as a client that
    // draws each frame when the last was shown does.
    client.draw_next_frame(&window);
    client.wait_until(WAIT, |seen| seen.frames >= 2);
}
