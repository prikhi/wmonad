//! The compositor's side of the manage cycle on a joined WM's socket:
//! events go out in one `ManageStart`, the answer to the cycle in flight
//! comes back as commands, events during a cycle wait for the next, a late
//! answer is dropped, and a frame the WM may not send, a frame over the
//! cap, the WM closing, or a WM that reads too slowly ends the session. A
//! fake WM plays the other end.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::rc::Rc;
use std::time::Duration;

use jiff::Timestamp;
use smithay::reexports::calloop::EventLoop;
use test_assert::assert_matches;
use wmonad_comp::wm::exchange::Agreed;
use wmonad_comp::wm::session::{SessionEnd, SessionReport, WmSession};
use wmonad_comp::wm::tap::{Direction, NoTap, Tap};
use wmonad_proto::frame::{self, FrameError};
use wmonad_proto::generated::log::{Level, LogBatch, LogFilterSet, LogRecord, Threshold};
use wmonad_proto::generated::session::{
    Command, Event, FRAME_CAP, HelloAck, ManageFinish, ManageStart, SessionStart,
};
use wmonad_proto::generated::windows::{Closed, Opened, Props, Raise};
use wmonad_proto::wire::Framed as _;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::tap::RecordingTap;
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::{FakeWm, session_start};

/// What the session reported, in order.
type Reports = Vec<SessionReport>;

/// A session on one end of a socket pair, and the fake WM on the other.
struct Run {
    event_loop: EventLoop<'static, Reports>,
    session: WmSession<Reports>,
    wm: FakeWm,
    reports: Reports,
    clock: FakeClock,
}

impl Run {
    /// A session whose hello left `rest` unread.
    #[track_caller]
    fn with_rest(rest: Vec<u8>) -> Self {
        Self::tapped(rest, Rc::new(NoTap))
    }

    /// A session whose hello left `rest` unread, telling `tap` its bytes.
    #[track_caller]
    fn tapped(rest: Vec<u8>, tap: Rc<dyn Tap>) -> Self {
        let event_loop = EventLoop::try_new().expect("make an event loop");
        let (socket, wm) = FakeWm::pair();
        socket.set_nonblocking(true).expect("a non-blocking socket");
        let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
        let agreed = Agreed {
            ack: HelloAck { major: 1, minor: 0 },
            socket,
            rest,
        };
        let session = WmSession::open(
            &event_loop.handle(),
            agreed,
            clock.clone(),
            tap,
            |report, reports: &mut Reports| reports.push(report),
        )
        .expect("open the session");
        Self {
            event_loop,
            session,
            wm,
            reports: Vec::new(),
            clock,
        }
    }

    #[track_caller]
    fn new() -> Self {
        Self::with_rest(Vec::new())
    }

    /// A session that told its WM of one closed window, and that
    /// `ManageStart` as the WM read it.
    #[track_caller]
    fn started() -> (Self, ManageStart) {
        let mut run = Self::new();
        run.session.push(closed(1));
        run.turn();
        let start = run.wm.read_message();
        (run, start)
    }

    /// Dispatch once, without waiting.
    #[track_caller]
    fn turn(&mut self) {
        self.event_loop
            .dispatch(Some(Duration::ZERO), &mut self.reports)
            .expect("dispatch");
    }

    /// Dispatch until the session reported `count` times in all.
    #[track_caller]
    fn until_reports(&mut self, count: usize) {
        let Self {
            event_loop,
            reports,
            ..
        } = self;
        until_filled("report", &mut None, |done| {
            event_loop
                .dispatch(Some(Duration::from_millis(50)), reports)
                .expect("dispatch");
            if reports.len() >= count {
                *done = Some(());
            }
        });
    }

    /// The session's end, once it came, as the last report.
    #[track_caller]
    fn ended(&mut self) -> &SessionEnd {
        let Self {
            event_loop,
            reports,
            ..
        } = self;
        until_filled("end of the session", &mut None, |done| {
            if matches!(reports.last(), Some(SessionReport::Ended(_))) {
                *done = Some(());
                return;
            }
            event_loop
                .dispatch(Some(Duration::from_millis(50)), reports)
                .expect("dispatch");
        });
        assert_matches!("the last report", self.reports.last(), Some(SessionReport::Ended(why)) => why)
    }
}

/// A window whose title is `size` bytes long.
fn opened_with_title(window: u64, size: usize) -> Event {
    Event::WindowOpened(Opened {
        window,
        props: Props {
            title: "x".repeat(size),
            app_id: String::new(),
            x11: None,
        },
    })
}

const fn closed(window: u64) -> Event {
    Event::WindowClosed(Closed { window })
}

const fn raise(window: u64) -> Command {
    Command::Raise(Raise { window })
}

/// The commands of each report that carries commands.
fn commands(reports: &Reports) -> Vec<Vec<Command>> {
    let mut all = Vec::new();
    for report in reports {
        if let SessionReport::Commands { commands, .. } = report {
            all.push(commands.clone());
        }
    }
    all
}

#[test]
fn waits_events_go_out_in_one_manage_start_and_the_answer_comes_back() {
    let mut run = Run::new();
    run.clock.advance(Duration::from_millis(1500));
    run.session.push(closed(1));
    run.session.push(closed(2));
    run.turn();
    let start: ManageStart = run.wm.read_message();
    assert_eq!(
        (start.seq, start.now, start.events),
        (1, 1500, vec![closed(1), closed(2)])
    );
    run.wm.send_message(&ManageFinish {
        seq: 1,
        commands: vec![raise(1)],
    });
    run.until_reports(1);
    assert_eq!(commands(&run.reports), [vec![raise(1)]]);
    assert!(!run.session.ended(), "the session ended after one cycle");
}

#[test]
fn waits_events_during_a_cycle_go_out_together_after_its_answer() {
    let (mut run, first) = Run::started();
    run.session.push(closed(2));
    run.turn();
    run.session.push(closed(3));
    run.turn();
    run.wm.send_message(&ManageFinish {
        seq: first.seq,
        commands: Vec::new(),
    });
    run.until_reports(1);
    run.turn();
    let second: ManageStart = run.wm.read_message();
    assert_eq!((second.seq, second.events), (2, vec![closed(2), closed(3)]));
}

#[test]
fn waits_a_late_answer_is_dropped() {
    let (mut run, start) = Run::started();
    run.wm.send_message(&ManageFinish {
        seq: start.seq + 6,
        commands: vec![raise(7)],
    });
    run.wm.send_message(&ManageFinish {
        seq: start.seq,
        commands: vec![raise(1)],
    });
    run.until_reports(1);
    run.turn();
    assert_eq!(commands(&run.reports), [vec![raise(1)]]);
}

#[test]
fn waits_a_log_batch_is_reported_and_the_session_goes_on() {
    let (mut run, start) = Run::started();
    let batch = LogBatch {
        records: vec![LogRecord {
            level: Level::Info,
            target: "wm.layout".to_owned(),
            message: "laid out".to_owned(),
            fields: Vec::new(),
            event: Some(start.seq),
            windows: Vec::new(),
            location: None,
        }],
        dropped: 2,
        filter_generation: 1,
    };
    run.wm.send_message(&batch);
    run.wm.send_message(&ManageFinish {
        seq: start.seq,
        commands: Vec::new(),
    });
    run.until_reports(2);
    let reported =
        assert_matches!("the first report", &run.reports[0], SessionReport::Log(got) => got);
    assert_eq!(reported, &batch);
    assert_eq!(commands(&run.reports), [Vec::new()]);
}

#[test]
fn waits_the_log_filter_goes_out_ahead_of_a_cycle_not_yet_started() {
    let mut run = Run::new();
    let set = LogFilterSet {
        filter_generation: 4,
        default: Threshold::Debug,
        directives: Vec::new(),
    };
    run.session.send_log_filter(&set);
    run.session.push(closed(1));
    run.turn();
    let got: LogFilterSet = run.wm.read_message();
    assert_eq!(got, set);
    let start: ManageStart = run.wm.read_message();
    assert_eq!(start.events, vec![closed(1)]);
}

#[test]
fn waits_a_log_filter_sent_after_the_end_is_dropped() {
    let mut run = Run::new();
    run.session.close();
    run.session.send_log_filter(&LogFilterSet {
        filter_generation: 1,
        default: Threshold::Info,
        directives: Vec::new(),
    });
    run.turn();
    run.wm.read_end();
}

#[test]
fn waits_the_bytes_after_the_hello_are_read_first() {
    // A second session start, which the WM may never send, came with the
    // hello's last read.
    let rest = frame::encode_frame(&session_start()).expect("encode a frame");
    let mut run = Run::with_rest(rest);
    assert_matches!(
        "the end",
        run.ended(),
        SessionEnd::Unexpected(SessionStart::FRAME_TYPE)
    );
    run.wm.read_end();
}

#[test]
fn waits_a_frame_the_wm_may_not_send_ends_the_session_and_closes_it() {
    let mut run = Run::new();
    run.wm.send_message(&session_start());
    assert_matches!(
        "the end",
        run.ended(),
        SessionEnd::Unexpected(SessionStart::FRAME_TYPE)
    );
    run.wm.read_end();
}

#[test]
fn waits_a_frame_over_the_cap_ends_the_session() {
    let mut run = Run::new();
    run.wm.send(&(FRAME_CAP + 1).to_be_bytes());
    assert_matches!(
        "the end",
        run.ended(),
        SessionEnd::Frame(FrameError::OverCap { .. })
    );
}

#[test]
fn waits_the_wm_closing_its_end_ends_the_session() {
    let mut run = Run::new();
    run.wm.close();
    assert_matches!("the end", run.ended(), SessionEnd::Closed);
}

#[test]
fn waits_a_start_larger_than_the_socket_takes_is_written_whole() {
    // 8 MiB is more than a socket's buffer holds, so the write waits for
    // the socket to be writable again, which the fake's reads make it.
    let mut run = Run::new();
    run.session.push(opened_with_title(1, 8 * 1024 * 1024));
    run.turn();
    let Run {
        event_loop,
        reports,
        wm,
        ..
    } = &mut run;
    let reader = std::thread::scope(|scope| {
        let reading = scope.spawn(|| wm.read_message::<ManageStart>());
        until_filled("the whole start read", &mut None, |done| {
            event_loop
                .dispatch(Some(Duration::from_millis(50)), reports)
                .expect("dispatch");
            if reading.is_finished() {
                *done = Some(());
            }
        });
        reading.join().expect("the fake's read")
    });
    assert_eq!(reader.events, vec![opened_with_title(1, 8 * 1024 * 1024)]);
}

#[test]
fn waits_a_start_over_the_frame_cap_ends_the_session() {
    let mut run = Run::new();
    run.session.push(opened_with_title(
        1,
        usize::try_from(FRAME_CAP).expect("16 MiB"),
    ));
    run.turn();
    assert_matches!("the end", run.ended(), SessionEnd::StartOverCap { .. });
}

#[test]
fn waits_a_wm_that_reads_too_slowly_is_hung() {
    // Each cycle carries a 9 MiB title; the fake answers every cycle but
    // reads nothing, so the cycles pile up past 32 MiB unwritten. A real
    // WM that stops reading also stops answering, so the bound is the
    // last guard; a cycle's deadline (#56) catches a stall first.
    let mut run = Run::new();
    for seq in 1..=5 {
        run.session.push(opened_with_title(seq, 9 * 1024 * 1024));
        run.turn();
        if run.session.ended() {
            break;
        }
        run.wm.send_message(&ManageFinish {
            seq,
            commands: Vec::new(),
        });
        run.until_reports(usize::try_from(seq).expect("a small number"));
    }
    assert_matches!(
        "the last report",
        run.reports.last(),
        Some(SessionReport::Ended(SessionEnd::Hung))
    );
}

#[test]
fn waits_the_tap_hears_the_session_both_ways_and_not_the_bytes_of_the_hello() {
    // The bytes after the hello were the hello reader's to tell; the
    // session tells only what it reads and writes itself.
    let tap = Rc::new(RecordingTap::default());
    let late = ManageFinish {
        seq: 9,
        commands: Vec::new(),
    };
    let mut run = Run::tapped(
        frame::encode_frame(&late).expect("encode a frame"),
        Rc::<RecordingTap>::clone(&tap),
    );
    run.session.push(closed(1));
    run.turn();
    let start: ManageStart = run.wm.read_message();
    let finish = ManageFinish {
        seq: start.seq,
        commands: vec![raise(1)],
    };
    run.wm.send_message(&finish);
    run.until_reports(1);
    assert_eq!(
        (tap.moved(Direction::ToWm), tap.moved(Direction::FromWm)),
        (
            frame::encode_frame(&start).expect("encode a frame"),
            frame::encode_frame(&finish).expect("encode a frame")
        )
    );
}
