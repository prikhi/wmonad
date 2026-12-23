//! Tests of the log hub, its sinks and its formats (`just test-rust
//! log_hub`).
//!
//! Tests that set a panic hook rely on nextest's one process per test.

#![expect(
    clippy::unwrap_used,
    reason = "the tests' helpers are test code and should fail loudly"
)]

mod format;
mod hub;
mod jsonl;
mod layer;
mod panics;
mod record;
mod start;

use std::io;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use jiff::Timestamp;
use wmonad_comp::log::{Draft, Level, LogRecord, Sink, Target};

/// A fixed wall time: 2026-12-21 08:00:00 UTC.
#[track_caller]
fn wall0() -> Timestamp {
    "2026-12-21T08:00:00Z".parse().unwrap()
}

/// What a probe saw: the record and the wall time it was given.
#[derive(Clone, Debug)]
struct Seen {
    record: Arc<LogRecord>,
    wall: Timestamp,
}

/// A sink that reports each record on a channel. With a gate, each write
/// first waits for one token.
struct Probe {
    name: &'static str,
    seen: Sender<Seen>,
    gate: Option<Receiver<()>>,
}

impl Probe {
    /// A probe and the receiver of what it sees.
    fn new(name: &'static str) -> (Self, Receiver<Seen>) {
        let (seen, rx) = mpsc::channel();
        (
            Self {
                name,
                seen,
                gate: None,
            },
            rx,
        )
    }

    /// A probe that waits for a token before each write, the sender of
    /// the tokens, and the receiver of what it sees.
    fn gated(name: &'static str) -> (Self, Sender<()>, Receiver<Seen>) {
        let (mut probe, rx) = Self::new(name);
        let (open, gate) = mpsc::channel();
        probe.gate = Some(gate);
        (probe, open, rx)
    }
}

impl Sink for Probe {
    fn name(&self) -> &str {
        self.name
    }

    fn write(&mut self, record: &LogRecord, wall: Timestamp) -> io::Result<()> {
        if let Some(gate) = &self.gate {
            gate.recv().map_err(io::Error::other)?;
        }
        self.seen
            .send(Seen {
                record: Arc::new(record.clone()),
                wall,
            })
            .map_err(io::Error::other)
    }
}

/// A draft with a fixed target and the given message.
#[track_caller]
fn draft(message: &str) -> Draft {
    Draft::new(
        Level::Info,
        Target::new("comp.test").unwrap(),
        message.to_owned(),
    )
}

/// The message of each record, in order.
fn messages(records: &[Arc<LogRecord>]) -> Vec<String> {
    records.iter().map(|r| r.draft().message.clone()).collect()
}
