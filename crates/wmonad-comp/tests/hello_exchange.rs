//! The compositor runs the WM's hello in its event loop: it answers a
//! hello, refuses one it shares no major with, and fails a start whose
//! hello is late, cut short or not a hello. A fake WM plays the other end.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::io::{ErrorKind, Write as _};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use smithay::reexports::calloop::EventLoop;
use test_assert::{assert_matches, assert_none, assert_that};
use wmonad_comp::wm::exchange::{HelloEnd, HelloFailure, exchange};
use wmonad_comp::wm::hello::{HelloError, ours};
use wmonad_proto::frame::FrameError;
use wmonad_proto::generated::session::{
    Clock, HelloAck, HelloVersion, SessionStart, SessionStartFacts,
};
use wmonad_test_support::wm::{FakeAnswer, FakeWm};

/// How long a test drives the event loop before it gives up.
const GIVE_UP: Duration = Duration::from_secs(10);

/// A deadline no test reaches.
fn far() -> Instant {
    Instant::now() + Duration::from_secs(3600)
}

const fn v(major: u32, max_minor: u32) -> HelloVersion {
    HelloVersion { major, max_minor }
}

const fn start() -> SessionStart {
    SessionStart {
        rng_seed: 7,
        spawn: 1,
        facts: SessionStartFacts {
            nested: true,
            xwayland: false,
        },
        clock: Clock {
            monotonic: 2000,
            unix: 1_766_000_000_000,
        },
    }
}

/// A hello in flight on an event loop of its own.
struct Run {
    event_loop: EventLoop<'static, Option<HelloEnd>>,
    end: Option<HelloEnd>,
}

impl Run {
    /// Start the hello on `socket`, late at `deadline`.
    #[track_caller]
    fn start(socket: UnixStream, deadline: Instant) -> Self {
        let event_loop = EventLoop::try_new().expect("make an event loop");
        exchange(
            &event_loop.handle(),
            socket,
            ours(),
            start(),
            deadline,
            |end, slot: &mut Option<HelloEnd>| *slot = Some(end),
        )
        .expect("start the hello");
        Self {
            event_loop,
            end: None,
        }
    }

    /// Dispatch once, without waiting.
    #[track_caller]
    fn turn(&mut self) {
        self.event_loop
            .dispatch(Some(Duration::ZERO), &mut self.end)
            .expect("dispatch");
    }

    /// Dispatch until the hello ends, and how it ended.
    #[track_caller]
    fn until_end(mut self) -> HelloEnd {
        let give_up = Instant::now() + GIVE_UP;
        let mut turns = 0;
        while self.end.is_none() {
            assert!(
                Instant::now() < give_up,
                "the hello did not end after {turns} dispatches"
            );
            self.event_loop
                .dispatch(Some(Duration::from_millis(100)), &mut self.end)
                .expect("dispatch");
            turns += 1;
        }
        self.end.take().expect("the end")
    }
}

#[test]
fn waits_a_hello_is_answered_and_the_socket_handed_on() {
    let (socket, mut wm) = FakeWm::pair();
    let mut sent = FakeWm::hello_bytes(vec![v(1, 0)]);
    sent.extend(b"after");
    wm.send(&sent);
    let agreed = assert_matches!(
        "the end of a hello with bytes after it",
        Run::start(socket, far()).until_end(),
        HelloEnd::Agreed(agreed) => agreed
    );
    assert_eq!(agreed.ack, HelloAck { major: 1, minor: 0 });
    assert_eq!(agreed.rest, b"after");
    assert_eq!(
        wm.read_answer(),
        FakeAnswer::Ack(HelloAck { major: 1, minor: 0 }, start())
    );
    // The socket handed on is the WM's: what goes in comes out there.
    let mut handed = &agreed.socket;
    std::io::Write::write_all(&mut handed, b"x").expect("write on the handed socket");
    assert_eq!(wm.read_bytes(1), b"x");
}

#[test]
fn waits_a_hello_in_pieces_is_read_whole() {
    let (socket, mut wm) = FakeWm::pair();
    let sent = FakeWm::hello_bytes(vec![v(1, 0)]);
    let mut run = Run::start(socket, far());
    for byte in &sent[..sent.len() - 1] {
        wm.send(&[*byte]);
        run.turn();
        assert_none!("the hello's end before its last byte", run.end.as_ref());
    }
    wm.send(&sent[sent.len() - 1..]);
    assert_matches!(
        "the end of a hello sent in pieces",
        run.until_end(),
        HelloEnd::Agreed(_)
    );
}

#[test]
fn waits_no_shared_major_is_refused_and_the_socket_closed() {
    let (socket, mut wm) = FakeWm::pair();
    wm.send(&FakeWm::hello_bytes(vec![v(2, 0)]));
    let refused = assert_matches!(
        "the end of a hello that shares no major",
        Run::start(socket, far()).until_end(),
        HelloEnd::Refused(refused) => refused
    );
    assert_eq!(wm.read_answer(), FakeAnswer::Refused(refused));
    wm.read_end();
}

#[test]
fn waits_no_hello_by_the_deadline_is_a_failed_start() {
    let (socket, mut wm) = FakeWm::pair();
    let end = Run::start(socket, Instant::now()).until_end();
    assert_matches!(
        "the end of a hello that never came",
        end,
        HelloEnd::Failed(HelloFailure::Late)
    );
    wm.read_end();
}

#[test]
fn waits_a_wm_that_closes_first_is_a_failed_start() {
    let (socket, mut wm) = FakeWm::pair();
    let sent = FakeWm::hello_bytes(vec![v(1, 0)]);
    wm.send(&sent[..3]);
    wm.close();
    let end = Run::start(socket, far()).until_end();
    assert_matches!(
        "the end of a hello cut short by a close",
        end,
        HelloEnd::Failed(HelloFailure::Closed)
    );
    wm.read_end();
}

#[test]
fn waits_a_stream_that_is_not_a_hello_is_a_failed_start() {
    let (socket, mut wm) = FakeWm::pair();
    wm.send(b"wmnx");
    let end = Run::start(socket, far()).until_end();
    assert_matches!(
        "the end of a stream with another magic",
        end,
        HelloEnd::Failed(HelloFailure::Hello(HelloError::Frame(
            FrameError::BadMagic(_)
        )))
    );
    wm.read_end();
}

#[test]
fn waits_a_hello_longer_than_one_read_is_read_whole() {
    let (socket, mut wm) = FakeWm::pair();
    // Over 4096 bytes, more than one read of the compositor takes, sent at
    // once: one readiness edge must be read to its end.
    let versions: Vec<HelloVersion> = (1..=2000).map(|major| v(major, 0)).collect();
    let sent = FakeWm::hello_bytes(versions);
    assert_that!(
        "the length of the hello's bytes",
        "more than three reads of 4096 bytes",
        &sent.len(),
        |len| *len > 3 * 4096
    );
    wm.send(&sent);
    let end = Run::start(socket, far()).until_end();
    assert_matches!(
        "the end of a hello longer than one read",
        end,
        HelloEnd::Agreed(_)
    );
}

/// Fill the compositor's sending side of `socket` until it would block,
/// and say how many bytes it took.
#[track_caller]
fn fill(socket: &UnixStream) -> usize {
    socket.set_nonblocking(true).expect("non-blocking");
    let chunk = [0; 4096];
    let mut written = 0;
    loop {
        match (&*socket).write(&chunk) {
            Ok(count) => written += count,
            Err(err) if err.kind() == ErrorKind::WouldBlock => return written,
            Err(err) => panic!("fill the socket: {err}"),
        }
    }
}

#[test]
fn waits_an_answer_waits_until_the_wm_reads() {
    let (socket, mut wm) = FakeWm::pair();
    let filler = fill(&socket);
    wm.send(&FakeWm::hello_bytes(vec![v(1, 0)]));
    let mut run = Run::start(socket, far());
    for _ in 0..3 {
        run.turn();
    }
    assert_none!(
        "the hello's end while its answer is unwritten",
        run.end.as_ref()
    );
    assert_eq!(wm.read_bytes(filler).len(), filler);
    assert_matches!(
        "the end of a hello once the WM reads",
        run.until_end(),
        HelloEnd::Agreed(_)
    );
    assert_eq!(
        wm.read_answer(),
        FakeAnswer::Ack(HelloAck { major: 1, minor: 0 }, start())
    );
}

#[test]
fn waits_an_answer_unread_by_the_deadline_is_a_failed_start() {
    let (socket, mut wm) = FakeWm::pair();
    fill(&socket);
    wm.send(&FakeWm::hello_bytes(vec![v(1, 0)]));
    let end = Run::start(socket, Instant::now()).until_end();
    // Which of the two comes first in one dispatch is calloop's choice, so
    // the hello is late or its answer unread; never agreed.
    assert_matches!(
        "the end of a hello whose answer stays unread",
        end,
        HelloEnd::Failed(HelloFailure::Unread | HelloFailure::Late)
    );
}
