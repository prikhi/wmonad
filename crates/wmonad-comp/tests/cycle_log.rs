//! The record of each manage cycle's round trip: the answer to the cycle
//! in flight logs, at `debug` under `comp.wm.cycle`, how long the cycle
//! took on the session's clock and how many commands came back; a late
//! answer logs none. A binary of its own, as the log capture asks.

use std::sync::Arc;
use std::time::Duration;

use test_assert::{assert_len, assert_some};
use wmonad_comp::log::{LogRecord, Value};
use wmonad_proto::generated::session::{ManageFinish, ManageStart};
use wmonad_test_support::log::{capture, field, of_target};
use wmonad_test_support::wm::session::{SessionRun, closed, raise};

/// The target of the round-trip records.
const TARGET: &str = "comp.wm.cycle";

/// Run one cycle under `filter`: it starts 2 ms after the session opens,
/// a late answer comes first, and its own answer, with two commands, 1.5
/// ms after it started. The records the session logged.
fn one_cycle(filter: &str) -> Vec<Arc<LogRecord>> {
    capture(filter, || {
        let mut run = SessionRun::new();
        run.clock.advance(Duration::from_millis(2));
        run.session.push(closed(1));
        run.turn();
        let start: ManageStart = run.wm.read_message();
        run.clock.advance(Duration::from_micros(1500));
        run.wm.send_message(&ManageFinish {
            seq: start.seq + 1,
            commands: vec![raise(9)],
            saved_state: None,
        });
        run.wm.send_message(&ManageFinish {
            seq: start.seq,
            commands: vec![raise(1), raise(2)],
            saved_state: None,
        });
        run.until_reports(1);
    })
}

#[test]
fn the_answer_to_the_cycle_in_flight_logs_its_round_trip() {
    let records = one_cycle("warn,comp.wm.cycle=debug");
    let cycle = of_target(&records, TARGET);
    assert_len!("the round-trip records, the late answer's none", 1, &cycle);
    let draft = cycle[0];
    // The manage span is on under any filter, so the record names its cycle.
    assert_eq!(draft.event, Some(1), "the record's cycle");
    let took = assert_some!("the record's took_us", field(draft, "took_us"));
    let commands = assert_some!("the record's commands", field(draft, "commands"));
    assert_eq!(
        (took, commands, draft.message.as_str()),
        (
            &Value::Uint(1500),
            &Value::Uint(2),
            "the WM answered the cycle"
        )
    );
}

#[test]
fn a_late_answer_is_dropped_with_a_warning_that_names_its_cycle() {
    let records = one_cycle("warn");
    let late = of_target(&records, "comp.wm.session");
    assert_len!("the late answer's warnings", 1, &late);
    assert_eq!(
        (late[0].message.as_str(), late[0].event),
        ("dropped a late answer from the WM", Some(2))
    );
}

#[test]
fn the_round_trip_is_not_logged_above_debug() {
    let records = one_cycle("warn,comp.wm.cycle=info");
    assert_len!(
        "the round-trip records at info",
        0,
        &of_target(&records, TARGET)
    );
}
