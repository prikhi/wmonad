//! Test support shared by the compositor's test binaries, in
//! `wmonad-comp` and `wmonad-compositor`: a dev-dependency of each, so it
//! compiles once and a helper only some binaries use is no dead code.
//!
//! Only integration tests (`tests/`) may use it: a unit test inside
//! `wmonad-comp` would see a second copy of that crate's types.
//!
//! It holds wmonad's own support: a scripted source of bytes, a Wayland
//! client of the headless compositor, a client program started on it, the
//! headless control fixture and
//! its client, the compositor binary run headless and
//! the wait for its socket, `wmonad msg` run against it, a fake clock,
//! the log capture, a session's log
//! file, the records and lines the log's format tests compare, a sink and a
//! follower that report what the log hub gives them, key codes, private
//! folders, FIFOs, a socket folder that does not grow with `TMPDIR` and socket
//! paths checked against the cap, a child-process guard, a command with a
//! cleared environment, a
//! fake WM with the session start it gets, the log records it sends and the
//! filters it is sent, a test binary started again as a WM that answers
//! every cycle, a compositor session on a fake WM with the window
//! events and commands the tests build for it, a fake front door that
//! answers the rebuild's `build --json`, the real front door on folders of
//! the test's own, a virtual X server for the nested compositor's window
//! and the clipboard errors winit logs on it,
//! and modes that answer each
//! cycle on time, late, out of order, wrongly or never, a driver that
//! turns an event loop until a result arrives, a runner that gives a
//! wait a thread and a deadline of its own, and a catcher that records
//! the place of a caught panic. A helper about one module's
//! own logic stays in that module's tests (`docs/agents/testing.md`).

#![forbid(unsafe_code)]
#![expect(
    clippy::expect_used,
    reason = "test support fails loudly: a setup that fails is a failed test"
)]

pub mod binary;
pub mod build;
pub mod bytes;
pub mod client;
pub mod clock;
pub mod control;
pub mod fs;
pub mod keys;
pub mod log;
pub mod panic;
pub mod process;
pub mod socket;
pub mod tap;
pub mod trace;
pub mod turns;
pub mod wm;
pub mod xvfb;
