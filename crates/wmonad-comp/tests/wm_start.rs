//! One start of the WM: a WM that says hello joins, and one that cannot
//! is ended and reaped, with SIGKILL for one that ignores SIGTERM. A
//! refused WM gets its grace period to exit before any signal. Fake WM
//! programs play the WM.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use jiff::Timestamp;
use smithay::reexports::calloop::EventLoop;
use test_assert::{assert_matches, assert_none, assert_that};
use wmonad_comp::chords::ReservedChords;
use wmonad_comp::clock::{Clock, SystemClock};
use wmonad_comp::log::LogRecord;
use wmonad_comp::wm::WmOutput;
use wmonad_comp::wm::exchange::{HelloFailure, HelloSide};
use wmonad_comp::wm::hello::ours;
use wmonad_comp::wm::start::{FailedStart, Joined, StartFailure, StartTimes, WmStart, start_wm};
use wmonad_comp::wm::tap::{Direction, NoTap, Tap};
use wmonad_proto::generated::session::HelloAck;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::log::{capture, of_target};
use wmonad_test_support::tap::RecordingTap;
use wmonad_test_support::turns::{finished, until_filled};
use wmonad_test_support::wm::{FakeWmProgram, session_start, version as v};

/// A deadline and a grace period that no test reaches.
const PATIENT: StartTimes = StartTimes {
    hello_deadline: Duration::from_secs(3600),
    kill_grace: Duration::from_secs(3600),
};

/// The event loop a start runs on, which fills its slot once the start
/// ends.
type StartLoop = EventLoop<'static, Option<WmStart>>;

/// Start `program` as the WM, with `tap` hearing its bytes, on an event
/// loop of its own.
#[track_caller]
fn begin(
    program: &FakeWmProgram,
    times: StartTimes,
    tap: Rc<dyn Tap>,
    clock: impl Clock,
) -> StartLoop {
    let event_loop: StartLoop = EventLoop::try_new().expect("make an event loop");
    let command = program.command();
    let clock: Arc<dyn Clock> = Arc::new(clock);
    start_wm(
        &event_loop.handle(),
        &command,
        &WmOutput::Inherited,
        times,
        &clock,
        HelloSide {
            ours: ours(),
            start: session_start(),
            tap,
            chords: ReservedChords::default(),
        },
        |end, slot: &mut Option<WmStart>| *slot = Some(end),
    )
    .expect("start the WM");
    event_loop
}

/// One turn of `event_loop`, which fills `end` if the start ends in it.
#[track_caller]
fn turn(event_loop: &mut StartLoop, end: &mut Option<WmStart>) {
    event_loop
        .dispatch(Some(Duration::from_millis(100)), end)
        .expect("dispatch");
}

/// Drive `event_loop` until its start ends.
#[track_caller]
fn ended(event_loop: &mut StartLoop) -> WmStart {
    until_filled("end of the start", &mut None, |end| turn(event_loop, end))
}

/// Start `program` as the WM and drive the event loop until the start
/// ends.
#[track_caller]
fn run(program: &FakeWmProgram, times: StartTimes) -> WmStart {
    ended(&mut begin(
        program,
        times,
        Rc::new(NoTap),
        FakeClock::at(Timestamp::UNIX_EPOCH),
    ))
}

/// Drive `event_loop` until the refusal was written to the WM, which is
/// the turn that starts the refused WM's grace period.
#[track_caller]
fn until_refusal(event_loop: &mut StartLoop, end: &mut Option<WmStart>, tap: &RecordingTap) {
    until_filled("the refusal", &mut None, |refused| {
        turn(event_loop, end);
        if !tap.moved(Direction::ToWm).is_empty() {
            *refused = Some(());
        }
    });
}

/// Start `program` with `grace` as its kill grace, on a fake clock, and
/// drive the loop until the refusal starts the grace period. Returns
/// the loop, the clock to move and the start's end, still empty.
#[track_caller]
fn refused(program: &FakeWmProgram, grace: Duration) -> (StartLoop, FakeClock, Option<WmStart>) {
    let times = StartTimes {
        kill_grace: grace,
        ..PATIENT
    };
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let tap = Rc::new(RecordingTap::default());
    let mut event_loop = begin(
        program,
        times,
        Rc::<RecordingTap>::clone(&tap),
        clock.clone(),
    );
    let mut end = None;
    until_refusal(&mut event_loop, &mut end, &tap);
    (event_loop, clock, end)
}

/// A millisecond short of `grace`, which every grace test sets over a
/// millisecond.
const fn short_of(grace: Duration) -> Duration {
    grace
        .checked_sub(Duration::from_millis(1))
        .expect("grace is over a millisecond")
}

/// A grace far past any test's give-up, so no real timer fires it: only
/// the fake clock moving does, on the loop's next turn.
const UNREACHED_GRACE: Duration = Duration::from_secs(3600);

/// The messages of the start's records that say it signaled the WM.
fn signal_records(records: &[Arc<LogRecord>]) -> Vec<String> {
    of_target(records, "comp.wm.start")
        .into_iter()
        .map(|draft| draft.message.clone())
        .filter(|message| message.contains("signaling it"))
        .collect()
}

/// The failure of a start that failed.
#[track_caller]
fn failed(end: WmStart) -> FailedStart {
    assert_matches!("the end of the start", end, WmStart::Failed(failed) => failed)
}

#[test]
fn waits_a_wm_that_says_hello_joins() {
    let Joined {
        mut child, agreed, ..
    } = assert_matches!(
        "the end of the start of a WM that says hello",
        run(&FakeWmProgram::hello(vec![v(1, 0)]), PATIENT),
        WmStart::Joined(joined) => joined
    );
    assert_eq!(agreed.ack, HelloAck { major: 1, minor: 0 });
    // The WM still runs: the start handed it on, and nothing reaped it.
    assert_none!(
        "the exit status of the WM that joined",
        child.try_wait().expect("try_wait")
    );
    drop(agreed);
    assert_that!(
        "the exit status of the WM once its socket closed",
        "a success",
        &child.wait().expect("wait"),
        ExitStatus::success
    );
}

#[test]
fn waits_a_wm_that_exits_first_is_reaped() {
    let failed = failed(run(&FakeWmProgram::exits(127), PATIENT));
    assert_matches!(
        "the failed start of a WM that exits first",
        failed,
        FailedStart {
            why: StartFailure::Hello(HelloFailure::Closed),
            ..
        }
    );
    assert_eq!(failed.status.code(), Some(127));
}

#[test]
fn waits_a_refused_wm_exits_on_its_own_unsignaled() {
    let failed = failed(run(&FakeWmProgram::hello(vec![v(2, 0)]), PATIENT));
    assert_matches!(
        "the failed start of a WM that shares no major",
        &failed,
        FailedStart {
            why: StartFailure::Refused(_),
            ..
        }
    );
    // The fake exits once its socket closes; a signal would have cut off
    // the reason a real WM writes to its stderr first.
    assert_that!(
        "the exit status of a refused WM that exits on end of file",
        "a success",
        &failed.status,
        ExitStatus::success
    );
}

#[test]
fn waits_a_refused_wm_that_exits_on_its_own_is_never_signaled_after() {
    let records = capture("comp.wm.start=debug", || {
        let grace = UNREACHED_GRACE;
        let (mut event_loop, clock, mut end) = refused(&FakeWmProgram::hello(vec![v(2, 0)]), grace);
        let failed = failed(end.take().unwrap_or_else(|| ended(&mut event_loop)));
        assert_that!(
            "the exit status of a refused WM that exits on end of file",
            "a success",
            &failed.status,
            ExitStatus::success
        );
        // Both graces pass after the WM was reaped: its grace was
        // cancelled, so no turn signals it.
        clock.advance(grace * 3);
        turn(&mut event_loop, &mut end);
        turn(&mut event_loop, &mut end);
    });
    // The positive control is the test below: the same records name the
    // SIGTERM a WM that stays gets.
    assert_eq!(
        signal_records(&records),
        Vec::<String>::new(),
        "the start's signal records"
    );
}

#[test]
fn waits_a_refused_wm_that_stays_gets_sigterm_after_its_grace_period() {
    let grace = UNREACHED_GRACE;
    let mut sigtermed = None;
    let records = capture("comp.wm.start=debug", || {
        let (mut event_loop, clock, mut end) = refused(&FakeWmProgram::stays(vec![v(2, 0)]), grace);
        // Turns of the loop with the clock unmoved do not signal it: only
        // the grace passing on the clock does. Two turns, so a SIGTERM
        // sent early would have its exit reported too.
        turn(&mut event_loop, &mut end);
        turn(&mut event_loop, &mut end);
        assert_matches!("the end before the clock moves", &end, None);
        // A millisecond short of the grace, the WM still runs.
        clock.advance(short_of(grace));
        turn(&mut event_loop, &mut end);
        turn(&mut event_loop, &mut end);
        assert_matches!("the end a millisecond short of the grace", &end, None);
        // At the grace, SIGTERM ends it.
        clock.advance(Duration::from_millis(1));
        sigtermed = Some(failed(ended(&mut event_loop)));
    });
    let failed = sigtermed.expect("the start ended");
    assert_eq!(failed.status.signal(), Some(15), "{failed:?}");
    assert_eq!(
        signal_records(&records),
        ["the WM's grace period passed; signaling it"],
        "the start's signal records"
    );
}

#[test]
fn waits_a_refused_wm_that_ignores_sigterm_gets_sigkill_a_grace_period_later() {
    let grace = UNREACHED_GRACE;
    let (mut event_loop, clock, mut end) = refused(&FakeWmProgram::deaf(vec![v(2, 0)]), grace);
    // A millisecond short of the first grace, nothing is sent.
    clock.advance(short_of(grace));
    turn(&mut event_loop, &mut end);
    turn(&mut event_loop, &mut end);
    assert_matches!("the end a millisecond short of the first grace", &end, None);
    // SIGTERM at the first grace: the deaf WM ignores it, so it runs on.
    clock.advance(Duration::from_millis(1));
    turn(&mut event_loop, &mut end);
    turn(&mut event_loop, &mut end);
    assert_matches!("the end after SIGTERM", &end, None);
    // A millisecond short of the second grace, SIGKILL is not sent yet.
    clock.advance(short_of(grace));
    turn(&mut event_loop, &mut end);
    turn(&mut event_loop, &mut end);
    assert_matches!(
        "the end a millisecond short of the second grace",
        &end,
        None
    );
    // One grace after SIGTERM, SIGKILL ends it.
    clock.advance(Duration::from_millis(1));
    let failed = failed(ended(&mut event_loop));
    assert_matches!(
        "the failed start of a deaf refused WM",
        &failed,
        FailedStart {
            why: StartFailure::Refused(_),
            ..
        }
    );
    assert_eq!(failed.status.signal(), Some(9), "{failed:?}");
}

#[test]
fn waits_a_refused_wm_that_ignores_a_late_sigterm_gets_sigkill_a_whole_grace_after_it() {
    let grace = UNREACHED_GRACE;
    let (mut event_loop, clock, mut end) = refused(&FakeWmProgram::deaf(vec![v(2, 0)]), grace);
    // The loop looks at the clock only once two graces passed, as after a
    // stall: SIGTERM goes now, and SIGKILL still waits a grace after it.
    clock.advance(grace * 2);
    turn(&mut event_loop, &mut end);
    turn(&mut event_loop, &mut end);
    assert_matches!("the end after a late SIGTERM", &end, None);
    clock.advance(short_of(grace));
    turn(&mut event_loop, &mut end);
    turn(&mut event_loop, &mut end);
    assert_matches!(
        "the end a millisecond short of a grace after the late SIGTERM",
        &end,
        None
    );
    clock.advance(Duration::from_millis(1));
    let failed = failed(ended(&mut event_loop));
    assert_eq!(failed.status.signal(), Some(9), "{failed:?}");
}

#[test]
fn waits_a_refused_wm_that_stays_is_signaled_on_a_loop_only_its_grace_timer_wakes() {
    // The loop blocks with no timeout, so once the refusal is written
    // only the grace's timer can wake it. A grace that only a turn of
    // the loop looked at would never end the start. A fake clock cannot
    // move while the loop blocks, so this start runs on the system
    // clock, as the compositor does, and the test asserts no time.
    let grace = Duration::from_millis(50);
    let dispatches = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&dispatches);
    let failed = finished(
        "the start of a refused WM that stays, on a loop only timers wake",
        move || {
            let times = StartTimes {
                kill_grace: grace,
                ..PATIENT
            };
            let mut event_loop = begin(
                &FakeWmProgram::stays(vec![v(2, 0)]),
                times,
                Rc::new(NoTap),
                SystemClock::new(),
            );
            let mut end = None;
            while end.is_none() {
                event_loop.dispatch(None, &mut end).expect("dispatch");
                counted.fetch_add(1, Ordering::SeqCst);
            }
            failed(end.expect("the start ended"))
        },
        || {
            format!(
                "{} dispatches with no timeout returned, the start not ended",
                dispatches.load(Ordering::SeqCst)
            )
        },
    );
    assert_matches!(
        "the failed start of a refused WM that stays",
        &failed,
        FailedStart {
            why: StartFailure::Refused(_),
            ..
        }
    );
    assert_eq!(
        failed.status.signal(),
        Some(15),
        "the signal that ended the refused WM"
    );
}

#[test]
fn waits_a_silent_wm_gets_sigterm_at_its_deadline() {
    let times = StartTimes {
        hello_deadline: Duration::ZERO,
        ..PATIENT
    };
    let failed = failed(run(&FakeWmProgram::silent(), times));
    assert_matches!(
        "the failed start of a silent WM",
        failed,
        FailedStart {
            why: StartFailure::Hello(HelloFailure::Late),
            ..
        }
    );
    assert_eq!(failed.status.signal(), Some(15), "{failed:?}");
}

#[test]
fn waits_a_wm_that_ignores_sigterm_gets_sigkill() {
    let times = StartTimes {
        kill_grace: Duration::ZERO,
        ..PATIENT
    };
    let failed = failed(run(&FakeWmProgram::deaf(vec![v(2, 0)]), times));
    assert_matches!(
        "the failed start of a WM that ignores SIGTERM",
        failed,
        FailedStart {
            why: StartFailure::Refused(_),
            ..
        }
    );
    assert_eq!(failed.status.signal(), Some(9), "{failed:?}");
}

#[test]
fn the_start_times_are_the_adrs() {
    assert_eq!(
        StartTimes::default(),
        StartTimes {
            hello_deadline: Duration::from_secs(2),
            kill_grace: Duration::from_millis(500),
        }
    );
}
