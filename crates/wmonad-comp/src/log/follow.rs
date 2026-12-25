//! Followers of the live log, such as `wmonad log` on the control socket.
//!
//! A follower gets the records the ring holds, then, when it follows, each
//! new one. Like a sink, it has its own thread and its own bounded queue, so
//! a reader that stops reading holds back only itself: past the caps it
//! loses its oldest records, and hears how many before the next one
//! (`docs/architecture.md`, section 4.7). A follower whose write fails has
//! gone, and its thread ends.

use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::thread;

use jiff::Timestamp;

use super::filter::Directives;
use super::record::LogRecord;
use super::sink::{QueueCaps, Shared};

/// Where a follower's records go.
pub trait Follower: Send + 'static {
    /// Called first, on the follower's thread, before any record.
    ///
    /// # Errors
    ///
    /// Fails when the follower has gone, which ends it.
    fn start(&mut self) -> io::Result<()> {
        Ok(())
    }

    /// Write one record, with the wall time the hub gives it.
    ///
    /// # Errors
    ///
    /// Fails when the follower has gone, which ends it.
    fn record(&mut self, record: &LogRecord, wall: Timestamp) -> io::Result<()>;

    /// Say that `count` records were dropped before the next one, because
    /// the follower fell behind.
    ///
    /// # Errors
    ///
    /// Fails when the follower has gone, which ends it.
    fn dropped(&mut self, count: u64) -> io::Result<()>;

    /// Say that the ring's records are all out, and new ones follow.
    ///
    /// # Errors
    ///
    /// Fails when the follower has gone, which ends it.
    fn caught_up(&mut self) -> io::Result<()>;
}

/// How long a follower stays, and what it gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Follow {
    /// It gets the ring's records and ends.
    Ring,
    /// It gets the ring's records, then each new one, until it goes or the
    /// hub closes. With a filter of its own, it also gets the new records
    /// that filter lets through, which the session does not keep.
    Live(Option<Directives>),
}

/// Start the thread that writes `shared`'s records to `follower`. The first
/// `ring` records queued are the ring's. One that `stays` gets the new
/// records after them.
pub(super) fn spawn(
    follower: Box<dyn Follower>,
    shared: &Arc<Shared>,
    ring: u64,
    stays: bool,
) -> io::Result<()> {
    let theirs = Arc::clone(shared);
    thread::Builder::new()
        .name("wmonad-log-follower".to_owned())
        .spawn(move || {
            // A panic ends the follower as its going does.
            panic::catch_unwind(AssertUnwindSafe(|| {
                run(follower, &theirs, ring, stays);
            }))
            .unwrap_or_default();
            // The hub stops feeding it.
            theirs.stop(true);
        })
        .map(drop)
}

/// The follower thread's loop. Returns when the follower has gone, the
/// ring is out and it does not follow, or the hub closed.
fn run(mut follower: Box<dyn Follower>, shared: &Shared, ring: u64, stays: bool) {
    if follower.start().is_err() {
        return;
    }
    let mut left = ring;
    if left == 0 && !caught_up(&mut *follower, stays) {
        return;
    }
    loop {
        let (item, dropped) = shared.next();
        if dropped > 0 {
            if follower.dropped(dropped).is_err() {
                return;
            }
            if left > 0 {
                left = left.saturating_sub(dropped);
                if left == 0 && !caught_up(&mut *follower, stays) {
                    return;
                }
            }
        }
        let Some(item) = item else { return };
        let written = follower.record(&item.record, item.wall);
        shared.retire(&item);
        if written.is_err() {
            return;
        }
        if left > 0 {
            left -= 1;
            if left == 0 && !caught_up(&mut *follower, stays) {
                return;
            }
        }
    }
}

/// Tell `follower` the ring is out. False when it ends here: it does not
/// stay, or it has gone.
fn caught_up(follower: &mut dyn Follower, stays: bool) -> bool {
    stays && follower.caught_up().is_ok()
}

/// A follower's caps: room for the whole ring and a sink queue's worth
/// more, so a follower that reads keeps the ring and what comes while it
/// starts.
pub(super) const fn caps(ring_records: usize, ring_bytes: usize, queue: QueueCaps) -> QueueCaps {
    QueueCaps {
        records: ring_records.saturating_add(queue.records),
        bytes: ring_bytes.saturating_add(queue.bytes),
    }
}
