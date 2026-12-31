//! Benchmark of the compositor's side of a manage cycle
//! (`docs/agents/testing.md`, "Measuring"): one window opens or closes, the
//! session sends its `ManageStart`, a fake WM answers at once with the
//! places of 100 windows, and the session reads the answer and reports it.
//! The fake WM's own decoding and encoding count in the time, as the
//! compositor's do, and so does its copy of the 100 commands: the answer
//! carries each cycle's number, so it cannot be encoded beforehand. ADR
//! 0040 measures the WM's side. The cycle is measured twice: once with no
//! tap, and once with the flight recorder hearing both ways, as every
//! session runs (`docs/architecture.md`, section 4.6).
//!
//! tango may build a benchmark more than once, so each build makes its own
//! session, and drops it when the benchmark is done.
//!
//! A benchmark that cannot run fails loudly, never measures nothing: its
//! setup panics when it fails, each measured step goes through
//! `test-assert`, and each cycle checks that its answer came back. The
//! hints are made once, before the measuring.

use std::rc::Rc;
use std::time::Duration;

use tango_bench::{IntoBenchmarks, benchmark_fn, tango_benchmarks};
use test_assert::{Hint, assert_len, assert_ok, assert_some, hint};
use wmonad_comp::clock::SystemClock;
use wmonad_comp::wm::recorder::{Budgets, Recorder};
use wmonad_comp::wm::session::SessionReport;
use wmonad_comp::wm::tap::{NoTap, Tap};
use wmonad_proto::generated::outputs::Rect;
use wmonad_proto::generated::session::{Command, ManageFinish, ManageStart};
use wmonad_proto::generated::windows::SetGeometry;
use wmonad_test_support::wm::session::{SessionRun, closed, opened};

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
    pair: SessionRun,
    answer: Vec<Command>,
    opens: bool,
    dispatched: Hint,
    answered: Hint,
    whole: Hint,
}

impl Cycle {
    /// A session open on a fake WM, with nothing sent yet, telling `tap`
    /// its bytes.
    #[track_caller]
    fn new(tap: Rc<dyn Tap>) -> Self {
        let answer = (1..=WINDOWS).map(placed).collect();
        Self {
            pair: SessionRun::tapped(Vec::new(), tap),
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
        self.pair.session.push(if self.opens {
            opened(CHURNED)
        } else {
            closed(CHURNED)
        });
        self.opens = !self.opens;
        self.turn();
        let start: ManageStart = self.pair.wm.read_message();
        self.pair.wm.send_message(&ManageFinish {
            seq: start.seq,
            commands: self.answer.clone(),
            saved_state: None,
        });
        let mut reported = None;
        for _ in 0..TURNS {
            self.turn();
            if let Some(SessionReport::Commands { commands, .. }) = self.pair.reports.pop() {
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
            self.pair
                .event_loop
                .dispatch(Some(Duration::ZERO), &mut self.pair.reports),
        );
    }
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
    [
        benchmark_fn("manage_cycle_100_windows", |bencher| {
            let mut cycle = Cycle::new(Rc::new(NoTap));
            // The cycle is checked once before the measuring.
            cycle.run();
            bencher.iter(move || cycle.run())
        }),
        benchmark_fn("manage_cycle_100_windows_recorded", |bencher| {
            let recorder = Recorder::new(Budgets::default(), SystemClock::new());
            let mut cycle = Cycle::new(Rc::new(recorder));
            cycle.run();
            bencher.iter(move || cycle.run())
        }),
    ]
}
