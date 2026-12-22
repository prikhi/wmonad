//! Tests of the log hub, its sinks and its formats (`just test-rust
//! log_hub`).
//!
//! Tests that set a panic hook rely on nextest's one process per test.

#![expect(
    clippy::unwrap_used,
    reason = "the tests' helpers are test code and should fail loudly"
)]

#[path = "../support/mod.rs"]
mod support;

mod format;
mod hub;
mod jsonl;
mod layer;
mod panics;
mod record;
mod start;

use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use wmonad_comp::log::{Clock, Draft, Level, LogRecord, Sink, Target};

/// A clock tests set by hand.
#[derive(Clone, Debug)]
struct FakeClock {
    now: Arc<Mutex<(Duration, Timestamp)>>,
}

impl FakeClock {
    /// A clock at monotonic zero and the given wall time.
    fn at(wall: Timestamp) -> Self {
        Self {
            now: Arc::new(Mutex::new((Duration::ZERO, wall))),
        }
    }

    /// Move both clocks forward.
    fn advance(&self, by: Duration) {
        let mut now = lock(&self.now);
        now.0 += by;
        now.1 = now.1.checked_add(by).unwrap();
    }
}

impl Clock for FakeClock {
    fn mono(&self) -> Duration {
        lock(&self.now).0
    }

    fn wall(&self) -> Timestamp {
        lock(&self.now).1
    }
}

/// The mutex's value, even when a panicking holder poisoned it: the panic
/// tests poison locks on purpose.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A fixed wall time: 2026-12-21 08:00:00 UTC.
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
