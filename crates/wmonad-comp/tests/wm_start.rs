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
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use smithay::reexports::calloop::EventLoop;
use test_assert::{assert_matches, assert_none, assert_that};
use wmonad_comp::wm::WmOutput;
use wmonad_comp::wm::exchange::HelloFailure;
use wmonad_comp::wm::hello::ours;
use wmonad_comp::wm::start::{
    FailedStart, HelloSide, Joined, StartFailure, StartTimes, WmStart, start_wm,
};
use wmonad_comp::wm::tap::{Direction, NoTap, Tap};
use wmonad_proto::generated::session::HelloAck;
use wmonad_test_support::tap::RecordingTap;
use wmonad_test_support::turns::until_filled;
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
fn begin(program: &FakeWmProgram, times: StartTimes, tap: Rc<dyn Tap>) -> StartLoop {
    let event_loop: StartLoop = EventLoop::try_new().expect("make an event loop");
    let command = program.command();
    start_wm(
        &event_loop.handle(),
        &command.program,
        &command.args,
        &WmOutput::Inherited,
        times,
        HelloSide {
            ours: ours(),
            start: session_start(),
            tap,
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
    ended(&mut begin(program, times, Rc::new(NoTap)))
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
fn waits_a_refused_wm_that_stays_gets_sigterm_after_its_grace_period() {
    let grace = Duration::from_millis(500);
    let times = StartTimes {
        kill_grace: grace,
        ..PATIENT
    };
    let failed = failed(run(&FakeWmProgram::stays(vec![v(2, 0)]), times));
    assert_eq!(failed.status.signal(), Some(15), "{failed:?}");
}

#[test]
fn waits_a_refused_wm_that_stays_gets_no_sigterm_before_its_grace_period() {
    let folder = tempfile::tempdir().expect("a folder for the pid");
    let pid_file = folder.path().join("pid");
    let program = FakeWmProgram::stays(vec![v(2, 0)]).noting_pid(&pid_file);
    let tap = Rc::new(RecordingTap::default());
    let mut event_loop = begin(&program, PATIENT, Rc::<RecordingTap>::clone(&tap));
    let mut end = None;
    // The turn that writes the refusal, a few bytes on an empty socket,
    // writes all of it and then starts the grace period.
    until_filled("the refusal", &mut None, |refused| {
        turn(&mut event_loop, &mut end);
        if !tap.moved(Direction::ToWm).is_empty() {
            *refused = Some(());
        }
    });
    // One turn more: a grace period up to the turn's 100 ms would end in
    // it and send SIGTERM.
    turn(&mut event_loop, &mut end);
    let pid = std::fs::read_to_string(&pid_file).expect("the refused WM's pid");
    let pid = Pid::from_raw(pid.trim().parse().expect("a pid")).expect("a pid above 0");
    // While the start has not ended, nothing has reaped the WM, so the
    // pid is still its own. A SIGTERM sent by now has ended it already,
    // and its exit says so.
    if end.is_none() {
        kill_process(pid, Signal::KILL).expect("SIGKILL the refused WM");
    }
    let failed = failed(end.unwrap_or_else(|| ended(&mut event_loop)));
    assert_eq!(failed.status.signal(), Some(9), "{failed:?}");
}

#[test]
fn waits_a_refused_wm_that_ignores_sigterm_gets_sigkill_a_grace_period_later() {
    let grace = Duration::from_millis(200);
    let times = StartTimes {
        kill_grace: grace,
        ..PATIENT
    };
    let begun = Instant::now();
    let failed = failed(run(&FakeWmProgram::deaf(vec![v(2, 0)]), times));
    let took = begun.elapsed();
    assert_eq!(failed.status.signal(), Some(9), "{failed:?}");
    // One grace period to exit on its own, then SIGTERM, then one more
    // before SIGKILL.
    assert!(took >= grace * 2, "the refused WM was ended after {took:?}");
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
