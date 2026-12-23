//! One start of the WM: a WM that says hello joins, and one that cannot
//! is ended and reaped, with SIGKILL for one that ignores SIGTERM. Fake WM
//! programs play the WM.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use smithay::reexports::calloop::EventLoop;
use test_assert::{assert_matches, assert_none, assert_that};
use wmonad_comp::wm::exchange::HelloFailure;
use wmonad_comp::wm::hello::ours;
use wmonad_comp::wm::start::{FailedStart, Joined, StartFailure, StartTimes, WmStart, start_wm};
use wmonad_proto::generated::session::{
    Clock, HelloAck, HelloVersion, SessionStart, SessionStartFacts,
};
use wmonad_test_support::wm::FakeWmProgram;

/// How long a test drives the event loop before it gives up.
const GIVE_UP: Duration = Duration::from_secs(10);

/// A deadline and a grace period that no test reaches.
const PATIENT: StartTimes = StartTimes {
    hello_deadline: Duration::from_secs(3600),
    kill_grace: Duration::from_secs(3600),
};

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

const fn v(major: u32, max_minor: u32) -> HelloVersion {
    HelloVersion { major, max_minor }
}

/// Start `program` as the WM and drive the event loop until the start
/// ends.
#[track_caller]
fn run(program: &FakeWmProgram, times: StartTimes) -> WmStart {
    let mut event_loop: EventLoop<'static, Option<WmStart>> =
        EventLoop::try_new().expect("make an event loop");
    start_wm(
        &event_loop.handle(),
        FakeWmProgram::PROGRAM,
        program.args(),
        times,
        ours(),
        start(),
        |end, slot: &mut Option<WmStart>| *slot = Some(end),
    )
    .expect("start the WM");
    let mut end = None;
    let give_up = Instant::now() + GIVE_UP;
    let mut turns = 0;
    while end.is_none() {
        assert!(
            Instant::now() < give_up,
            "the start did not end after {turns} dispatches"
        );
        event_loop
            .dispatch(Some(Duration::from_millis(100)), &mut end)
            .expect("dispatch");
        turns += 1;
    }
    end.expect("the end")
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
fn waits_a_refused_wm_is_ended() {
    let failed = failed(run(&FakeWmProgram::hello(vec![v(2, 0)]), PATIENT));
    assert_matches!(
        "the failed start of a WM that shares no major",
        failed,
        FailedStart {
            why: StartFailure::Refused(_),
            ..
        }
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
