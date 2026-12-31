//! The manage cycle's deadlines (`docs/architecture.md`, section 2.4) on a
//! joined WM's session, on a fake clock: a cycle unanswered past the hard
//! 2 s, or the third cycle past the soft 100 ms within 10 s, ends the
//! session, so the supervisor ends the WM and starts it again; each soft
//! miss is logged. A turn of the event loop looks at the deadlines, so a
//! headless compositor whose clock moved ends a hung WM's session too.
//! Every test here captures the log, so they keep a binary of their own.

use std::rc::Rc;
use std::time::Duration;

use serde_json::json;
use test_assert::{assert_matches, assert_one};
use wmonad_comp::log::Value;
use wmonad_comp::wm::deadline::Hung;
use wmonad_comp::wm::session::{SessionEnd, SessionReport};
use wmonad_comp::wm::tap::Marker;
use wmonad_proto::generated::session::ManageStart;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::Fixture;
use wmonad_test_support::log::{capturing, fields_of};
use wmonad_test_support::tap::RecordingTap;
use wmonad_test_support::wm::FakeWm;
use wmonad_test_support::wm::session::{SPAWN, SessionRun, closed};

const fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// Start a cycle for one more closed window, and read its `ManageStart`
/// as the WM does.
#[track_caller]
fn next_cycle(run: &mut SessionRun, window: u64) -> ManageStart {
    run.session.push(closed(window));
    run.turn();
    run.wm.read_message()
}

/// A session whose bytes and markers a recording tap hears.
fn tapped_run() -> (Rc<RecordingTap>, SessionRun) {
    let tap = Rc::new(RecordingTap::default());
    let run = SessionRun::tapped(Vec::new(), Rc::<RecordingTap>::clone(&tap));
    (tap, run)
}

/// Look at the deadlines, as a turn of the compositor's loop does.
fn check(run: &mut SessionRun) {
    run.session.check_deadlines(&mut run.reports);
}

/// The session's end, if it reported one.
fn end(run: &SessionRun) -> Option<&SessionEnd> {
    run.reports.iter().find_map(|report| match report {
        SessionReport::Ended(why) => Some(why),
        SessionReport::Commands { .. } | SessionReport::Log(_) => None,
    })
}

#[test]
fn waits_a_cycle_unanswered_for_the_hard_deadline_ends_the_session() {
    capturing("warn", |_| {
        let mut run = SessionRun::new();
        let start = next_cycle(&mut run, 1);
        run.clock.advance(ms(1999));
        check(&mut run);
        // Positive control: a millisecond before the hard deadline the
        // session goes on.
        assert_matches!("the end before the hard deadline", end(&run), None);
        run.clock.advance(ms(1));
        check(&mut run);
        assert_eq!(
            end(&run).map(ToString::to_string),
            Some(
                SessionEnd::Deadline(Hung::Unanswered {
                    seq: start.seq,
                    waited: ms(2000)
                })
                .to_string()
            )
        );
    });
}

#[test]
fn waits_a_cycle_unanswered_for_the_hard_deadline_marks_its_soft_then_hard_miss() {
    capturing("warn", |_| {
        let (tap, mut run) = tapped_run();
        let start = next_cycle(&mut run, 1);
        run.clock.advance(ms(150));
        check(&mut run);
        run.clock.advance(ms(1850));
        check(&mut run);
        assert_matches!("the end at the hard deadline", end(&run), Some(_));
        let miss = |hard| Marker::DeadlineMiss {
            spawn: SPAWN,
            seq: start.seq,
            hard,
        };
        assert_eq!(tap.marks(), [miss(false), miss(true)]);
    });
}

#[test]
fn waits_an_answer_before_the_hard_deadline_keeps_the_session_and_logs_its_soft_miss() {
    capturing("warn", |hub| {
        let mut run = SessionRun::new();
        let start = next_cycle(&mut run, 1);
        run.clock.advance(ms(150));
        check(&mut run);
        run.clock.advance(ms(1350));
        check(&mut run);
        run.answer_empty(&start);
        run.clock.advance(ms(5000));
        check(&mut run);
        assert_matches!("the end after an answer in time", end(&run), None);
        let waited = assert_one!(
            "the soft misses logged",
            fields_of(hub, "the WM missed the cycle's soft deadline", "waited_ms")
        );
        assert_eq!(waited, Value::Uint(150));
    });
}

#[test]
fn waits_the_third_soft_miss_within_ten_seconds_ends_the_session() {
    capturing("warn", |hub| {
        let mut run = SessionRun::new();
        for window in 1..=2 {
            let start = next_cycle(&mut run, window);
            run.clock.advance(ms(150));
            check(&mut run);
            run.answer_empty(&start);
            run.clock.advance(ms(3000));
        }
        // Positive control: two misses are no hung WM.
        assert_matches!("the end after two soft misses", end(&run), None);
        let _third = next_cycle(&mut run, 3);
        run.clock.advance(ms(150));
        check(&mut run);
        assert_eq!(
            end(&run).map(ToString::to_string),
            Some(
                SessionEnd::Deadline(Hung::Misses {
                    count: 3,
                    within: Duration::from_secs(10)
                })
                .to_string()
            )
        );
        assert_eq!(
            fields_of(hub, "the WM missed the cycle's soft deadline", "waited_ms"),
            [Value::Uint(150), Value::Uint(150)]
        );
    });
}

#[test]
fn waits_the_third_soft_miss_within_ten_seconds_marks_each_miss() {
    capturing("warn", |_| {
        let (tap, mut run) = tapped_run();
        let mut seqs = Vec::new();
        for window in 1..=2 {
            let start = next_cycle(&mut run, window);
            seqs.push(start.seq);
            run.clock.advance(ms(150));
            check(&mut run);
            run.answer_empty(&start);
            run.clock.advance(ms(3000));
        }
        let third = next_cycle(&mut run, 3);
        seqs.push(third.seq);
        run.clock.advance(ms(150));
        check(&mut run);
        assert_eq!(
            tap.marks(),
            seqs.into_iter()
                .map(|seq| Marker::DeadlineMiss {
                    spawn: SPAWN,
                    seq,
                    hard: false,
                })
                .collect::<Vec<_>>(),
            "each soft miss, the third included, marks the tap"
        );
    });
}

#[test]
fn waits_a_headless_compositor_s_loop_ends_a_hung_wm_s_session_when_its_clock_moves() {
    capturing("warn", |_| {
        let clock = FakeClock::at(jiff::Timestamp::UNIX_EPOCH);
        let mut fixture = Fixture::with_clock(clock.clone());
        let mut wm = FakeWm::join(&mut fixture.headless);
        fixture
            .headless
            .dispatch()
            .expect("the dispatch after the join");
        let _first: ManageStart = wm.read_message();
        let mut control = fixture.connect();
        let version = json!({"request": "version"}).to_string();
        // Positive control: the WM is joined while it is in time.
        let joined = control.ask(&mut fixture.headless, &version);
        assert_ne!(joined["wm"], serde_json::Value::Null, "{joined}");
        clock.advance(Duration::from_secs(2));
        fixture
            .headless
            .dispatch()
            .expect("the dispatch after the clock moved");
        let after = control.ask(&mut fixture.headless, &version);
        assert_eq!(after["wm"], serde_json::Value::Null, "{after}");
    });
}
