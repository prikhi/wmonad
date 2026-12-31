//! A golden of the merged stream: compositor events through the tracing
//! layer and WM records through the hub, in one numbered stream. The JSON
//! leaves out wall time, so the golden is the same on every run.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;

use super::capture::capturing;
use super::{Draft, Hub, Level, Process, Target, Value, json_line};
use crate::clock::Clock;

/// A clock that moves 1 ms each time it is read.
#[derive(Debug, Default)]
struct Ticks(Mutex<u64>);

impl Clock for Ticks {
    fn mono(&self) -> Duration {
        let mut ticks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *ticks += 1;
        Duration::from_millis(*ticks)
    }

    fn wall(&self) -> Timestamp {
        Timestamp::UNIX_EPOCH
    }
}

#[track_caller]
fn wm(level: Level, target: &'static str, message: &str) -> Draft {
    let mut draft = Draft::new(level, Target::new(target).unwrap(), message.to_owned());
    draft.event = Some(7);
    draft.generation = Some(1);
    draft
}

fn scenario(hub: &Hub) {
    tracing::info!(output = "headless-1", "output added");
    let mut layout = wm(Level::Debug, "wm.layout", "laid out");
    layout.windows = vec![3, 4];
    layout
        .fields
        .push(("layout".to_owned(), Value::Text("Tall".to_owned())));
    hub.record(Process::Wm, layout);
    tracing::debug!(win = 3_u64, "mapped");
    tracing::trace!("filtered out, never numbered");
    hub.record(Process::Wm, wm(Level::Warn, "user", "rule matched nothing"));
    tracing::warn!(err = "broken pipe", "could not flush clients");
}

#[test]
fn merged_stream_golden() {
    let stream = capturing("debug", Ticks::default(), |hub| {
        scenario(hub);
        let mut stream = String::new();
        for record in hub.ring() {
            json_line(&mut stream, &record, None);
        }
        stream
    });
    insta::assert_snapshot!(stream);
}
