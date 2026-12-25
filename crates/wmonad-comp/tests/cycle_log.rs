//! The record of each manage cycle's round trip: the answer to the cycle
//! in flight logs, at `debug` under `comp.wm.cycle`, how long the cycle
//! took on the session's clock and how many commands came back; a late
//! answer logs none. A binary of its own, as the log capture asks.

use std::sync::Arc;
use std::time::Duration;

use test_assert::{assert_len, assert_some};
use wmonad_comp::log::{LogRecord, Value};
use wmonad_proto::generated::session::{Command, Event, ManageFinish, ManageStart};
use wmonad_proto::generated::windows::{Closed, Raise};
use wmonad_test_support::log::{capture, field, of_target};
use wmonad_test_support::wm::session::SessionRun;

/// The target of the round-trip records.
const TARGET: &str = "comp.wm.cycle";

const fn closed(window: u64) -> Event {
    Event::WindowClosed(Closed { window })
}

const fn raise(window: u64) -> Command {
    Command::Raise(Raise { window })
}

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
        });
        run.wm.send_message(&ManageFinish {
            seq: start.seq,
            commands: vec![raise(1), raise(2)],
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
fn the_round_trip_is_not_logged_above_debug() {
    let records = one_cycle("warn,comp.wm.cycle=info");
    assert_len!(
        "the round-trip records at info",
        0,
        &of_target(&records, TARGET)
    );
}
