//! The record hub: it numbers every record, keeps the newest in a ring and
//! hands each one to the sinks and the log followers.
//!
//! A hub that keeps to a live filter judges each record by it: the ring,
//! the sinks and a follower with no filter get only what the session's
//! filter lets through, and a follower with a filter of its own gets only
//! what that filter lets through. A record that none of them takes is
//! dropped before it gets a number, so the producers may make more than
//! the session keeps, as a follower's filter asks
//! (`docs/agents/logging.md`).

use std::cell::Cell;
use std::collections::VecDeque;
use std::io;
use std::ops::{Deref, DerefMut};
use std::panic::{self, PanicHookInfo};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};
use thiserror::Error;

use super::filter::{DirectiveError, Directives, LiveFilter};
use super::follow::{self, Follow, Follower};
use super::record::{Draft, Level, Location, LogRecord, Process, Target, Value};
use super::sink::{Item, Mailbox, QueueCaps, Shared, Sink, SinkThread, lock};

/// The ring keeps at most this many records.
pub const RING_RECORDS: usize = 10_000;
/// The ring keeps at most this many bytes of records.
pub const RING_BYTES: usize = 4 * 1024 * 1024;
/// Each sink's queue holds at most this many records.
pub const QUEUE_RECORDS: usize = 8192;
/// Each sink's queue holds at most this many bytes of records.
pub const QUEUE_BYTES: usize = 4 * 1024 * 1024;
/// How long a panic waits for the sinks to write what they hold.
pub const PANIC_WAIT: Duration = Duration::from_secs(2);
/// How long the panic hook waits for another thread to let go of the hub's
/// lock before it gives up on adding the panic record.
const PANIC_LOCK_WAIT: Duration = Duration::from_millis(500);

thread_local! {
    /// The address of the hub whose lock this thread holds, or 0. A panic
    /// on a thread that holds the lock cannot add its record, and must not
    /// wait for a lock that is never let go.
    static HOLDING: Cell<usize> = const { Cell::new(0) };
}

/// The hub's lock, held: marks the thread as holding it until dropped.
struct Held<'a> {
    guard: MutexGuard<'a, State>,
    previous: usize,
}

impl Held<'_> {
    fn new<'a>(hub: &Hub, guard: MutexGuard<'a, State>) -> Held<'a> {
        let previous = HOLDING.with(|h| h.replace(hub.address()));
        Held { guard, previous }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        HOLDING.with(|h| h.set(self.previous));
    }
}

impl Deref for Held<'_> {
    type Target = State;

    fn deref(&self) -> &State {
        &self.guard
    }
}

impl DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.guard
    }
}

/// Where the hub reads the time.
pub trait Clock: Send + Sync + 'static {
    /// Monotonic time since the hub started.
    fn mono(&self) -> Duration;
    /// The wall time now.
    fn wall(&self) -> Timestamp;
}

/// The real clocks.
#[derive(Clone, Copy, Debug)]
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    /// A clock whose monotonic time starts now.
    #[must_use]
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn mono(&self) -> Duration {
        self.start.elapsed()
    }

    fn wall(&self) -> Timestamp {
        Timestamp::now()
    }
}

impl Clock for Arc<dyn Clock> {
    fn mono(&self) -> Duration {
        (**self).mono()
    }

    fn wall(&self) -> Timestamp {
        (**self).wall()
    }
}

/// The ring's and the sink queues' caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    /// The most records the ring keeps.
    pub ring_records: usize,
    /// The most bytes the ring keeps.
    pub ring_bytes: usize,
    /// Each sink queue's caps.
    pub queue: QueueCaps,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            ring_records: RING_RECORDS,
            ring_bytes: RING_BYTES,
            queue: QueueCaps {
                records: QUEUE_RECORDS,
                bytes: QUEUE_BYTES,
            },
        }
    }
}

/// Why sinks could not be attached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum AttachError {
    /// Sinks were attached before. The hub takes them once.
    #[error("the log hub already has its sinks")]
    AlreadyAttached,
    /// The hub was closed.
    #[error("the log hub is closed")]
    Closed,
}

/// Why a follower could not start.
#[derive(Debug, Error)]
pub enum FollowError {
    /// Its thread did not start.
    #[error("its thread did not start: {0}")]
    Thread(#[source] io::Error),
    /// Its filter, with the session's and the other followers', would hold
    /// too many targets.
    #[error(transparent)]
    Filter(#[from] DirectiveError),
}

/// A follower the hub feeds, to end it with [`Hub::unfollow`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FollowerId(u64);

/// A flush ran out of time before the sinks wrote what they held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("the log sinks did not write their records in time")]
pub struct FlushTimedOut;

/// The sinks' state: none yet, running, or closed for good.
#[derive(Debug)]
enum Sinks {
    Waiting,
    Attached(Vec<SinkThread>),
    Closed,
}

#[derive(Debug)]
struct Ring {
    records: VecDeque<Arc<LogRecord>>,
    bytes: usize,
}

#[derive(Debug)]
struct State {
    next_seq: u64,
    ring: Ring,
    sinks: Sinks,
    /// The followers that stay for new records.
    followers: Vec<Watcher>,
    /// The id the next follower gets.
    next_follower: u64,
}

/// A follower that stays for new records: its queue, and its own filter,
/// which narrows what it gets.
#[derive(Debug)]
struct Watcher {
    id: FollowerId,
    shared: Arc<Shared>,
    filter: Option<Directives>,
}

impl Watcher {
    /// Whether this follower takes a record at `level` for `target`: its
    /// own filter lets it through, or, with none, the session `kept` it.
    fn takes(&self, kept: bool, level: tracing::Level, target: &str) -> bool {
        self.filter
            .as_ref()
            .map_or(kept, |filter| filter.lets(level, target))
    }
}

/// The compositor's one record hub (`docs/architecture.md`, section 9).
pub struct Hub {
    state: Mutex<State>,
    /// The attached sinks' shared halves, for a flush that must not take
    /// `state`'s lock (a panicking thread may hold it).
    flushable: Mutex<Vec<Arc<Shared>>>,
    mailbox: Arc<Mailbox>,
    clock: Box<dyn Clock>,
    caps: Caps,
    /// The filter the session keeps to, and the followers' filters join.
    /// With none, the session keeps every record.
    filter: Option<LiveFilter>,
    /// Held while a follower comes or goes, so changes to the followers'
    /// filters reach the live filter one at a time and in order.
    changing: Mutex<()>,
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hub")
            .field("caps", &self.caps)
            .finish_non_exhaustive()
    }
}

/// What a flush waits for: the records each sink was given before it.
#[derive(Debug)]
pub struct FlushTicket {
    targets: Vec<(Arc<Shared>, u64)>,
}

impl FlushTicket {
    /// Wait until every sink wrote the records it was given before the
    /// ticket, or `timeout` passed. A sink's own thread does not wait for
    /// itself.
    ///
    /// # Errors
    ///
    /// Fails when `timeout` passed first.
    pub fn wait(self, timeout: Duration) -> Result<(), FlushTimedOut> {
        let deadline = Instant::now() + timeout;
        let mut done = true;
        for (shared, target) in &self.targets {
            if !shared.is_current_thread() {
                done &= shared.wait_retired(*target, deadline);
            }
        }
        if done { Ok(()) } else { Err(FlushTimedOut) }
    }
}

impl Hub {
    /// A hub with the default caps.
    #[must_use]
    pub fn new(clock: impl Clock) -> Arc<Self> {
        Self::with_caps(clock, Caps::default())
    }

    /// A hub with the given caps, which keeps every record it is given.
    #[must_use]
    pub fn with_caps(clock: impl Clock, caps: Caps) -> Arc<Self> {
        Self::build(clock, caps, None)
    }

    /// A hub with the given caps that keeps to `filter`: the ring and the
    /// sinks get the records the session's filter lets through, and the
    /// followers' filters join the effective filter.
    #[must_use]
    pub fn filtered(clock: impl Clock, caps: Caps, filter: LiveFilter) -> Arc<Self> {
        Self::build(clock, caps, Some(filter))
    }

    fn build(clock: impl Clock, caps: Caps, filter: Option<LiveFilter>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                next_seq: 1,
                ring: Ring {
                    records: VecDeque::new(),
                    bytes: 0,
                },
                sinks: Sinks::Waiting,
                followers: Vec::new(),
                next_follower: 1,
            }),
            flushable: Mutex::new(Vec::new()),
            mailbox: Arc::new(Mailbox::default()),
            clock: Box::new(clock),
            caps,
            filter,
            changing: Mutex::new(()),
        })
    }

    /// Add a record from `process`, and return its number, or `None` when
    /// neither the session nor a follower takes it. Never blocks on a sink.
    pub fn record(&self, process: Process, draft: Draft) -> Option<u64> {
        let mut state = self.hold();
        self.drain_notes(&mut state);
        self.add(&mut state, process, draft, Judge::ByFilter)
    }

    /// Add a record from `process` that the session keeps whatever its
    /// filter, such as the compositor's warnings about a WM's batch, and
    /// return its number. Never blocks on a sink.
    pub fn record_kept(&self, process: Process, draft: Draft) -> u64 {
        let mut state = self.hold();
        self.drain_notes(&mut state);
        self.add(&mut state, process, draft, Judge::Kept)
            .unwrap_or_default()
    }

    /// The records the ring holds, oldest first.
    #[must_use]
    pub fn ring(&self) -> Vec<Arc<LogRecord>> {
        self.hold().ring.records.iter().cloned().collect()
    }

    /// Start a thread for each sink, and give each the ring's records so
    /// far, with their own wall times. Sinks are attached once.
    ///
    /// # Errors
    ///
    /// Fails when sinks were attached before or the hub is closed.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the lock is held until the sinks are in place, so no record is missed"
    )]
    pub fn attach(&self, sinks: Vec<Box<dyn Sink>>) -> Result<(), AttachError> {
        let mut state = self.hold();
        match state.sinks {
            Sinks::Waiting => {}
            Sinks::Attached(_) => return Err(AttachError::AlreadyAttached),
            Sinks::Closed => return Err(AttachError::Closed),
        }
        let mut threads = Vec::with_capacity(sinks.len());
        let mut failed = Vec::new();
        for sink in sinks {
            let name = sink.name().to_owned();
            match SinkThread::spawn(sink, self.caps.queue, Arc::clone(&self.mailbox)) {
                Ok(thread) => threads.push(thread),
                Err(err) => failed.push(format!("could not start the {name} sink: {err}")),
            }
        }
        for item in self.ring_items(&state) {
            for thread in &threads {
                thread.shared.push(Item {
                    record: Arc::clone(&item.record),
                    wall: item.wall,
                });
            }
        }
        *lock(&self.flushable) = threads.iter().map(|t| Arc::clone(&t.shared)).collect();
        state.sinks = Sinks::Attached(threads);
        for message in failed {
            let draft = Draft::new(Level::Warn, log_target(), message);
            self.add(&mut state, Process::Comp, draft, Judge::Kept);
        }
        Ok(())
    }

    /// Start a follower: it gets the records the ring holds, then, when it
    /// follows [`Follow::Live`], each new one until it goes, the hub closes
    /// or [`Hub::unfollow`] ends it. It runs on its own thread, with a
    /// queue that holds the whole ring. With a `filter` of its own, it gets
    /// only the records that filter lets through. The effective filter
    /// takes in the filter of one that stays until it is unfollowed, so the
    /// producers make those records while it follows.
    ///
    /// # Errors
    ///
    /// Fails when its thread cannot start, or when its filter would make
    /// the effective filter hold too many targets.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the lock is held until the follower is in place, so no record is missed"
    )]
    pub fn follow(
        &self,
        follower: Box<dyn Follower>,
        how: Follow,
        filter: Option<Directives>,
    ) -> Result<FollowerId, FollowError> {
        let _changing = lock(&self.changing);
        let stays = how == Follow::Live;
        if stays && let (Some(live), Some(own)) = (&self.filter, &filter) {
            // The callsites learn the new filter outside the hub's lock, so
            // no producer waits on them.
            live.try_set_followers(self.followers_with(Some(own)))?;
        }
        let mut state = self.hold();
        let id = FollowerId(state.next_follower);
        state.next_follower += 1;
        let caps = follow::caps(
            self.caps.ring_records,
            self.caps.ring_bytes,
            self.caps.queue,
        );
        let shared = Arc::new(Shared::new("follower", caps));
        let ring: Vec<Item> = self
            .ring_items(&state)
            .into_iter()
            .filter(|item| {
                let draft = item.record.draft();
                filter
                    .as_ref()
                    .is_none_or(|own| own.lets(draft.level.into(), draft.target.as_str()))
            })
            .collect();
        let count = ring.len() as u64;
        for item in ring {
            shared.push(item);
        }
        if let Err(err) = follow::spawn(follower, &shared, count, stays) {
            drop(state);
            self.reset_followers();
            return Err(FollowError::Thread(err));
        }
        if stays {
            state.followers.push(Watcher { id, shared, filter });
        }
        Ok(id)
    }

    /// Give follower `id`, if it still follows, the notice `text`, after
    /// what it was given so far.
    pub fn notify_follower(&self, id: FollowerId, text: &str) {
        let state = self.hold();
        if let Some(watcher) = state.followers.iter().find(|w| w.id == id) {
            watcher.shared.notify(text.to_owned());
        }
    }

    /// Give each follower with a filter of its own the notice `text`: news
    /// about the records that filter asks for, which the filter itself may
    /// keep it from seeing.
    pub fn notify_filtered(&self, text: &str) {
        let state = self.hold();
        for watcher in state.followers.iter().filter(|w| w.filter.is_some()) {
            watcher.shared.notify(text.to_owned());
        }
    }

    /// Whether a follower with its own `filter` would start, as far as its
    /// filter goes: with the session's and the other followers', it holds
    /// no more targets than the live filter keeps. A caller that must keep
    /// what it hands the follower when it is refused asks this first.
    ///
    /// # Errors
    ///
    /// When [`Hub::follow`] would refuse the filter.
    pub fn admits(&self, filter: &Directives) -> Result<(), DirectiveError> {
        let Some(live) = &self.filter else {
            return Ok(());
        };
        self.followers_with(Some(filter))
            .map_or(Ok(()), |joined| live.fits(&joined))
    }

    /// End the follower `id`: the hub stops feeding it, its thread ends
    /// once it wrote what it holds, and its filter leaves the effective
    /// filter. That holds too for a follower that ended on its own, which
    /// the hub forgets at its next record.
    pub fn unfollow(&self, id: FollowerId) {
        let _changing = lock(&self.changing);
        let gone = {
            let mut state = self.hold();
            let at = state.followers.iter().position(|w| w.id == id);
            let gone = at.map(|at| state.followers.swap_remove(at));
            drop(state);
            gone
        };
        if let Some(gone) = gone {
            gone.shared.close();
        }
        self.reset_followers();
    }

    /// Make the filters of the followers the hub feeds the live filter's.
    /// The callsites learn a change outside the hub's lock.
    fn reset_followers(&self) {
        if let Some(live) = &self.filter {
            live.set_followers(self.followers_with(None));
        }
    }

    /// The union of the filters of the followers the hub feeds, and of
    /// `own` when there is one.
    fn followers_with(&self, own: Option<&Directives>) -> Option<Directives> {
        let state = self.hold();
        union(
            state
                .followers
                .iter()
                .filter_map(|w| w.filter.as_ref())
                .chain(own),
        )
    }

    /// The ring's records, oldest first, each with the wall time it was
    /// made at: now, less its age on the monotonic clock.
    fn ring_items(&self, state: &State) -> Vec<Item> {
        let mono_now = self.clock.mono();
        let wall_now = self.clock.wall();
        state
            .ring
            .records
            .iter()
            .map(|record| {
                let age = SignedDuration::try_from(mono_now.saturating_sub(record.mono()))
                    .unwrap_or(SignedDuration::MAX);
                Item {
                    record: Arc::clone(record),
                    wall: wall_now.checked_sub(age).unwrap_or(Timestamp::MIN),
                }
            })
            .collect()
    }

    /// A ticket for the records every sink was given so far.
    #[must_use]
    pub fn flush_ticket(&self) -> FlushTicket {
        let targets = lock(&self.flushable)
            .iter()
            .map(|shared| (Arc::clone(shared), shared.pushed()))
            .collect();
        FlushTicket { targets }
    }

    /// Wait until every sink wrote what it was given, or `timeout` passed.
    ///
    /// # Errors
    ///
    /// Fails when `timeout` passed first.
    pub fn flush(&self, timeout: Duration) -> Result<(), FlushTimedOut> {
        self.flush_ticket().wait(timeout)
    }

    /// Stop taking records into sinks and followers, let each write what it
    /// holds, and stop its thread. All share one `timeout`; one still busy
    /// after it is left to finish on its own. The ring keeps taking
    /// records.
    pub fn close(&self, timeout: Duration) {
        let (threads, followers) = {
            let mut state = self.hold();
            self.drain_notes(&mut state);
            lock(&self.flushable).clear();
            let threads = match std::mem::replace(&mut state.sinks, Sinks::Closed) {
                Sinks::Attached(threads) => threads,
                Sinks::Waiting | Sinks::Closed => Vec::new(),
            };
            let followers: Vec<Arc<Shared>> = std::mem::take(&mut state.followers)
                .into_iter()
                .map(|w| w.shared)
                .collect();
            drop(state);
            (threads, followers)
        };
        let deadline = Instant::now() + timeout;
        for thread in &threads {
            thread.shared.close();
        }
        for follower in &followers {
            follower.close();
        }
        for thread in threads {
            thread.join_by(deadline);
        }
        for follower in followers {
            follower.wait_finished(deadline);
        }
    }

    /// Add an error record for a panic. When the panicking thread holds the
    /// hub's lock, or another thread holds it past [`PANIC_LOCK_WAIT`], the
    /// record is left out: the hook must never hang.
    fn record_panic(&self, info: &PanicHookInfo<'_>) {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no message".to_owned());
        let mut draft = Draft::new(Level::Error, panic_target(), message);
        draft.location = info.location().map(|l| Location {
            file: l.file().to_owned().into(),
            line: l.line(),
        });
        if HOLDING.with(Cell::get) == self.address() {
            return;
        }
        let deadline = Instant::now() + PANIC_LOCK_WAIT;
        loop {
            let guard = match self.state.try_lock() {
                Ok(guard) => guard,
                Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    thread::yield_now();
                    continue;
                }
                Err(TryLockError::WouldBlock) => return,
            };
            self.add(
                &mut Held::new(self, guard),
                Process::Comp,
                draft,
                Judge::Kept,
            );
            return;
        }
    }

    /// Take the hub's lock, marking this thread as its holder.
    fn hold(&self) -> Held<'_> {
        Held::new(self, lock(&self.state))
    }

    /// This hub's address, to tell which hub a thread holds.
    fn address(&self) -> usize {
        std::ptr::from_ref(self).addr()
    }

    /// Turn the sinks' notes into records.
    fn drain_notes(&self, state: &mut State) {
        let (notes, lost) = self.mailbox.take();
        for note in notes {
            let mut draft = Draft::new(note.level, log_target(), note.message);
            draft
                .fields
                .push(("sink".to_owned(), Value::Text(note.sink)));
            self.add(state, Process::Comp, draft, Judge::Kept);
        }
        if lost > 0 {
            let draft = Draft::new(
                Level::Warn,
                log_target(),
                format!("lost {lost} notes from the log sinks"),
            );
            self.add(state, Process::Comp, draft, Judge::Kept);
        }
    }

    fn add(&self, state: &mut State, process: Process, draft: Draft, judge: Judge) -> Option<u64> {
        let level = draft.level.into();
        let named = draft.target.as_str();
        let kept = judge == Judge::Kept
            || self
                .filter
                .as_ref()
                .is_none_or(|filter| filter.keeps(level, named));
        // A follower that ended stays in the effective filter until it is
        // unfollowed, and only ever adds records here that nothing takes.
        state.followers.retain(|w| !w.shared.finished());
        if !kept && !state.followers.iter().any(|w| w.takes(kept, level, named)) {
            return None;
        }
        let mono = self.clock.mono();
        let seq = state.next_seq;
        state.next_seq += 1;
        let record = Arc::new(LogRecord::new(seq, mono, process, draft.cut()));
        let target = record.draft().target.as_str();
        let mut follower_wall = None;
        for watcher in state
            .followers
            .iter()
            .filter(|w| w.takes(kept, level, target))
        {
            watcher.shared.push(Item {
                record: Arc::clone(&record),
                wall: *follower_wall.get_or_insert_with(|| self.clock.wall()),
            });
        }
        if !kept {
            return Some(seq);
        }
        if let Sinks::Attached(threads) = &state.sinks {
            let wall = self.clock.wall();
            for thread in threads {
                thread.shared.push(Item {
                    record: Arc::clone(&record),
                    wall,
                });
            }
        }
        let ring = &mut state.ring;
        ring.bytes += record.size();
        ring.records.push_back(record);
        while (ring.records.len() > self.caps.ring_records || ring.bytes > self.caps.ring_bytes)
            && ring.records.len() > 1
        {
            if let Some(old) = ring.records.pop_front() {
                ring.bytes -= old.size();
            }
        }
        Some(seq)
    }
}

/// Whether the hub judges a record by the session's filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Judge {
    /// The session keeps it if its filter lets it through. A producer made
    /// it under the effective filter, which may let more through.
    ByFilter,
    /// The session keeps it: the hub's own records, such as a panic's, and
    /// those a caller marks so.
    Kept,
}

/// The union of `filters`, `None` when there are none.
fn union<'a>(filters: impl Iterator<Item = &'a Directives>) -> Option<Directives> {
    filters.fold(None, |acc, filter| {
        Some(acc.map_or_else(|| filter.clone(), |acc: Directives| acc.union(filter)))
    })
}

/// Make a panic add its record and wait up to [`PANIC_WAIT`] for the sinks
/// to write what they hold, then run the hook that was there before. So
/// the file keeps the lines that led to the panic.
pub fn flush_on_panic(hub: &Arc<Hub>) {
    let hub = Arc::clone(hub);
    let earlier = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        hub.record_panic(info);
        // Past the deadline the panic goes on: it must not hang.
        hub.flush(PANIC_WAIT).unwrap_or_default();
        earlier(info);
    }));
}

fn log_target() -> Target {
    Target::from_module_path("wmonad_comp::log")
}

fn panic_target() -> Target {
    Target::from_module_path("wmonad_comp::panic")
}
