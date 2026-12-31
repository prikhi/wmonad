//! Sinks and the thread that feeds each one.
//!
//! Every sink gets its own thread and its own bounded queue, so a sink
//! that blocks, such as a stderr pipe nobody reads, never holds back the
//! others or the event loop. A sink thread never logs through `tracing`:
//! that would take the hub's lock from the thread the hub may be waiting
//! on. It leaves notes in the hub's mailbox instead, and the hub turns them
//! into records.

use std::collections::VecDeque;
use std::io;
use std::mem;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};

use jiff::Timestamp;

use super::record::{Level, LogRecord};
use crate::clock::RealDeadline;

/// A place records are written to.
pub trait Sink: Send + 'static {
    /// A short name for notes about the sink, such as `stderr`.
    fn name(&self) -> &str;

    /// Write one record, with the wall time the hub gives it.
    ///
    /// # Errors
    ///
    /// Fails when the record could not be written. The sink thread notes
    /// the first failure in a row and keeps going.
    fn write(&mut self, record: &LogRecord, wall: Timestamp) -> io::Result<()>;

    /// Hand over the notes the sink made since the last call, such as a
    /// file it could not remove. The hub turns them into `warn` records.
    fn take_notes(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// How much one sink's queue holds before it drops its oldest records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueCaps {
    /// The most records.
    pub records: usize,
    /// The most bytes, as [`LogRecord::size`] counts them.
    pub bytes: usize,
}

/// Lock `mutex`, and go on with its data when a panicking thread left it
/// poisoned: a log record must never turn one panic into two.
pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // `wmonad_test_support::clock::lock` is the same line. It stays apart:
    // the compositor's own code may not depend on a test crate.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The most notes the mailbox holds before it counts the rest as lost.
const MAILBOX_CAP: usize = 64;

/// One note from a sink thread.
#[derive(Debug)]
pub(super) struct Note {
    pub(super) level: Level,
    pub(super) sink: String,
    pub(super) message: String,
}

/// Notes sink threads leave for the hub.
#[derive(Debug, Default)]
pub(super) struct Mailbox {
    inner: Mutex<MailboxInner>,
}

#[derive(Debug, Default)]
struct MailboxInner {
    notes: VecDeque<Note>,
    lost: u64,
}

impl Mailbox {
    fn note(&self, level: Level, sink: &str, message: String) {
        let mut inner = lock(&self.inner);
        if inner.notes.len() < MAILBOX_CAP {
            inner.notes.push_back(Note {
                level,
                sink: sink.to_owned(),
                message,
            });
        } else {
            inner.lost += 1;
        }
    }

    /// Take every note, and how many were lost to the cap.
    pub(super) fn take(&self) -> (VecDeque<Note>, u64) {
        let mut inner = lock(&self.inner);
        (mem::take(&mut inner.notes), mem::take(&mut inner.lost))
    }
}

/// A record on its way to a sink.
#[derive(Debug)]
pub(super) struct Item {
    pub(super) record: Arc<LogRecord>,
    pub(super) wall: Timestamp,
}

#[derive(Debug, Default)]
struct Queue {
    items: VecDeque<Item>,
    bytes: usize,
    /// Records ever accepted.
    pushed: u64,
    /// Records written, failed or dropped.
    retired: u64,
    /// Records dropped since the thread last noted it.
    dropped: u64,
    /// Notices for a log follower that its thread has not taken, oldest
    /// first, at most [`NOTICES`].
    notices: VecDeque<String>,
    closing: bool,
    dead: bool,
    finished: bool,
}

/// The most notices a follower's queue keeps; past them the oldest goes.
const NOTICES: usize = 16;

/// What a log follower's thread takes from its queue at once.
#[derive(Debug)]
pub(super) struct Taken {
    /// The next record, or `None`, which ends the thread when no notice
    /// came either.
    pub(super) item: Option<Item>,
    /// How many records were dropped before it.
    pub(super) dropped: u64,
    /// The notices that came since the last take, oldest first.
    pub(super) notices: Vec<String>,
}

/// What the hub and a sink thread share.
#[derive(Debug)]
pub(super) struct Shared {
    name: String,
    caps: QueueCaps,
    queue: Mutex<Queue>,
    changed: Condvar,
    thread: OnceLock<ThreadId>,
}

impl Shared {
    /// An empty queue for the thread named `name`.
    pub(super) fn new(name: &str, caps: QueueCaps) -> Self {
        Self {
            name: name.to_owned(),
            caps,
            queue: Mutex::new(Queue::default()),
            changed: Condvar::new(),
            thread: OnceLock::new(),
        }
    }

    /// Whether the thread stopped, so nothing more it is given is written.
    pub(super) fn finished(&self) -> bool {
        lock(&self.queue).finished
    }

    /// Queue `item`, dropping the oldest records past the caps. The newest
    /// record always stays.
    pub(super) fn push(&self, item: Item) {
        let mut q = lock(&self.queue);
        if q.dead || q.closing {
            return;
        }
        q.pushed += 1;
        q.bytes += item.record.size();
        q.items.push_back(item);
        while (q.items.len() > self.caps.records || q.bytes > self.caps.bytes) && q.items.len() > 1
        {
            if let Some(old) = q.items.pop_front() {
                q.bytes -= old.record.size();
                q.retired += 1;
                q.dropped += 1;
            }
        }
        drop(q);
        self.changed.notify_all();
    }

    /// How many records were ever queued: a flush waits until this many
    /// are retired.
    pub(super) fn pushed(&self) -> u64 {
        lock(&self.queue).pushed
    }

    /// Whether the calling thread is this sink's thread.
    pub(super) fn is_current_thread(&self) -> bool {
        self.thread.get() == Some(&thread::current().id())
    }

    /// Wait until `target` records are retired or the sink died. False when
    /// `deadline` passed first.
    pub(super) fn wait_retired(&self, target: u64, deadline: RealDeadline) -> bool {
        self.wait_until(deadline, |q| q.retired >= target || q.dead)
    }

    /// Wait until `done` holds for the queue. False when `deadline` passed
    /// first.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the guard is held across the condvar wait on purpose"
    )]
    fn wait_until(&self, deadline: RealDeadline, done: impl Fn(&Queue) -> bool) -> bool {
        let mut q = lock(&self.queue);
        while !done(&q) {
            let left = deadline.left();
            if left.is_zero() {
                return false;
            }
            q = self
                .changed
                .wait_timeout(q, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    /// Tell the thread to write what it holds and stop.
    pub(super) fn close(&self) {
        lock(&self.queue).closing = true;
        self.changed.notify_all();
    }

    /// Wait until the thread stopped. False when `deadline` passed first.
    pub(super) fn wait_finished(&self, deadline: RealDeadline) -> bool {
        self.wait_until(deadline, |q| q.finished)
    }

    /// The next item, and how many were dropped before it. `None` once the
    /// queue is closing and empty.
    pub(super) fn next(&self) -> (Option<Item>, u64) {
        let taken = self.take(false);
        (taken.item, taken.dropped)
    }

    /// For a log follower's thread: the next item, how many were dropped
    /// before it and the notices that came since the last take, as soon as
    /// any of them is there. The item is `None` once the queue is closing
    /// and empty, or when only notices came.
    pub(super) fn next_or_notices(&self) -> Taken {
        self.take(true)
    }

    /// Give a log follower's thread `text`, at once if it waits.
    pub(super) fn notify(&self, text: String) {
        let mut q = lock(&self.queue);
        if q.dead || q.closing {
            return;
        }
        if q.notices.len() == NOTICES {
            q.notices.pop_front();
        }
        q.notices.push_back(text);
        drop(q);
        self.changed.notify_all();
    }

    fn take(&self, notices: bool) -> Taken {
        let mut q = lock(&self.queue);
        loop {
            let ready = !q.items.is_empty() || q.closing || (notices && !q.notices.is_empty());
            if ready {
                let item = q.items.pop_front();
                return Taken {
                    item,
                    dropped: mem::take(&mut q.dropped),
                    notices: if notices {
                        q.notices.drain(..).collect()
                    } else {
                        Vec::new()
                    },
                };
            }
            q = self.changed.wait(q).unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub(super) fn retire(&self, item: &Item) {
        let mut q = lock(&self.queue);
        q.retired += 1;
        q.bytes -= item.record.size();
        drop(q);
        self.changed.notify_all();
    }

    /// End the sink for good: everything queued counts as retired.
    pub(super) fn stop(&self, dead: bool) {
        let mut q = lock(&self.queue);
        let left = q.items.len() as u64;
        q.items.clear();
        q.bytes = 0;
        q.retired += left;
        q.dead |= dead;
        q.finished = true;
        drop(q);
        self.changed.notify_all();
    }
}

/// One sink's thread and queue, owned by the hub.
#[derive(Debug)]
pub(super) struct SinkThread {
    pub(super) shared: Arc<Shared>,
    handle: Option<JoinHandle<()>>,
}

impl SinkThread {
    /// Start a thread that writes to `sink`.
    pub(super) fn spawn(
        sink: Box<dyn Sink>,
        caps: QueueCaps,
        mailbox: Arc<Mailbox>,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared::new(sink.name(), caps));
        let theirs = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name(format!("wmonad-log-{}", shared.name))
            .spawn(move || run(sink, &theirs, &mailbox))?;
        Ok(Self {
            shared,
            handle: Some(handle),
        })
    }

    /// Join the thread if it stopped by `deadline`; else leave it running
    /// on its own.
    pub(super) fn join_by(mut self, deadline: RealDeadline) {
        if self.shared.wait_finished(deadline)
            && let Some(handle) = self.handle.take()
        {
            // The thread catches its sink's panics, so it ends cleanly.
            handle.join().unwrap_or_default();
        }
    }
}

/// The sink thread's loop.
fn run(mut sink: Box<dyn Sink>, shared: &Shared, mailbox: &Mailbox) {
    // Only this thread sets it, once.
    shared
        .thread
        .set(thread::current().id())
        .unwrap_or_default();
    let mut failing = false;
    loop {
        let (item, dropped) = shared.next();
        if dropped > 0 {
            mailbox.note(
                Level::Warn,
                &shared.name,
                format!("dropped {dropped} records: the sink fell behind"),
            );
        }
        let Some(item) = item else { break };
        let written = panic::catch_unwind(AssertUnwindSafe(|| {
            (sink.write(&item.record, item.wall), sink.take_notes())
        }));
        let Ok((result, notes)) = written else {
            mailbox.note(
                Level::Error,
                &shared.name,
                "panicked while writing, so it is closed".to_owned(),
            );
            shared.retire(&item);
            shared.stop(true);
            return;
        };
        for note in notes {
            mailbox.note(Level::Warn, &shared.name, note);
        }
        match result {
            Ok(()) if failing => {
                failing = false;
                mailbox.note(Level::Info, &shared.name, "writes again".to_owned());
            }
            Err(err) if !failing => {
                failing = true;
                mailbox.note(
                    Level::Warn,
                    &shared.name,
                    format!("could not write a record: {err}"),
                );
            }
            Ok(()) | Err(_) => {}
        }
        shared.retire(&item);
    }
    shared.stop(false);
}
