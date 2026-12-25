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

use smithay::reexports::calloop::EventLoop;
use test_assert::{assert_matches, assert_none, assert_that};
use wmonad_comp::wm::WmOutput;
use wmonad_comp::wm::exchange::HelloFailure;
use wmonad_comp::wm::hello::ours;
use wmonad_comp::wm::start::{
    FailedStart, HelloSide, Joined, StartFailure, StartTimes, WmStart, start_wm,
};
use wmonad_comp::wm::tap::NoTap;
use wmonad_proto::generated::session::HelloAck;
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::{FakeWmProgram, session_start, version as v};

/// A deadline and a grace period that no test reaches.
const PATIENT: StartTimes = StartTimes {
    hello_deadline: Duration::from_secs(3600),
    kill_grace: Duration::from_secs(3600),
};

/// Start `program` as the WM and drive the event loop until the start
/// ends.
#[track_caller]
fn run(program: &FakeWmProgram, times: StartTimes) -> WmStart {
    let mut event_loop: EventLoop<'static, Option<WmStart>> =
        EventLoop::try_new().expect("make an event loop");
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
            tap: Rc::new(NoTap),
        },
        |end, slot: &mut Option<WmStart>| *slot = Some(end),
    )
    .expect("start the WM");
    until_filled("end of the start", &mut None, |end| {
        event_loop
            .dispatch(Some(Duration::from_millis(100)), end)
            .expect("dispatch");
    })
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
    let begun = Instant::now();
    let failed = failed(run(&FakeWmProgram::stays(vec![v(2, 0)]), times));
    let took = begun.elapsed();
    assert_eq!(failed.status.signal(), Some(15), "{failed:?}");
    assert!(took >= grace, "the refused WM got SIGTERM after {took:?}");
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
