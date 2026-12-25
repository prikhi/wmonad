//! The flood guard against a joined fake WM, its records read through the
//! shared capture. It is a test binary of its own: tracing caches whether
//! a log line is wanted across all threads, so a line that other tests
//! reach at the same moment with no subscriber could be missed by a scoped
//! capture.

use std::sync::Arc;
use std::time::Duration;

use test_assert::{assert_not_elem, assert_ok, hint};
use wmonad_comp::log::{Caps, FloodPolicy, Hub, Level, LiveFilter, LogRecord, Value};
use wmonad_proto::generated::log::{
    Level as WireLevel, LogBatch, LogDirective, LogFilterSet, Threshold,
};
use wmonad_proto::generated::session::ManageStart;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::{Fixture, follower_lines};
use wmonad_test_support::log::{capture, field, of_target};
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::FakeWm;
use wmonad_test_support::wm::log::{filter_set, record};

/// 10 records a second over 1 s flood; the first window is 20 ms, short
/// enough for the event loop's real timer to end it soon. The guard counts
/// on the fake clock, which each test moves by hand.
const POLICY: FloodPolicy = FloodPolicy {
    per_second: 10,
    over: Duration::from_secs(1),
    window: Duration::from_millis(20),
    longest: Duration::from_millis(80),
};

/// The records of one span that flood under [`POLICY`].
const FLOOD: usize = 10;

/// The live filter: the WM's own targets above `info`.
const LIVE: &str = "info,wm=debug,wm.layout=trace";

const LOWERED: &str = "the WM's log flooded; the filter it is sent is lowered to info";
const RESTORED: &str = "the WM gets the live log filter back";

/// A compositor with the live filter `live`, a log hub that keeps to it
/// and the flood policy [`POLICY`], a fake WM joined to it on a fake
/// clock, and the clock. The WM has read its first filter and its first
/// cycle.
#[track_caller]
fn flooding_fixture(live: &str) -> (Fixture, FakeWm, FakeClock) {
    let mut fixture = Fixture::new();
    let filter = LiveFilter::new(assert_ok(&hint!("the live directives"), live.parse()));
    fixture.headless.set_log_hub(Hub::filtered(
        FakeClock::at(jiff::Timestamp::UNIX_EPOCH),
        Caps::default(),
        filter.clone(),
    ));
    fixture.headless.set_log_filter(filter);
    fixture.headless.set_flood_policy(POLICY);
    let clock = FakeClock::at(jiff::Timestamp::UNIX_EPOCH);
    let wm = join(&mut fixture, &clock);
    (fixture, wm, clock)
}

/// A log follower's request with its own filter.
const FOLLOW_LAYOUT: &str =
    "{\"request\":\"log\",\"follow\":true,\"filter\":\"wm.layout=trace\"}\n";

/// What a filtered follower reads as the WM's filter is lowered.
const LOWERED_NOTICE: &str = "log:notice the WM's log flooded, so the WM makes no records above info for a while; those this filter asks for come back once the flood guard's window ends";

/// What a filtered follower reads as the lowering ends.
const RESTORED_NOTICE: &str = "log:notice the flood guard's window ended: the WM makes the records this filter asks for again";

/// Join a fake WM on `clock`, and read its first filter and cycle.
#[track_caller]
fn join(fixture: &mut Fixture, clock: &FakeClock) -> FakeWm {
    let mut wm = FakeWm::join(&mut fixture.headless, clock.clone());
    dispatch(fixture);
    let _filter: LogFilterSet = wm.read_message();
    let _first: ManageStart = wm.read_message();
    wm
}

#[track_caller]
fn dispatch(fixture: &mut Fixture) {
    assert_ok(&hint!("the dispatch"), fixture.headless.dispatch());
}

/// [`LIVE`] as the WM is sent it, as generation `generation`.
fn live(generation: u64) -> LogFilterSet {
    filter_set(
        generation,
        Threshold::Info,
        &[("wm", Threshold::Debug), ("wm.layout", Threshold::Trace)],
    )
}

/// [`LIVE`] lowered to `info`, as generation `generation`.
fn lowered(generation: u64) -> LogFilterSet {
    filter_set(
        generation,
        Threshold::Info,
        &[("wm", Threshold::Info), ("wm.layout", Threshold::Info)],
    )
}

/// Send a batch of `records` debug records whose queue dropped `dropped`
/// more, and let the compositor read it.
#[track_caller]
fn send_batch(fixture: &mut Fixture, wm: &mut FakeWm, records: usize, dropped: u64) {
    wm.send_message(&LogBatch {
        records: vec![record(WireLevel::Debug, "wm.layout", "laid out"); records],
        dropped,
        filter_generation: 1,
    });
    dispatch(fixture);
}

/// Run the compositor until the WM has something to read.
#[track_caller]
fn until_sent(what: &str, fixture: &mut Fixture, wm: &FakeWm) {
    until_filled(what, &mut None, |sent| {
        dispatch(fixture);
        if wm.has_input() {
            *sent = Some(());
        }
    });
}

/// The `comp.log.flood` records among `records`: level, message and the
/// `reason` field, when there is one.
fn flood_records(records: &[Arc<LogRecord>]) -> Vec<(Level, String, Option<Value>)> {
    of_target(records, "comp.log.flood")
        .into_iter()
        .map(|draft| {
            let reason = field(draft, "reason").cloned();
            (draft.level, draft.message.clone(), reason)
        })
        .collect()
}

/// The `window_ms` field of each lowering among `records`.
fn windows(records: &[Arc<LogRecord>]) -> Vec<Option<Value>> {
    of_target(records, "comp.log.flood")
        .into_iter()
        .filter(|draft| draft.level == Level::Warn)
        .map(|draft| field(draft, "window_ms").cloned())
        .collect()
}

#[test]
fn waits_log_flood_a_flooding_wm_is_sent_info_then_the_live_filter_again() {
    let (mut fixture, mut wm, clock) = flooding_fixture(LIVE);
    let mut control = fixture.connect();
    let records = capture("info", || {
        // Positive control: a span one record short makes no flood.
        send_batch(&mut fixture, &mut wm, FLOOD - 1, 0);
        assert!(!wm.has_input(), "no filter is sent before a flood");
        send_batch(&mut fixture, &mut wm, 1, 0);
        assert_eq!(wm.read_message::<LogFilterSet>(), lowered(2));
        // The user's levels stay as they are.
        let shown = control.ask(&mut fixture.headless, r#"{"request":"log-level"}"#);
        assert_eq!(shown["directives"], LIVE);
        assert!(!wm.has_input(), "showing the levels sends no filter");
        clock.advance(POLICY.window);
        until_sent("the live filter after the window", &mut fixture, &wm);
        assert_eq!(wm.read_message::<LogFilterSet>(), live(3));
    });
    assert_eq!(
        flood_records(&records),
        [
            (Level::Warn, LOWERED.to_owned(), None),
            (
                Level::Info,
                RESTORED.to_owned(),
                Some(Value::Text("window".to_owned()))
            ),
        ]
    );
    assert_eq!(windows(&records), [Some(Value::Uint(20))]);
}

#[test]
fn waits_log_flood_dropped_records_flood_and_a_flood_soon_after_doubles_the_window() {
    let (mut fixture, mut wm, clock) = flooding_fixture(LIVE);
    let records = capture("info", || {
        // One cycle's batch, its queue overrun: the records it dropped
        // count.
        send_batch(&mut fixture, &mut wm, 0, 1_000_000);
        assert_eq!(wm.read_message::<LogFilterSet>(), lowered(2));
        clock.advance(POLICY.window);
        until_sent("the first restore", &mut fixture, &wm);
        assert_eq!(wm.read_message::<LogFilterSet>(), live(3));
        // A flood within the next window, 40 ms, lowers the filter for
        // that long.
        send_batch(&mut fixture, &mut wm, 0, 1_000_000);
        assert_eq!(wm.read_message::<LogFilterSet>(), lowered(4));
    });
    assert_eq!(
        windows(&records),
        [Some(Value::Uint(20)), Some(Value::Uint(40))]
    );
}

#[test]
fn waits_log_flood_a_level_change_or_reset_restores_the_live_filter_at_once() {
    let (mut fixture, mut wm, _clock) = flooding_fixture(LIVE);
    let mut control = fixture.connect();
    let records = capture("info", || {
        send_batch(&mut fixture, &mut wm, FLOOD, 0);
        assert_eq!(wm.read_message::<LogFilterSet>(), lowered(2));
        control.ask(
            &mut fixture.headless,
            r#"{"request":"log-level","set":"user=debug"}"#,
        );
        let mut changed = live(3);
        changed.directives.push(LogDirective {
            target: "user".to_owned(),
            threshold: Threshold::Debug,
        });
        assert_eq!(wm.read_message::<LogFilterSet>(), changed);
        // A reset while lowered does the same.
        send_batch(&mut fixture, &mut wm, FLOOD, 0);
        let mut again = lowered(4);
        again.directives.push(LogDirective {
            target: "user".to_owned(),
            threshold: Threshold::Info,
        });
        assert_eq!(wm.read_message::<LogFilterSet>(), again);
        control.ask(
            &mut fixture.headless,
            r#"{"request":"log-level","reset":true}"#,
        );
        assert_eq!(wm.read_message::<LogFilterSet>(), live(5));
    });
    let by_level_change = (
        Level::Info,
        RESTORED.to_owned(),
        Some(Value::Text("log-level".to_owned())),
    );
    assert_eq!(
        flood_records(&records),
        [
            (Level::Warn, LOWERED.to_owned(), None),
            by_level_change.clone(),
            (Level::Warn, LOWERED.to_owned(), None),
            by_level_change,
        ]
    );
}

#[test]
fn waits_log_flood_a_wm_already_at_info_is_not_lowered() {
    let (mut fixture, mut wm, _clock) = flooding_fixture("debug,wm=info,user=warn,smithay=trace");
    let records = capture("info", || {
        send_batch(&mut fixture, &mut wm, FLOOD, 1_000_000);
        assert!(!wm.has_input(), "no filter is sent");
    });
    assert_eq!(flood_records(&records), []);
}

#[test]
fn waits_log_flood_a_wm_that_joins_after_a_lowering_gets_the_live_filter() {
    let (mut fixture, mut wm, clock) = flooding_fixture(LIVE);
    send_batch(&mut fixture, &mut wm, FLOOD, 0);
    assert_eq!(wm.read_message::<LogFilterSet>(), lowered(2));
    let mut next = FakeWm::join(&mut fixture.headless, clock);
    dispatch(&mut fixture);
    assert_eq!(next.read_message::<LogFilterSet>(), live(3));
    // Its guard is its own: a span one short of a flood sends nothing.
    let _first: ManageStart = next.read_message();
    send_batch(&mut fixture, &mut next, FLOOD - 1, 0);
    assert!(!next.has_input(), "no filter is sent before its own flood");
}

/// A follower with a filter of its own hears of a lowering, which its
/// filter keeps the flood guard's own records from: as it starts, as a
/// follower connects while it lasts, and as it ends.
#[test]
fn waits_log_flood_a_filtered_follower_hears_of_a_lowering_and_its_end() {
    let (mut fixture, mut wm, clock) = flooding_fixture(LIVE);
    let mut early = fixture.connect_sending(FOLLOW_LAYOUT);
    follower_lines(&mut early, &mut fixture.headless, |said, _| {
        said.last().is_some_and(|last| last == "log:caught-up")
    });
    until_sent("the filter with the follower's", &mut fixture, &wm);
    assert_eq!(wm.read_message::<LogFilterSet>(), live(2));
    send_batch(&mut fixture, &mut wm, FLOOD, 0);
    assert_eq!(wm.read_message::<LogFilterSet>(), lowered(3));
    // The flood's own records reach it too; the notice comes among them.
    follower_lines(&mut early, &mut fixture.headless, |said, _| {
        said.iter().any(|line| line == LOWERED_NOTICE)
    });
    // One that connects while the lowering lasts hears of it at once.
    let mut late = fixture.connect_sending(FOLLOW_LAYOUT);
    follower_lines(&mut late, &mut fixture.headless, |said, _| {
        said.iter().any(|line| line == LOWERED_NOTICE)
    });
    until_sent("the filter with the late follower's", &mut fixture, &wm);
    assert_eq!(wm.read_message::<LogFilterSet>(), lowered(4));
    clock.advance(POLICY.window);
    until_sent("the live filter after the window", &mut fixture, &wm);
    assert_eq!(wm.read_message::<LogFilterSet>(), live(5));
    for control in [&mut early, &mut late] {
        let said = follower_lines(control, &mut fixture.headless, |said, _| {
            said.iter().any(|line| line == RESTORED_NOTICE)
        });
        // Positive control: the lowering is told once, as it starts.
        assert_not_elem!(
            "the lines after the lowering",
            &LOWERED_NOTICE.to_owned(),
            &said
        );
    }
}
