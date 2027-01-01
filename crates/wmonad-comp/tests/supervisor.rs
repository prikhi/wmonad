//! The WM's supervisor: a WM that fails starts again at once, three
//! failures within the window step down the chain, a refused hello steps
//! down at once, and past the last WM the supervisor gives up. A restart
//! ends the WM and starts the chain's first WM, counts no failure, and
//! starts a WM again after the supervisor gave up. Fake WM programs play
//! the WM, and a fake clock times the failures.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{EventLoop, LoopHandle};
use test_assert::assert_all;
use wmonad_comp::chords::ReservedChords;
use wmonad_comp::wm::WmOutput;
use wmonad_comp::wm::hello::ours;
use wmonad_comp::wm::start::StartTimes;
use wmonad_comp::wm::supervisor::{
    JoinedWm, RestartPolicy, Restarter, Supervised, SupervisorSettings, WmCommand, supervise,
};
use wmonad_comp::wm::tap::{Marker, NoTap, Tap};
use wmonad_proto::generated::session::{HelloAck, SessionStart, SessionStartFacts};
use wmonad_proto::wire::Framed;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::tap::RecordingTap;
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::{FakeWmProgram, frame_types, missing_wm, version as v};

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
    program.command()
}

/// Supervise `chain` until it gives up, ending each WM that joins by
/// closing its socket. `on_join` runs at each join with the clock.
#[track_caller]
fn supervised(chain: Vec<WmCommand>, on_join: impl Fn(&FakeClock) + 'static) -> Vec<Seen> {
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let moved = clock.clone();
    restarted(
        chain,
        Rc::new(NoTap),
        clock,
        1,
        |_, _| {},
        move |_, _| {
            on_join(&moved);
            false
        },
    )
}

/// Supervise `chain` until it has given up `ends` times. `before` runs
/// once the supervisor is set up, before the loop turns. At each report,
/// `on_report` gets what was seen and the restarter; at a join it says
/// whether to keep the WM, whose socket then stays open, or to end it by
/// closing its socket.
#[track_caller]
fn restarted(
    chain: Vec<WmCommand>,
    tap: Rc<dyn Tap>,
    clock: FakeClock,
    ends: usize,
    before: impl FnOnce(&Restarter<usize>, &LoopHandle<'static, usize>),
    on_report: impl FnMut(&Seen, &Restarter<usize>) -> bool + 'static,
) -> Vec<Seen> {
    let mut event_loop: EventLoop<'static, usize> =
        EventLoop::try_new().expect("make an event loop");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let heard = Rc::clone(&seen);
    let restarter: Rc<RefCell<Option<Restarter<usize>>>> = Rc::new(RefCell::new(None));
    let restarts = Rc::clone(&restarter);
    let kept: Rc<RefCell<Vec<JoinedWm>>> = Rc::new(RefCell::new(Vec::new()));
    let keeps = Rc::clone(&kept);
    let mut on_report = on_report;
    let mut seeds = 100..;
    let handed = supervise(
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
            tap,
            output: WmOutput::Inherited,
            chords: ReservedChords::default(),
        },
        {
            let clock: Arc<dyn wmonad_comp::clock::Clock> = Arc::new(clock);
            clock
        },
        move || seeds.next().expect("seeds"),
        move |report, gave_up: &mut usize| {
            let restarts_now = restarts.borrow().clone().expect("the restarter");
            match report {
                // Dropping the joined WM closes its socket, so it exits.
                Supervised::Joined(joined) => {
                    let now = Seen::Joined {
                        link: joined.link,
                        spawn: joined.start.spawn,
                        seed: joined.start.rng_seed,
                    };
                    heard.borrow_mut().push(now.clone());
                    if on_report(&now, &restarts_now) {
                        keeps.borrow_mut().push(joined);
                    }
                }
                // The compositor raises a diagnostic for each; the
                // supervisor's own tests follow its starts.
                Supervised::Exited(_) | Supervised::Refused(_) | Supervised::StartFailed(_) => {}
                Supervised::GaveUp => {
                    heard.borrow_mut().push(Seen::GaveUp);
                    *gave_up += 1;
                    on_report(&Seen::GaveUp, &restarts_now);
                }
            }
        },
    );
    before(&handed, &event_loop.handle());
    *restarter.borrow_mut() = Some(handed);
    let mut gave_up = 0;
    until_filled("end of the chain", &mut None, |done| {
        event_loop
            .dispatch(Some(Duration::from_millis(100)), &mut gave_up)
            .expect("dispatch");
        if gave_up >= ends {
            *done = Some(());
        }
    });
    drop(kept);
    seen.take()
}

/// What a chain of `first` and then a WM that agrees on version 1.0 does.
fn before_a_good_wm(first: WmCommand) -> Vec<Seen> {
    let good = link(&FakeWmProgram::hello(vec![v(1, 0)]));
    supervised(vec![first, good], |_| {})
}

/// A WM of the command at `link` that joined as start `spawn` with `seed`.
const fn joined(link: usize, spawn: u32, seed: u64) -> Seen {
    Seen::Joined { link, spawn, seed }
}

#[test]
fn waits_three_failures_step_down_marks_the_fallback() {
    let tap = Rc::new(RecordingTap::default());
    let seen = restarted(
        vec![
            link(&FakeWmProgram::exits(1)),
            link(&FakeWmProgram::hello(vec![v(1, 0)])),
        ],
        Rc::<RecordingTap>::clone(&tap),
        FakeClock::at(Timestamp::UNIX_EPOCH),
        1,
        |_, _| {},
        |_, _| false,
    );
    assert_eq!(seen.first(), Some(&joined(1, 3, 103)));
    // Each WM that failed is marked under its own spawn number, then the
    // step down to the next WM, which joins and later exits as a joined
    // WM does.
    assert_eq!(
        tap.marks()[..9],
        [
            Marker::WmSpawned { spawn: 0 },
            Marker::WmExited { spawn: 0 },
            Marker::WmSpawned { spawn: 1 },
            Marker::WmExited { spawn: 1 },
            Marker::WmSpawned { spawn: 2 },
            Marker::WmExited { spawn: 2 },
            Marker::Fallback,
            Marker::WmSpawned { spawn: 3 },
            Marker::WmExited { spawn: 3 },
        ]
    );
    // The hello of the WM that joined moved under its spawn number.
    // The WMs that failed exited before any bytes moved, and the good
    // WM's hello came under its own number, as did each later one's.
    assert_eq!(tap.spawns().first(), Some(&3));
    assert_all!(
        "the spawns the hellos' bytes moved under",
        "the spawn of a WM that said hello",
        &tap.spawns(),
        |spawn: &u32| *spawn >= 3
    );
    // The chain steps down once to the good WM and once past it: only
    // the step to a WM is a fallback.
    assert_eq!(
        tap.marks()
            .iter()
            .filter(|mark| **mark == Marker::Fallback)
            .count(),
        1,
        "only a step down to a WM marks the tap: {:?}",
        tap.marks()
    );
}

#[test]
fn waits_a_wm_that_exits_starts_again_until_three_failures_step_down() {
    let seen = supervised(vec![link(&FakeWmProgram::hello(vec![v(1, 0)]))], |_| {});
    assert_eq!(
        seen,
        [
            joined(0, 0, 100),
            joined(0, 1, 101),
            joined(0, 2, 102),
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
    let seen = before_a_good_wm(link(&FakeWmProgram::hello(vec![v(2, 0)])));
    // The refused WM was spawn 0 and seed 100; the next WM starts at once.
    assert_eq!(seen.first(), Some(&joined(1, 1, 101)));
    assert_eq!(seen.len(), 4);
}

#[test]
fn waits_a_wm_whose_hello_fails_counts_each_failure() {
    let seen = before_a_good_wm(link(&FakeWmProgram::exits(1)));
    // Three WMs spawned and failed their hello, with seeds 100 to 102.
    assert_eq!(seen.first(), Some(&joined(1, 3, 103)));
}

#[test]
fn waits_a_wm_that_cannot_spawn_counts_each_failure() {
    let seen = before_a_good_wm(missing_wm());
    // Three seeds went to starts that never spawned, so no WM started
    // before the one that joins.
    assert_eq!(seen.first(), Some(&joined(1, 0, 103)));
}

#[test]
fn waits_an_empty_chain_gives_up_at_once() {
    assert_eq!(supervised(Vec::new(), |_| {}), [Seen::GaveUp]);
}

/// A WM that records what it is sent in `record`.
fn recording(record: &Path) -> WmCommand {
    link(&FakeWmProgram::hello_recording(vec![v(1, 0)], record))
}

/// Whether the WM that records into `record` was told its hello agreed
/// and got its session start.
fn was_started(record: &Path) -> bool {
    frame_types(&std::fs::read(record).unwrap_or_default())
        .starts_with(&[HelloAck::FRAME_TYPE, SessionStart::FRAME_TYPE])
}

/// What the supervisor saw of a chain of one WM that says hello, where
/// each WM ends at its join but the `nth`, which stays until `restart`
/// ends it. `restart` runs at that join with the restarter.
fn restarted_at_join(nth: usize, restart: impl Fn(&Restarter<usize>) + 'static) -> Vec<Seen> {
    restarted_at_join_tapped(nth, Rc::new(NoTap), restart)
}

/// [`restarted_at_join`], with `tap` hearing the WMs.
fn restarted_at_join_tapped(
    nth: usize,
    tap: Rc<dyn Tap>,
    restart: impl Fn(&Restarter<usize>) + 'static,
) -> Vec<Seen> {
    let mut joins = 0;
    restarted(
        vec![link(&FakeWmProgram::hello(vec![v(1, 0)]))],
        tap,
        FakeClock::at(Timestamp::UNIX_EPOCH),
        1,
        |_, _| {},
        move |now, restarter| {
            if matches!(now, Seen::Joined { .. }) {
                joins += 1;
            }
            let kept = joins == nth;
            if kept {
                restart(restarter);
            }
            kept
        },
    )
}

/// What one restart at the first join shows: the WM it starts fails three
/// times before the chain is spent, one start more than if the restart
/// had counted as a failure.
const ONE_RESTART: [Seen; 5] = [
    joined(0, 0, 100),
    joined(0, 1, 101),
    joined(0, 2, 102),
    joined(0, 3, 103),
    Seen::GaveUp,
];

/// What the supervisor saw of `chain` when, the first time it gave up, a
/// restart named `wm`; it runs until it gives up again.
fn restarted_after_giving_up(chain: Vec<WmCommand>, wm: WmCommand) -> Vec<Seen> {
    let mut restarted_once = false;
    restarted(
        chain,
        Rc::new(NoTap),
        FakeClock::at(Timestamp::UNIX_EPOCH),
        2,
        |_, _| {},
        move |now, restarter| {
            if *now == Seen::GaveUp && !restarted_once {
                restarted_once = true;
                restarter.restart(Some(wm.clone()));
            }
            false
        },
    )
}

#[test]
fn waits_a_restart_ends_the_joined_wm_and_starts_the_new_first_one_with_no_failure() {
    let folder = tempfile::tempdir().expect("a scratch folder");
    let new = folder.path().join("new");
    let replacement = recording(&new);
    let seen = restarted_at_join(1, move |restarter| {
        restarter.restart(Some(replacement.clone()));
    });
    assert_eq!(seen, ONE_RESTART);
    assert!(was_started(&new), "the new WM joined");
}

#[test]
fn waits_a_restart_after_the_supervisor_gave_up_starts_the_first_wm_again() {
    let folder = tempfile::tempdir().expect("a scratch folder");
    let record = folder.path().join("wm");
    let seen = restarted_after_giving_up(vec![missing_wm()], recording(&record));
    // Three seeds went to the WM that never spawned.
    assert_eq!(
        seen,
        [
            Seen::GaveUp,
            joined(0, 0, 103),
            joined(0, 1, 104),
            joined(0, 2, 105),
            Seen::GaveUp,
        ]
    );
    assert!(was_started(&record), "the WM joined after the restart");
}

#[test]
fn waits_a_restart_before_the_first_start_starts_the_new_first_wm() {
    let folder = tempfile::tempdir().expect("a scratch folder");
    let (old, new) = (folder.path().join("old"), folder.path().join("new"));
    let replacement = recording(&new);
    let seen = restarted(
        vec![recording(&old)],
        Rc::new(NoTap),
        FakeClock::at(Timestamp::UNIX_EPOCH),
        1,
        move |restarter, _| restarter.restart(Some(replacement)),
        |_, _| false,
    );
    assert_eq!(seen.first(), Some(&joined(0, 0, 100)));
    assert!(was_started(&new), "the new WM joined");
    assert!(!old.exists(), "the old WM never started");
}

/// What the supervisor saw when a restart to a WM recording into `new`
/// came while the hello of `first` ran: a timer due at once, inserted
/// after the supervisor's own start, fires right after that start.
fn restarted_during_the_hello(first: WmCommand, new: &Path) -> Vec<Seen> {
    let replacement = recording(new);
    restarted(
        vec![first],
        Rc::new(NoTap),
        FakeClock::at(Timestamp::UNIX_EPOCH),
        1,
        move |restarter, handle| {
            let restarter = restarter.clone();
            handle
                .insert_source(Timer::immediate(), move |_, (), _| {
                    restarter.restart(Some(replacement.clone()));
                    TimeoutAction::Drop
                })
                .expect("insert the restart's timer");
        },
        |_, _| false,
    )
}

#[test]
fn waits_a_wm_that_joins_after_a_restart_came_during_its_hello_is_ended_unreported() {
    let folder = tempfile::tempdir().expect("a scratch folder");
    let (old, new) = (folder.path().join("old"), folder.path().join("new"));
    let seen = restarted_during_the_hello(recording(&old), &new);
    // The first WM spawned and agreed, then ended without joining the
    // compositor: the new WM is the second spawn, and the first to join.
    assert_eq!(seen.first(), Some(&joined(0, 1, 101)));
    assert_eq!(seen.len(), 4);
    assert!(was_started(&new), "the new WM joined");
}

#[test]
fn waits_a_failed_hello_after_a_restart_came_during_it_counts_no_failure() {
    let folder = tempfile::tempdir().expect("a scratch folder");
    let new = folder.path().join("new");
    let seen = restarted_during_the_hello(link(&FakeWmProgram::exits(1)), &new);
    // The failed start was no failure: the new WM joins three times
    // before the chain is spent.
    assert_eq!(
        seen,
        [
            joined(0, 1, 101),
            joined(0, 2, 102),
            joined(0, 3, 103),
            Seen::GaveUp,
        ]
    );
}

#[test]
fn waits_a_restart_marks_the_ended_wm_s_exit_before_the_next_spawn() {
    let tap = Rc::new(RecordingTap::default());
    let seen = restarted_at_join_tapped(1, Rc::<RecordingTap>::clone(&tap), |restarter| {
        restarter.restart(None);
    });
    assert_eq!(seen, ONE_RESTART);
    assert_eq!(
        tap.marks()[..3],
        [
            Marker::WmSpawned { spawn: 0 },
            Marker::WmExited { spawn: 0 },
            Marker::WmSpawned { spawn: 1 },
        ]
    );
}

#[test]
fn waits_a_restart_clears_the_failures_counted_before_it() {
    // Two failures, then a restart of the third WM; from then on each WM
    // fails again.
    let seen = restarted_at_join(3, |restarter| restarter.restart(None));
    // Had the two failures stayed, the first after the restart would step
    // down; three more come before the chain is spent.
    assert_eq!(seen.len(), 7);
    assert_eq!(seen.last(), Some(&Seen::GaveUp));
}

#[test]
fn waits_a_second_restart_while_the_old_wm_ends_starts_one_new_wm() {
    let seen = restarted_at_join(1, |restarter| {
        restarter.restart(None);
        restarter.restart(None);
    });
    // As one restart: the old WM ends once, and one WM starts.
    assert_eq!(seen, ONE_RESTART);
}

#[test]
fn waits_a_restart_of_an_empty_chain_starts_the_wm_it_names() {
    let seen = restarted_after_giving_up(Vec::new(), link(&FakeWmProgram::hello(vec![v(1, 0)])));
    assert_eq!(seen.first(), Some(&Seen::GaveUp));
    assert_eq!(seen.get(1), Some(&joined(0, 0, 100)));
    assert_eq!(seen.last(), Some(&Seen::GaveUp));
}
