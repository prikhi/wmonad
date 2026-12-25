//! The hub's followers: the ring's records, then, for one that follows,
//! each new one, on a thread and a bounded queue of their own.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use test_assert::{assert_matches, assert_ok};
use wmonad_comp::log::{
    Caps, Change, DirectiveError, Directives, Draft, Follow, FollowError, FollowerId, Hub,
    JsonlCaps, JsonlSink, LATEST, LIVE_TARGETS, Level, LiveFilter, Process, QueueCaps, Target,
    read_line,
};
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::log::{FollowerProbe, Heard, Probe, Seen};

use crate::{draft, wall0};

/// How long a test waits for a follower's thread.
const WAIT: Duration = Duration::from_secs(10);

/// What the follower heard next, as text: `record <message>`,
/// `dropped <count>`, `caught-up`, `notice <text>`, `at-gate` or `ended`.
#[track_caller]
fn next(heard: &Receiver<Heard>) -> String {
    match assert_ok!("what the follower heard next", heard.recv_timeout(WAIT)) {
        Heard::Record(seen) => format!("record {}", seen.record.draft().message),
        Heard::Dropped(count) => format!("dropped {count}"),
        Heard::CaughtUp => "caught-up".to_owned(),
        Heard::Notice(text) => format!("notice {text}"),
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
        hub.follow(Box::new(probe), Follow::Live, None)
    );
    (open, heard)
}

/// Start a follower of `hub` that follows as `how` says, with `filter` of
/// its own, and return what it hears.
#[track_caller]
fn follower(hub: &Hub, how: Follow, filter: Option<Directives>) -> Receiver<Heard> {
    let (probe, heard) = FollowerProbe::new();
    assert_ok!(
        "the follower's start",
        hub.follow(Box::new(probe), how, filter)
    );
    heard
}

#[test]
fn waits_a_live_follower_gets_the_ring_then_each_new_record() {
    let hub = hub();
    hub.record(Process::Comp, draft("a"));
    hub.record(Process::Wm, draft("b"));
    let heard = follower(&hub, Follow::Live, None);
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
    let heard = follower(&hub, Follow::Ring, None);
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
        hub.follow(Box::new(live), Follow::Live, None)
    );
    assert_eq!(next(&heard_live), "caught-up");
    let (ring, heard_ring) = FollowerProbe::new();
    assert_ok!(
        "the ring follower's start",
        hub.follow(Box::new(ring), Follow::Ring, None)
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
    let heard = follower(&hub, Follow::Live, None);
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
        hub.follow(Box::new(probe), Follow::Live, None)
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
    let heard = follower(&hub, Follow::Ring, None);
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

/// A draft at `level` for `target` saying `message`.
#[track_caller]
fn at(level: Level, target: &str, message: &str) -> Draft {
    Draft::new(
        level,
        Target::new(target.to_owned()).unwrap(),
        message.to_owned(),
    )
}

/// A follower's own filter, `text`, as the control socket reads it.
#[track_caller]
fn interest(text: &str) -> Directives {
    let change: Change = assert_ok!("the follower's directives", text.parse());
    change.interest()
}

/// Start `probe` as a live follower of `hub` with its own filter,
/// `wm.layout=trace`, and wait until it caught up, as it says on `heard`.
#[track_caller]
fn raised(hub: &Hub, probe: FollowerProbe, heard: &Receiver<Heard>) -> FollowerId {
    let id = assert_ok!(
        "the follower's start",
        hub.follow(
            Box::new(probe),
            Follow::Live,
            Some(interest("wm.layout=trace"))
        )
    );
    assert_eq!(next(heard), "caught-up");
    id
}

/// A hub that keeps to a live filter of `session`, and the filter.
#[track_caller]
fn filtered_hub(session: &str) -> (std::sync::Arc<Hub>, LiveFilter) {
    let live = LiveFilter::new(assert_ok!("the session's directives", session.parse()));
    let hub = Hub::filtered(FakeClock::at(wall0()), Caps::default(), live.clone());
    (hub, live)
}

/// The messages `seen` holds now, oldest first.
fn messages_seen(seen: &Receiver<Seen>) -> Vec<String> {
    seen.try_iter()
        .map(|seen| seen.record.draft().message.clone())
        .collect()
}

#[test]
fn waits_a_followers_filter_narrows_what_it_gets_and_raises_it_for_it_alone() {
    let (hub, _live) = filtered_hub("info");
    let (sink, written) = Probe::new("probe");
    assert_ok!("the sink's attach", hub.attach(vec![Box::new(sink)]));
    hub.record(Process::Comp, at(Level::Info, "comp.test", "ring"));
    hub.record(Process::Wm, at(Level::Info, "wm.layout", "ring layout"));
    let raised = follower(&hub, Follow::Live, Some(interest("wm.layout=trace")));
    let plain = follower(&hub, Follow::Live, None);
    // The ring's records are narrowed too.
    assert_eq!(next_few(&raised, 2), ["record ring layout", "caught-up"]);
    assert_eq!(
        next_few(&plain, 3),
        ["record ring", "record ring layout", "caught-up"]
    );
    assert_eq!(
        hub.record(Process::Comp, at(Level::Info, "comp.test", "kept")),
        Some(3)
    );
    assert_eq!(
        hub.record(Process::Wm, at(Level::Trace, "wm.layout.tall", "raised")),
        Some(4)
    );
    // What neither the session nor a follower takes gets no number.
    assert_eq!(
        hub.record(Process::Comp, at(Level::Debug, "comp.test", "dropped")),
        None
    );
    assert_eq!(
        hub.record(Process::Wm, at(Level::Info, "wm.layout", "last")),
        Some(5)
    );
    assert_eq!(next_few(&raised, 2), ["record raised", "record last"]);
    assert_eq!(next_few(&plain, 2), ["record kept", "record last"]);
    assert_ok!("the hub's flush", hub.flush(WAIT));
    assert_eq!(
        messages_seen(&written),
        ["ring", "ring layout", "kept", "last"]
    );
    let ring: Vec<String> = hub
        .ring()
        .iter()
        .map(|record| record.draft().message.clone())
        .collect();
    assert_eq!(ring, ["ring", "ring layout", "kept", "last"]);
}

#[test]
fn waits_a_followers_filter_counts_until_it_is_unfollowed() {
    let (hub, live) = filtered_hub("info");
    let (probe, heard) = FollowerProbe::new();
    let id = raised(&hub, probe, &heard);
    assert!(live.lets(tracing::Level::TRACE, "wm.layout"));
    hub.unfollow(id);
    assert_eq!(next(&heard), "ended");
    assert!(!live.lets(tracing::Level::TRACE, "wm.layout"));
    assert_eq!(live.effective(), live.current());
    assert_eq!(
        hub.record(Process::Wm, at(Level::Trace, "wm.layout", "late")),
        None
    );
    assert_silent(&heard);
    // Unfollowing again changes nothing.
    hub.unfollow(id);
}

#[test]
fn waits_the_other_followers_filters_stay_when_one_is_unfollowed() {
    let (hub, live) = filtered_hub("info");
    let (one, heard_one) = FollowerProbe::new();
    let first = assert_ok!(
        "the first follower's start",
        hub.follow(Box::new(one), Follow::Live, Some(interest("wm=debug")))
    );
    let (two, heard_two) = FollowerProbe::new();
    assert_ok!(
        "the second follower's start",
        hub.follow(
            Box::new(two),
            Follow::Live,
            Some(interest("wm.layout=trace"))
        )
    );
    assert_eq!(next(&heard_one), "caught-up");
    assert_eq!(next(&heard_two), "caught-up");
    assert_eq!(
        live.effective().to_string(),
        "info,wm=debug,wm.layout=trace"
    );
    hub.unfollow(first);
    assert_eq!(live.effective().to_string(), "info,wm.layout=trace");
}

#[test]
fn a_followers_filter_past_the_most_targets_is_refused() {
    let (hub, live) = filtered_hub("info");
    let many = |count: usize| {
        interest(
            &(0..count)
                .map(|n| format!("wm.t{n}=trace"))
                .collect::<Vec<_>>()
                .join(","),
        )
    };
    let (probe, _heard) = FollowerProbe::new();
    let refused = hub.follow(Box::new(probe), Follow::Live, Some(many(LIVE_TARGETS + 1)));
    assert_matches!(
        "the start of a follower with too many targets",
        refused,
        Err(FollowError::Filter(DirectiveError::TooMany))
    );
    assert_eq!(live.effective(), live.current());
    // Positive control: as many as the filter keeps start.
    let (fitting, heard) = FollowerProbe::new();
    assert_ok!(
        "the start of a follower with the most targets",
        hub.follow(Box::new(fitting), Follow::Live, Some(many(LIVE_TARGETS)))
    );
    assert_eq!(next(&heard), "caught-up");
}

#[test]
fn waits_a_followers_filter_does_not_change_the_session_file() {
    let dir = assert_ok!("the log folder", tempfile::tempdir());
    let (hub, _live) = filtered_hub("info");
    let sink = assert_ok!(
        "the session file",
        JsonlSink::open(dir.path(), JsonlCaps::default())
    );
    assert_ok!("the sink's attach", hub.attach(vec![Box::new(sink)]));
    let heard = follower(&hub, Follow::Live, Some(interest("wm=trace")));
    assert_eq!(next(&heard), "caught-up");
    hub.record(Process::Comp, at(Level::Info, "comp.test", "kept"));
    hub.record(Process::Wm, at(Level::Trace, "wm.layout", "raised"));
    assert_eq!(next(&heard), "record raised");
    hub.close(WAIT);
    let text = assert_ok!(
        "the session file's text",
        std::fs::read_to_string(dir.path().join(LATEST))
    );
    let messages: Vec<String> = text
        .lines()
        .map(|line| {
            assert_ok!("a line of the file", read_line(line))
                .record
                .draft()
                .message
                .clone()
        })
        .collect();
    assert_eq!(messages, ["kept"]);
}

#[test]
fn waits_a_followers_filter_goes_when_it_ended_before_it_is_unfollowed() {
    let (hub, live) = filtered_hub("info");
    let (probe, heard) = FollowerProbe::failing_after(0);
    let id = raised(&hub, probe, &heard);
    // Its first write fails, which ends it; the next record forgets it.
    hub.record(Process::Wm, at(Level::Info, "wm.layout", "first"));
    assert_eq!(next(&heard), "ended");
    hub.record(Process::Comp, at(Level::Info, "comp.test", "second"));
    hub.unfollow(id);
    assert_eq!(live.effective(), live.current());
}

#[test]
fn the_hubs_own_records_are_kept_whatever_the_filter() {
    let (hub, _live) = filtered_hub("off");
    assert_eq!(
        hub.record_kept(Process::Comp, at(Level::Warn, "comp.wm", "kept")),
        1
    );
    // Positive control: a record judged by the filter is dropped.
    assert_eq!(
        hub.record(Process::Comp, at(Level::Warn, "comp.wm", "judged")),
        None
    );
    let ring: Vec<String> = hub
        .ring()
        .iter()
        .map(|record| record.draft().message.clone())
        .collect();
    assert_eq!(ring, ["kept"]);
}

#[test]
fn waits_a_notice_reaches_the_followers_it_is_for() {
    let (hub, _live) = filtered_hub("info");
    let (probe, raised_heard) = FollowerProbe::new();
    let id = raised(&hub, probe, &raised_heard);
    let plain = follower(&hub, Follow::Live, None);
    assert_eq!(next(&plain), "caught-up");
    hub.notify_filtered("to the filtered");
    hub.notify_follower(id, "to one");
    // A marker after the notices: the plain follower heard none of them.
    hub.record(Process::Wm, at(Level::Info, "wm.layout", "marker"));
    assert_eq!(
        next_few(&raised_heard, 3),
        ["notice to the filtered", "notice to one", "record marker"]
    );
    assert_eq!(next(&plain), "record marker");
}
