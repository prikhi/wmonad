//! Tests of the log hub, its sinks and its formats (`just test-rust
//! log_hub`).
//!
//! Tests that set a panic hook rely on nextest's one process per test.

#![expect(
    clippy::unwrap_used,
    reason = "the tests' helpers are test code and should fail loudly"
)]

mod follow;
mod format;
mod hub;
mod jsonl;
mod layer;
mod live;
mod panics;
mod read;
mod record;
mod show;
mod start;

use std::sync::Arc;

use jiff::Timestamp;
use wmonad_comp::log::{Draft, Level, LogRecord, Target};
use wmonad_test_support::log::{Probe, Seen};

/// A fixed wall time: 2026-12-21 08:00:00 UTC.
#[track_caller]
fn wall0() -> Timestamp {
    "2026-12-21T08:00:00Z".parse().unwrap()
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
