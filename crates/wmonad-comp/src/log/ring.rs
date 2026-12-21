//! The in-memory ring of recent records, which `wmonad log` reads.

use std::collections::VecDeque;

use super::record::LogRecord;

/// How much the ring keeps. It drops the oldest records when either cap
/// is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RingCaps {
    /// The most records the ring keeps.
    pub records: usize,
    /// The most bytes the ring keeps, as [`LogRecord::approx_bytes`]
    /// counts them.
    pub bytes: usize,
}

impl RingCaps {
    /// The session's caps: 10000 records or 4 MiB, whichever comes first.
    pub const SESSION: Self = Self {
        records: 10_000,
        bytes: 4 * 1024 * 1024,
    };
}

impl Default for RingCaps {
    fn default() -> Self {
        Self::SESSION
    }
}

/// A bounded ring of the newest records.
#[derive(Debug)]
pub(super) struct Ring {
    caps: RingCaps,
    records: VecDeque<LogRecord>,
    bytes: usize,
}

impl Ring {
    /// An empty ring with these caps.
    pub(super) const fn new(caps: RingCaps) -> Self {
        Self {
            caps,
            records: VecDeque::new(),
            bytes: 0,
        }
    }

    /// Add a record, then drop the oldest records until both caps hold.
    /// The newest record always stays, even when it alone is over the
    /// byte cap.
    pub(super) fn push(&mut self, record: LogRecord) {
        self.bytes += record.approx_bytes();
        self.records.push_back(record);
        while self.records.len() > 1
            && (self.records.len() > self.caps.records || self.bytes > self.caps.bytes)
        {
            if let Some(old) = self.records.pop_front() {
                self.bytes -= old.approx_bytes();
            }
        }
    }

    /// The newest `count` records, oldest first.
    pub(super) fn last(&self, count: usize) -> Vec<LogRecord> {
        let skip = self.records.len().saturating_sub(count);
        self.records.iter().skip(skip).cloned().collect()
    }

    /// How many records the ring holds.
    pub(super) fn len(&self) -> usize {
        self.records.len()
    }

    /// How many bytes the ring holds.
    pub(super) const fn bytes(&self) -> usize {
        self.bytes
    }
}
