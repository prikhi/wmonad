//! The compositor runs the WM's hello in its event loop: it answers a
//! hello, refuses one it shares no major with, and fails a start whose
//! hello is late, cut short or not a hello. A fake WM plays the other end.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::io::{ErrorKind, Write as _};
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;

use smithay::reexports::calloop::EventLoop;
use test_assert::{assert_matches, assert_none, assert_that};
use wmonad_comp::chords::ReservedChords;
use wmonad_comp::wm::exchange::{HelloEnd, HelloFailure, HelloSide, exchange};
use wmonad_comp::wm::hello::{HelloError, ours};
use wmonad_comp::wm::tap::NoTap;
use wmonad_proto::frame::FrameError;
use wmonad_proto::generated::session::{Hello, HelloAck, HelloVersion};
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::{FakeAnswer, FakeWm, session_start, version as v};

/// A clock at the Unix epoch, with monotonic time zero.
fn clock() -> FakeClock {
    FakeClock::at(Timestamp::UNIX_EPOCH)
}

/// A deadline no test reaches: an hour past the fake clock's start.
const FAR: Duration = Duration::from_secs(3600);

/// A hello in flight on an event loop of its own.
struct Run {
    event_loop: EventLoop<'static, Option<HelloEnd>>,
    end: Option<HelloEnd>,
}

impl Run {
    /// Start the hello on `socket`, late at `deadline` on `clock`.
    #[track_caller]
    fn start(socket: UnixStream, clock: FakeClock, deadline: Duration) -> Self {
        let event_loop = EventLoop::try_new().expect("make an event loop");
        let clock: Arc<dyn wmonad_comp::clock::Clock> = Arc::new(clock);
        exchange(
            &event_loop.handle(),
            socket,
            HelloSide {
                ours: ours(),
                start: session_start(),
                tap: Rc::new(NoTap),
                chords: ReservedChords::default(),
            },
            &clock,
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
        let event_loop = &mut self.event_loop;
        until_filled("end of the hello", &mut self.end, |end| {
            event_loop
                .dispatch(Some(Duration::from_millis(100)), end)
                .expect("dispatch");
        })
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
        Run::start(socket, clock(), FAR).until_end(),
        HelloEnd::Agreed(agreed) => agreed
    );
    assert_eq!(agreed.ack, HelloAck { major: 1, minor: 0 });
    assert_none!("the build of a hello that names none", agreed.build);
    assert_eq!(agreed.rest, b"after");
    assert_eq!(
        wm.read_answer(),
        FakeAnswer::Ack(HelloAck { major: 1, minor: 0 }, session_start())
    );
    // The socket handed on is the WM's: what goes in comes out there.
    let mut handed = &agreed.socket;
    std::io::Write::write_all(&mut handed, b"x").expect("write on the handed socket");
    assert_eq!(wm.read_bytes(1), b"x");
}

#[test]
fn waits_the_agreement_keeps_the_build_the_hello_names() {
    let (socket, mut wm) = FakeWm::pair();
    wm.send(&FakeWm::hello_bytes_of(&Hello {
        versions: vec![v(1, 0)],
        build: Some("wmonad 0.1.0 (abc123)".to_owned()),
    }));
    let agreed = assert_matches!(
        "the end of a hello that names its build",
        Run::start(socket, clock(), FAR).until_end(),
        HelloEnd::Agreed(agreed) => agreed
    );
    assert_eq!(agreed.build.as_deref(), Some("wmonad 0.1.0 (abc123)"));
}

#[test]
fn waits_a_hello_in_pieces_is_read_whole() {
    let (socket, mut wm) = FakeWm::pair();
    let sent = FakeWm::hello_bytes(vec![v(1, 0)]);
    let mut run = Run::start(socket, clock(), FAR);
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
        Run::start(socket, clock(), FAR).until_end(),
        HelloEnd::Refused(refused) => refused
    );
    assert_eq!(wm.read_answer(), FakeAnswer::Refused(refused));
    wm.read_end();
}

#[test]
fn waits_no_hello_by_the_deadline_is_a_failed_start() {
    let (socket, mut wm) = FakeWm::pair();
    let end = Run::start(socket, clock(), Duration::ZERO).until_end();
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
    let end = Run::start(socket, clock(), FAR).until_end();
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
    let end = Run::start(socket, clock(), FAR).until_end();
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
    let end = Run::start(socket, clock(), FAR).until_end();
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
    let mut run = Run::start(socket, clock(), FAR);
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
        FakeAnswer::Ack(HelloAck { major: 1, minor: 0 }, session_start())
    );
}

/// Advance `clock` to a millisecond short of the 1 s deadline, turn
/// and assert the hello still waits, then advance the last
/// millisecond and turn.
#[track_caller]
fn short_then_at(run: &mut Run, clock: &FakeClock) {
    clock.advance(Duration::from_millis(999));
    run.turn();
    assert_none!(
        "the hello's end a millisecond short of the deadline",
        run.end.as_ref()
    );
    clock.advance(Duration::from_millis(1));
    run.turn();
}

#[test]
fn waits_no_hello_a_millisecond_short_of_the_deadline_waits_and_at_it_is_late() {
    let (socket, mut wm) = FakeWm::pair();
    let clock = clock();
    let mut run = Run::start(socket, clock.clone(), Duration::from_secs(1));
    run.turn();
    assert_none!("the hello's end before the deadline", run.end.as_ref());
    short_then_at(&mut run, &clock);
    assert_matches!(
        "the end of a hello that never came by the deadline",
        run.end,
        Some(HelloEnd::Failed(HelloFailure::Late))
    );
    wm.read_end();
}

#[test]
fn waits_an_answer_a_millisecond_short_of_the_deadline_waits_and_at_it_is_unread() {
    let (socket, mut wm) = FakeWm::pair();
    fill(&socket);
    wm.send(&FakeWm::hello_bytes(vec![v(1, 0)]));
    let clock = clock();
    let mut run = Run::start(socket, clock.clone(), Duration::from_secs(1));
    for _ in 0..3 {
        run.turn();
    }
    assert_none!(
        "the hello's end while its answer is unwritten",
        run.end.as_ref()
    );
    short_then_at(&mut run, &clock);
    assert_matches!(
        "the end of a hello whose answer stays unread by the deadline",
        run.end,
        Some(HelloEnd::Failed(HelloFailure::Unread))
    );
}
