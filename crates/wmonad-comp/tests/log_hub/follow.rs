//! The hub's followers: the ring's records, then, for one that follows,
//! each new one, on a thread and a bounded queue of their own.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use test_assert::{assert_matches, assert_ok};
use wmonad_comp::log::{Caps, Follow, Hub, Process, QueueCaps};
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::log::{FollowerProbe, Heard};

use crate::{draft, wall0};

/// How long a test waits for a follower's thread.
const WAIT: Duration = Duration::from_secs(10);

/// What the follower heard next, as text: `record <message>`,
/// `dropped <count>`, `caught-up`, `at-gate` or `ended`.
#[track_caller]
fn next(heard: &Receiver<Heard>) -> String {
    match assert_ok!("what the follower heard next", heard.recv_timeout(WAIT)) {
        Heard::Record(seen) => format!("record {}", seen.record.draft().message),
        Heard::Dropped(count) => format!("dropped {count}"),
        Heard::CaughtUp => "caught-up".to_owned(),
        Heard::AtGate => "at-gate".to_owned(),
        Heard::Ended => "ended".to_owned(),
    }
}

/// The next `count` things the follower heard.
#[track_caller]
fn next_few(heard: &Receiver<Heard>, count: usize) -> Vec<String> {
    let mut few = Vec::new();
    for _ in 0..count {
        few.push(next(heard));
    }
    few
}

/// Fail unless the follower has ended and hears nothing more: its channel
/// closes, which comes just after it says it ended.
#[track_caller]
fn assert_silent(heard: &Receiver<Heard>) {
    assert_matches!(
        "what an ended follower hears next",
        heard.recv_timeout(WAIT),
        Err(RecvTimeoutError::Disconnected)
    );
}

fn hub() -> std::sync::Arc<Hub> {
    Hub::new(FakeClock::at(wall0()))
}

/// A hub whose ring and sink queues hold `records` records each, so a
/// follower's queue holds twice as many.
fn small_hub(records: usize) -> std::sync::Arc<Hub> {
    let queue = QueueCaps {
        records,
        bytes: 1 << 20,
    };
    Hub::with_caps(
        FakeClock::at(wall0()),
        Caps {
            ring_records: records,
            ring_bytes: 1 << 20,
            queue,
        },
    )
}

/// Start a live follower of `hub` that waits for a token before each
/// record, and return the sender of the tokens and what it hears.
#[track_caller]
fn gated_follower(hub: &Hub) -> (std::sync::mpsc::Sender<()>, Receiver<Heard>) {
    let (probe, open, heard) = FollowerProbe::gated();
    assert_ok!(
        "the follower's start",
        hub.follow(Box::new(probe), Follow::Live)
    );
    (open, heard)
}

/// Start a follower of `hub` that follows as `how` says, and return what
/// it hears.
#[track_caller]
fn follower(hub: &Hub, how: Follow) -> Receiver<Heard> {
    let (probe, heard) = FollowerProbe::new();
    assert_ok!("the follower's start", hub.follow(Box::new(probe), how));
    heard
}

#[test]
fn waits_a_live_follower_gets_the_ring_then_each_new_record() {
    let hub = hub();
    hub.record(Process::Comp, draft("a"));
    hub.record(Process::Wm, draft("b"));
    let heard = follower(&hub, Follow::Live);
    hub.record(Process::Comp, draft("c"));
    assert_eq!(
        next_few(&heard, 4),
        ["record a", "record b", "caught-up", "record c"]
    );
}

#[test]
fn waits_a_ring_follower_gets_the_ring_and_ends() {
    let hub = hub();
    hub.record(Process::Comp, draft("a"));
    let heard = follower(&hub, Follow::Ring);
    hub.record(Process::Comp, draft("b"));
    assert_eq!(next_few(&heard, 2), ["record a", "ended"]);
    assert_silent(&heard);
}

#[test]
fn waits_an_empty_ring_is_caught_up_at_once_or_ends_at_once() {
    let hub = hub();
    let (live, heard_live) = FollowerProbe::new();
    assert_ok!(
        "the live follower's start",
        hub.follow(Box::new(live), Follow::Live)
    );
    assert_eq!(next(&heard_live), "caught-up");
    let (ring, heard_ring) = FollowerProbe::new();
    assert_ok!(
        "the ring follower's start",
        hub.follow(Box::new(ring), Follow::Ring)
    );
    assert_eq!(next(&heard_ring), "ended");
}

#[test]
fn waits_a_follower_that_falls_behind_hears_how_many_were_dropped() {
    let hub = small_hub(1);
    let (open, heard) = gated_follower(&hub);
    assert_eq!(next(&heard), "caught-up");
    hub.record(Process::Comp, draft("1"));
    // The follower holds record 1 at its gate while five more come, and its
    // queue keeps the newest two.
    assert_eq!(next(&heard), "at-gate");
    for message in ["2", "3", "4", "5", "6"] {
        hub.record(Process::Comp, draft(message));
    }
    for _ in 0..3 {
        assert_ok!("a token for the gate", open.send(()));
    }
    assert_eq!(
        next_few(&heard, 6),
        [
            "record 1",
            "dropped 3",
            "at-gate",
            "record 5",
            "at-gate",
            "record 6"
        ]
    );
}

#[test]
fn waits_a_follower_keeps_a_full_ring_and_what_comes_while_it_starts() {
    let hub = small_hub(2);
    hub.record(Process::Comp, draft("1"));
    hub.record(Process::Comp, draft("2"));
    let (open, heard) = gated_follower(&hub);
    // The follower holds the ring's first record at its gate while two
    // more come: its queue has room for them beside the full ring.
    assert_eq!(next(&heard), "at-gate");
    hub.record(Process::Comp, draft("3"));
    hub.record(Process::Comp, draft("4"));
    for _ in 0..4 {
        assert_ok!("a token for the gate", open.send(()));
    }
    assert_eq!(
        next_few(&heard, 8),
        [
            "record 1",
            "at-gate",
            "record 2",
            "caught-up",
            "at-gate",
            "record 3",
            "at-gate",
            "record 4"
        ]
    );
}

#[test]
fn waits_closing_the_hub_ends_a_live_follower_once_it_wrote_what_it_holds() {
    let hub = hub();
    let heard = follower(&hub, Follow::Live);
    hub.record(Process::Comp, draft("a"));
    hub.close(WAIT);
    assert_eq!(next_few(&heard, 3), ["caught-up", "record a", "ended"]);
}

#[test]
fn waits_a_follower_whose_write_fails_ends_and_hears_no_more() {
    let hub = hub();
    hub.record(Process::Comp, draft("a"));
    hub.record(Process::Comp, draft("b"));
    let (probe, heard) = FollowerProbe::failing_after(1);
    assert_ok!(
        "the follower's start",
        hub.follow(Box::new(probe), Follow::Live)
    );
    assert_eq!(next_few(&heard, 2), ["record a", "ended"]);
    hub.record(Process::Comp, draft("c"));
    assert_silent(&heard);
}

#[test]
fn waits_the_ring_records_carry_the_wall_time_they_were_made_at() {
    let clock = FakeClock::at(wall0());
    let hub = Hub::new(clock.clone());
    hub.record(Process::Comp, draft("a"));
    clock.advance(Duration::from_secs(5));
    hub.record(Process::Comp, draft("b"));
    clock.advance(Duration::from_secs(5));
    let heard = follower(&hub, Follow::Ring);
    let mut walls = Vec::new();
    for _ in 0..2 {
        match assert_ok!("a ring record", heard.recv_timeout(WAIT)) {
            Heard::Record(seen) => walls.push(seen.wall),
            other => panic!("a ring record, not {other:?}"),
        }
    }
    let five = jiff::SignedDuration::from_secs(5);
    assert_eq!(
        walls,
        [
            wall0(),
            assert_ok!("wall0 + 5 s", wall0().checked_add(five))
        ]
    );
}
