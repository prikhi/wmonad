//! The WM's supervisor: a WM that fails starts again at once, three
//! failures within the window step down the chain, a refused hello steps
//! down at once, and past the last WM the supervisor gives up. Fake WM
//! programs play the WM, and a fake clock times the failures.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::cell::RefCell;
use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

use jiff::Timestamp;
use smithay::reexports::calloop::EventLoop;
use wmonad_comp::wm::hello::ours;
use wmonad_comp::wm::start::StartTimes;
use wmonad_comp::wm::supervisor::{
    RestartPolicy, Supervised, SupervisorSettings, WmCommand, supervise,
};
use wmonad_comp::wm::tap::NoTap;
use wmonad_proto::generated::session::SessionStartFacts;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::{FakeWmProgram, version as v};

/// What the supervisor reported, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    /// A WM joined: its link of the chain, its spawn number and its seed.
    Joined { link: usize, spawn: u32, seed: u64 },
    /// The chain is spent.
    GaveUp,
}

/// The chain link that runs `program`.
fn link(program: &FakeWmProgram) -> WmCommand {
    WmCommand {
        program: OsString::from(FakeWmProgram::PROGRAM),
        args: program.args().iter().map(OsString::from).collect(),
    }
}

/// Supervise `chain` until it gives up, ending each WM that joins by
/// closing its socket. `on_join` runs at each join with the clock.
#[track_caller]
fn supervised(chain: Vec<WmCommand>, on_join: impl Fn(&FakeClock) + 'static) -> Vec<Seen> {
    let mut event_loop: EventLoop<'static, Option<()>> =
        EventLoop::try_new().expect("make an event loop");
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let heard = Rc::clone(&seen);
    let moved = clock.clone();
    let mut seeds = 100..;
    supervise(
        &event_loop.handle(),
        chain,
        SupervisorSettings {
            // A deadline no test reaches, so a slow machine fails no hello.
            times: StartTimes {
                hello_deadline: Duration::from_secs(3600),
                ..StartTimes::default()
            },
            restarts: RestartPolicy::default(),
            ours: ours(),
            facts: SessionStartFacts {
                nested: true,
                xwayland: false,
            },
            tap: Rc::new(NoTap),
        },
        clock,
        move || seeds.next().expect("seeds"),
        move |report, gave_up: &mut Option<()>| match report {
            // Dropping the joined WM closes its socket, so it exits.
            Supervised::Joined(joined) => {
                heard.borrow_mut().push(Seen::Joined {
                    link: joined.link,
                    spawn: joined.start.spawn,
                    seed: joined.start.rng_seed,
                });
                on_join(&moved);
            }
            Supervised::GaveUp => {
                heard.borrow_mut().push(Seen::GaveUp);
                *gave_up = Some(());
            }
        },
    );
    until_filled("end of the chain", &mut None, |gave_up| {
        event_loop
            .dispatch(Some(Duration::from_millis(100)), gave_up)
            .expect("dispatch");
    });
    seen.take()
}

#[test]
fn waits_a_wm_that_exits_starts_again_until_three_failures_step_down() {
    let seen = supervised(vec![link(&FakeWmProgram::hello(vec![v(1, 0)]))], |_| {});
    assert_eq!(
        seen,
        [
            Seen::Joined {
                link: 0,
                spawn: 0,
                seed: 100
            },
            Seen::Joined {
                link: 0,
                spawn: 1,
                seed: 101
            },
            Seen::Joined {
                link: 0,
                spawn: 2,
                seed: 102
            },
            Seen::GaveUp,
        ]
    );
}

#[test]
fn waits_failures_further_apart_than_the_window_start_the_wm_again() {
    // The clock moves 31 s at each of the first four joins, then stops:
    // those failures never come three within 30 s, the next three do.
    let joins = Rc::new(RefCell::new(0));
    let counted = Rc::clone(&joins);
    let seen = supervised(
        vec![link(&FakeWmProgram::hello(vec![v(1, 0)]))],
        move |clock| {
            *counted.borrow_mut() += 1;
            if *counted.borrow() <= 4 {
                clock.advance(Duration::from_secs(31));
            }
        },
    );
    assert_eq!(
        seen.iter()
            .filter(|s| matches!(s, Seen::Joined { .. }))
            .count(),
        6
    );
    assert_eq!(seen.last(), Some(&Seen::GaveUp));
}

#[test]
fn waits_a_refused_hello_steps_down_at_once() {
    let seen = supervised(
        vec![
            link(&FakeWmProgram::hello(vec![v(2, 0)])),
            link(&FakeWmProgram::hello(vec![v(1, 0)])),
        ],
        |_| {},
    );
    // The refused WM was spawn 0 and seed 100; the next WM starts at once.
    assert_eq!(
        seen.first(),
        Some(&Seen::Joined {
            link: 1,
            spawn: 1,
            seed: 101
        })
    );
    assert_eq!(seen.len(), 4);
}

#[test]
fn waits_a_wm_whose_hello_fails_counts_each_failure() {
    let seen = supervised(
        vec![
            link(&FakeWmProgram::exits(1)),
            link(&FakeWmProgram::hello(vec![v(1, 0)])),
        ],
        |_| {},
    );
    // Three WMs spawned and failed their hello, with seeds 100 to 102.
    assert_eq!(
        seen.first(),
        Some(&Seen::Joined {
            link: 1,
            spawn: 3,
            seed: 103
        })
    );
}

#[test]
fn waits_a_wm_that_cannot_spawn_counts_each_failure() {
    let missing = WmCommand {
        program: OsString::from("/nonexistent/wmonad-test-wm"),
        args: Vec::new(),
    };
    let seen = supervised(
        vec![missing, link(&FakeWmProgram::hello(vec![v(1, 0)]))],
        |_| {},
    );
    // Three seeds went to starts that never spawned, so no WM started
    // before the one that joins.
    assert_eq!(
        seen.first(),
        Some(&Seen::Joined {
            link: 1,
            spawn: 0,
            seed: 103
        })
    );
}

#[test]
fn waits_an_empty_chain_gives_up_at_once() {
    assert_eq!(supervised(Vec::new(), |_| {}), [Seen::GaveUp]);
}
