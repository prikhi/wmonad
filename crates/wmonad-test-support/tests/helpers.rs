//! The helpers' own behavior, where the tests that use them would not
//! notice a fault: a deadline that never fires, a clock clone that does not
//! share its time, a key code off by one.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixListener;
use std::panic;
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::Duration;

use jiff::Timestamp;
use serde_json::json;
use tempfile::TempDir;
use test_assert::{assert_contains, assert_err, assert_ok, assert_some};
use wmonad_comp::log::Clock as _;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::Control;
use wmonad_test_support::fs::{make_dir, mode};
use wmonad_test_support::keys::{A, ENTER, Key, LEFT_CTRL, LEFT_META, LEFT_SHIFT, Q};
use wmonad_test_support::turns::{until_filled, until_filled_within};

/// A control socket in a scratch folder that nothing has connected to yet.
struct Listening {
    /// The scratch folder, kept so that the socket's path stays.
    _dir: TempDir,
    path: PathBuf,
    listener: UnixListener,
}

impl Listening {
    fn start() -> Self {
        let dir = assert_ok!("the scratch folder", tempfile::tempdir());
        let path = dir.path().join("control.sock");
        let listener = assert_ok!("the listening socket", UnixListener::bind(&path));
        Self {
            _dir: dir,
            path,
            listener,
        }
    }

    /// A peer on its own thread: it takes one client, reads one request
    /// line, writes `answer` and closes. It returns the line it read.
    fn answering(&self, answer: &'static [u8]) -> JoinHandle<String> {
        let listener = assert_ok!("a second handle on the socket", self.listener.try_clone());
        std::thread::spawn(move || {
            let (stream, _) = assert_ok!("the client the peer takes", listener.accept());
            let mut line = String::new();
            assert_ok!(
                "the request the peer reads",
                BufReader::new(&stream).read_line(&mut line)
            );
            assert_ok!("the answer the peer writes", (&stream).write_all(answer));
            line
        })
    }
}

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
    let socket = Listening::start();
    let server = socket.answering(b"{\"reply\":\"version\"}\n");
    let mut control = Control::connect(&socket.path);
    let reply = control.ask_waiting(r#"{"request":"version"}"#, Duration::from_secs(10));
    assert_eq!(reply, json!({"reply": "version"}));
    assert_eq!(
        server.join().expect("the server ran"),
        "{\"request\":\"version\"}\n"
    );
}

#[test]
fn waits_ask_waiting_fails_at_its_deadline_with_what_arrived() {
    let socket = Listening::start();
    let mut control = Control::connect(&socket.path);
    let (stream, _) = socket.listener.accept().expect("accept");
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
    let socket = Listening::start();
    let server = socket.answering(b"{\"rep");
    let mut control = Control::connect(&socket.path);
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
    let taken = until_filled("third turn", &mut None, |slot| {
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
            until_filled_within(Duration::ZERO, "start", &mut None::<()>, |_| {});
        })
    );
    let message = assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    );
    assert_contains!("the failure's message", "no start after 0 turns", message);
}
