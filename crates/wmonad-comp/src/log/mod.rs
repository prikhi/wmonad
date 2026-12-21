//! The log hub: one merged stream of log records from both processes.
//!
//! The compositor owns one [`LogHub`]. A [`HubLayer`] turns the
//! compositor's `tracing` events into records, and the WM's batches enter
//! the hub through [`LogHub::record`]. The hub gives each record a
//! sequence number and a monotonic time. Then it keeps the record in a
//! ring and queues it for the sinks: colored stderr and a JSONL file in
//! nested runs.
//!
//! No call here blocks on IO. The sinks run on their own thread behind a
//! bounded queue (`docs/agents/logging.md`).

mod format;
mod layer;
mod record;
mod ring;
mod sink;
mod target;

#[cfg(test)]
mod log_hub;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub use format::{format_json, format_text, rfc3339};
pub use layer::HubLayer;
pub use record::{Draft, Field, Level, Location, LogRecord, Process, Value};
pub use ring::RingCaps;
pub use sink::{
    JsonlSink, LATEST, Rotation, SINK_QUEUE, Sink, SinkThread, StderrSink, state_log_dir,
};
pub use target::{MAX_TARGET_BYTES, Target, TargetError};

use ring::Ring;

/// A source of monotonic time since the hub started.
pub trait Clock: Send {
    /// The time since the clock started. It never goes back.
    fn now(&mut self) -> Duration;
}

/// The real monotonic clock.
#[derive(Debug, Clone, Copy)]
pub struct MonotonicClock {
    start: Instant,
}

impl MonotonicClock {
    /// A clock that starts now.
    #[must_use]
    pub fn start() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Clock for MonotonicClock {
    fn now(&mut self) -> Duration {
        self.start.elapsed()
    }
}

/// The hub that merges, numbers and keeps every log record.
///
/// Clones share one hub.
#[derive(Clone)]
pub struct LogHub {
    inner: Arc<Mutex<Inner>>,
}

impl std::fmt::Debug for LogHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogHub").finish_non_exhaustive()
    }
}

/// The hub's state, behind its lock.
struct Inner {
    next_seq: u64,
    clock: Box<dyn Clock>,
    ring: Ring,
    sinks: Option<SinkThread>,
}

impl LogHub {
    /// A hub with the session's ring caps and the real monotonic clock.
    #[must_use]
    pub fn new() -> Self {
        Self::with(RingCaps::SESSION, Box::new(MonotonicClock::start()))
    }

    /// A hub with these ring caps and this clock.
    #[must_use]
    pub fn with(caps: RingCaps, clock: Box<dyn Clock>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                next_seq: 1,
                clock,
                ring: Ring::new(caps),
                sinks: None,
            })),
        }
    }

    /// Lock the state. A panic while the lock was held leaves the state
    /// whole, so a poisoned lock is still used.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Give the sinks to the hub. Records from now on go to them as well
    /// as to the ring. Sinks given earlier are closed first.
    pub fn attach(&self, sinks: SinkThread) {
        let old = self.lock().sinks.replace(sinks);
        // Closing joins the sink thread, which may log, so it happens
        // after the lock is released.
        drop(old);
    }

    /// Write what the sinks have queued, and stop them. The ring keeps
    /// working.
    pub fn close(&self) {
        let old = self.lock().sinks.take();
        drop(old);
    }

    /// Stamp a draft from `process` and add it to the stream.
    pub fn record(&self, process: Process, draft: Draft) {
        let mut inner = self.lock();
        let seq = inner.next_seq;
        inner.next_seq += 1;
        let mono = inner.clock.now();
        let record = LogRecord::stamp(draft, seq, mono, process);
        if let Some(sinks) = &inner.sinks {
            sinks.send(record.clone());
        }
        inner.ring.push(record);
    }

    /// The newest `count` records in the ring, oldest first.
    #[must_use]
    pub fn last(&self, count: usize) -> Vec<LogRecord> {
        self.lock().ring.last(count)
    }

    /// How many records the ring holds.
    #[must_use]
    pub fn ring_len(&self) -> usize {
        self.lock().ring.len()
    }

    /// How many bytes the ring holds, as [`LogRecord::approx_bytes`]
    /// counts them.
    #[must_use]
    pub fn ring_bytes(&self) -> usize {
        self.lock().ring.bytes()
    }

    /// How many records skipped the sinks because their queue was full.
    #[must_use]
    pub fn sink_drops(&self) -> u64 {
        self.lock().sinks.as_ref().map_or(0, SinkThread::dropped)
    }
}

impl Default for LogHub {
    fn default() -> Self {
        Self::new()
    }
}
