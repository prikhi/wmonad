//! The helpers' own behavior, where the tests that use them would not
//! notice a fault: a deadline that never fires, a clock clone that does not
//! share its time, a key code off by one.

use std::os::unix::net::UnixListener;
use std::panic;
use std::time::Duration;

use jiff::Timestamp;
use serde_json::json;
use test_assert::{assert_contains, assert_err, assert_some};
use wmonad_comp::log::Clock as _;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::Control;
use wmonad_test_support::fs::{make_dir, mode};
use wmonad_test_support::keys::{A, ENTER, Key, LEFT_CTRL, LEFT_META, LEFT_SHIFT, Q};
use wmonad_test_support::turns::{until_filled, until_filled_within};

#[test]
fn a_key_is_its_evdev_code_and_its_xkb_code_eight_above() {
    // The codes of linux/input-event-codes.h.
    let evdev = [LEFT_META, LEFT_SHIFT, LEFT_CTRL, Q, A, ENTER].map(Key::evdev);
    assert_eq!(evdev, [125, 42, 29, 16, 30, 28]);
    assert_eq!((LEFT_META.xkb(), Q.xkb()), (133, 24));
}

#[test]
fn a_fake_clock_moves_both_times_for_all_its_clones() {
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let held = clock.clone();
    clock.advance(Duration::from_secs(2));
    assert_eq!(held.mono(), Duration::from_secs(2));
    assert_eq!(held.wall(), Timestamp::from_second(2).expect("in range"));
}

#[test]
fn a_folder_is_made_with_its_mode() {
    let parent = tempfile::tempdir().expect("scratch folder");
    let private = parent.path().join("private");
    let open = parent.path().join("open");
    make_dir(&private, 0o700);
    make_dir(&open, 0o755);
    assert_eq!((mode(&private), mode(&open)), (0o700, 0o755));
}

#[test]
fn waits_ask_waiting_returns_the_reply_of_another_thread() {
    let dir = tempfile::tempdir().expect("scratch folder");
    let path = dir.path().join("control.sock");
    let listener = UnixListener::bind(&path).expect("listen");
    let server = std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        let (stream, _) = listener.accept().expect("accept");
        let mut line = String::new();
        BufReader::new(&stream)
            .read_line(&mut line)
            .expect("read the request");
        (&stream)
            .write_all(b"{\"reply\":\"version\"}\n")
            .expect("answer");
        line
    });
    let mut control = Control::connect(&path);
    let reply = control.ask_waiting(r#"{"request":"version"}"#, Duration::from_secs(10));
    assert_eq!(reply, json!({"reply": "version"}));
    assert_eq!(
        server.join().expect("the server ran"),
        "{\"request\":\"version\"}\n"
    );
}

#[test]
fn waits_ask_waiting_fails_at_its_deadline_with_what_arrived() {
    let dir = tempfile::tempdir().expect("scratch folder");
    let path = dir.path().join("control.sock");
    let listener = UnixListener::bind(&path).expect("listen");
    let mut control = Control::connect(&path);
    let (stream, _) = listener.accept().expect("accept");
    std::io::Write::write_all(&mut &stream, b"{\"rep").expect("half a reply");
    let failed = assert_err!(
        "the outcome of asking when half a reply arrives",
        panic::catch_unwind(panic::AssertUnwindSafe(|| {
            control.ask_waiting(r#"{"request":"version"}"#, Duration::from_millis(50))
        }))
    );
    let message = assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    );
    assert_contains!("the failure's message", "no reply to", message);
    assert_contains!("the failure's message", r#"{\"rep"#, message);
}

#[test]
fn waits_ask_waiting_names_what_arrived_before_a_close() {
    let dir = tempfile::tempdir().expect("scratch folder");
    let path = dir.path().join("control.sock");
    let listener = UnixListener::bind(&path).expect("listen");
    let server = std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        let (stream, _) = listener.accept().expect("accept");
        let mut line = String::new();
        BufReader::new(&stream)
            .read_line(&mut line)
            .expect("read the request");
        (&stream).write_all(b"{\"rep").expect("half a reply");
    });
    let mut control = Control::connect(&path);
    let failed = assert_err!(
        "the outcome of asking when the peer closes on half a reply",
        panic::catch_unwind(panic::AssertUnwindSafe(|| {
            control.ask_waiting(r#"{"request":"version"}"#, Duration::from_secs(10))
        }))
    );
    server.join().expect("the server ran");
    let message = assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    );
    assert_contains!("the failure's message", "closed: true", message);
    assert_contains!("the failure's message", r#"{\"rep"#, message);
}

#[test]
fn until_filled_takes_what_the_turn_that_filled_the_slot_put() {
    let mut turns = 0;
    let taken = until_filled("the third turn", &mut None, |slot| {
        turns += 1;
        if turns == 3 {
            *slot = Some(turns);
        }
    });
    assert_eq!((taken, turns), (3, 3));
}

#[test]
fn until_filled_gives_up_naming_what_it_waited_for_and_its_turns() {
    let failed = assert_err!(
        "the wait for a slot no turn fills",
        panic::catch_unwind(|| {
            until_filled_within(Duration::ZERO, "the start", &mut None::<()>, |_| {})
        })
    );
    let message = assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    );
    assert_contains!(
        "the failure's message",
        "the start did not happen after 0 turns",
        message
    );
}
