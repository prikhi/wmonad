//! Benchmark of the compositor's side of a manage cycle
//! (`docs/agents/testing.md`, "Measuring"): one window opens or closes, the
//! session sends its `ManageStart`, a fake WM answers at once with the
//! places of 100 windows, and the session reads the answer and reports it.
//! The fake WM's own decoding and encoding count in the time, as the
//! compositor's do, and so does its copy of the 100 commands: the answer
//! carries each cycle's number, so it cannot be encoded beforehand. ADR
//! 0040 measures the WM's side.
//!
//! tango may build a benchmark more than once, so each build makes its own
//! session, and drops it when the benchmark is done.
//!
//! A benchmark that cannot run fails loudly, never measures nothing: its
//! setup and each measured step go through `test-assert`, and each cycle
//! checks that its answer came back. The hints are made once, before the
//! measuring.

use std::rc::Rc;
use std::time::Duration;

use jiff::Timestamp;
use smithay::reexports::calloop::EventLoop;
use tango_bench::{IntoBenchmarks, benchmark_fn, tango_benchmarks};
use test_assert::{Hint, assert_len, assert_ok, assert_some, hint};
use wmonad_comp::wm::session::{SessionReport, WmSession};
use wmonad_comp::wm::tap::NoTap;
use wmonad_proto::generated::outputs::Rect;
use wmonad_proto::generated::session::{Command, Event, ManageFinish, ManageStart};
use wmonad_proto::generated::windows::{Closed, Opened, Props, SetGeometry};
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::wm::FakeWm;

tango_benchmarks!(benchmarks());

/// The windows the WM's answer places each cycle.
const WINDOWS: u64 = 100;

/// The window that each cycle opens or closes, past the placed ones.
const CHURNED: u64 = WINDOWS + 1;

/// The most turns a cycle may take for its answer to come back.
const TURNS: usize = 100;

/// A session on one end of a socket pair, the fake WM on the other, and
/// the answer the fake gives to every cycle.
struct Cycle {
    event_loop: EventLoop<'static, Vec<SessionReport>>,
    session: WmSession<Vec<SessionReport>>,
    wm: FakeWm,
    reports: Vec<SessionReport>,
    answer: Vec<Command>,
    opens: bool,
    dispatched: Hint,
    answered: Hint,
    whole: Hint,
}

impl Cycle {
    /// A session open on a fake WM, with nothing sent yet.
    #[track_caller]
    fn new() -> Self {
        let event_loop = assert_ok!("the event loop", EventLoop::try_new());
        let (agreed, wm) = FakeWm::agreed(Vec::new());
        let session = assert_ok!(
            "the session",
            WmSession::open(
                &event_loop.handle(),
                agreed,
                FakeClock::at(Timestamp::UNIX_EPOCH),
                Rc::new(NoTap),
                |report, reports: &mut Vec<SessionReport>| reports.push(report),
            )
        );
        let answer = (1..=WINDOWS).map(placed).collect();
        Self {
            event_loop,
            session,
            wm,
            reports: Vec::new(),
            answer,
            opens: true,
            dispatched: hint!("the event loop's turn"),
            answered: hint!(
                "the session's report of the answer, within the turns a cycle may take"
            ),
            whole: hint!("the commands of the reported answer"),
        }
    }

    /// One cycle: an event goes out, the fake answers, and the session
    /// reports the answer.
    #[track_caller]
    fn run(&mut self) {
        self.session.push(if self.opens {
            opened(CHURNED)
        } else {
            Event::WindowClosed(Closed { window: CHURNED })
        });
        self.opens = !self.opens;
        self.turn();
        let start: ManageStart = self.wm.read_message();
        self.wm.send_message(&ManageFinish {
            seq: start.seq,
            commands: self.answer.clone(),
        });
        let mut reported = None;
        for _ in 0..TURNS {
            self.turn();
            if let Some(SessionReport::Commands { commands, .. }) = self.reports.pop() {
                reported = Some(commands);
                break;
            }
        }
        let commands = assert_some(&self.answered, reported);
        assert_len(&self.whole, self.answer.len(), &commands);
    }

    /// Dispatch once, without waiting.
    #[track_caller]
    fn turn(&mut self) {
        assert_ok(
            &self.dispatched,
            self.event_loop
                .dispatch(Some(Duration::ZERO), &mut self.reports),
        );
    }
}

/// The event that opens `window`.
fn opened(window: u64) -> Event {
    Event::WindowOpened(Opened {
        window,
        props: Props {
            title: format!("w{window}"),
            app_id: "app".to_owned(),
            x11: None,
        },
    })
}

/// A command that places `window` in a column of its own.
fn placed(window: u64) -> Command {
    let column = u32::try_from(window).unwrap_or(u32::MAX);
    Command::SetGeometry(SetGeometry {
        window,
        rect: Rect {
            x: i32::try_from(column.saturating_mul(25)).unwrap_or(i32::MAX),
            y: 0,
            width: 25,
            height: 1440,
        },
    })
}

/// Every benchmark of the manage cycle.
fn benchmarks() -> impl IntoBenchmarks {
    [benchmark_fn("manage_cycle_100_windows", |bencher| {
        let mut cycle = Cycle::new();
        // The cycle is checked once before the measuring.
        cycle.run();
        bencher.iter(move || cycle.run())
    })]
}
