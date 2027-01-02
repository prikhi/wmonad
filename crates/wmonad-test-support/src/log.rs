//! The log capture: what a test logged, as typed records, and a sink that
//! hands a test each record the hub writes.
//!
//! It also writes and reads a session's log file, and makes the records
//! and the text and JSON lines that the tests of the log's formats compare.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use test_assert::{assert_ok, assert_one};
use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt;
use wmonad_comp::log::{
    Directives, Draft, Follower, Hub, HubLayer, LATEST, Level, LiveFilter, LogRecord, Process,
    Sink, Target, TextStyle, Value, json_line, log_dir, read_line, text_line,
};

use crate::clock::FakeClock;

/// Run `body` on this thread under `filter` and return the records it
/// logged.
///
/// `filter` holds directives such as `info,comp.input=debug`, as the
/// compositor's own filter reads them. The records are as the log hub
/// keeps them: typed, with their level, target, message and fields. Tests
/// read logs this way, never as rendered text. The hub's clock stands
/// still at the Unix epoch.
///
/// tracing caches whether a log line is wanted across all threads, so a
/// line that another test of the same binary reaches at the same moment,
/// with no subscriber, can be missed: keep such a test in a binary of its
/// own, as `wmonad-comp`'s `control_log.rs` is.
///
/// # Panics
///
/// If `filter` does not parse.
#[track_caller]
pub fn capture(filter: &str, body: impl FnOnce()) -> Vec<Arc<LogRecord>> {
    capturing(filter, |hub| {
        body();
        hub.ring()
    })
}

/// [`capture`], with the hub the records go to handed to `body`, so it
/// can read them as they come, and `body`'s value returned.
///
/// # Panics
///
/// If `filter` does not parse.
#[track_caller]
pub fn capturing<T>(filter: &str, body: impl FnOnce(&Hub) -> T) -> T {
    let hub = Hub::new(FakeClock::at(Timestamp::UNIX_EPOCH));
    let directives: Directives = filter.parse().expect("the capture's directives parse");
    let subscriber = tracing_subscriber::registry()
        .with(HubLayer::new(Arc::clone(&hub)).with_filter(LiveFilter::new(directives)));
    tracing::subscriber::with_default(subscriber, || body(&hub))
}

/// A source of a draft: a ring record, or a draft read from a session
/// log file.
pub trait DraftSource {
    /// The draft this source holds.
    fn draft_of(&self) -> &Draft;
}

impl DraftSource for Arc<LogRecord> {
    fn draft_of(&self) -> &Draft {
        self.draft()
    }
}

impl DraftSource for Draft {
    fn draft_of(&self) -> &Draft {
        self
    }
}

/// The drafts of the records among `records` whose target is `target`,
/// oldest first.
#[must_use]
pub fn of_target<'a, R: DraftSource>(records: &'a [R], target: &str) -> Vec<&'a Draft> {
    records
        .iter()
        .map(DraftSource::draft_of)
        .filter(|draft| draft.target.as_str() == target)
        .collect()
}

/// The value of `draft`'s field `name`, if it has one.
#[must_use]
pub fn field<'a>(draft: &'a Draft, name: &str) -> Option<&'a Value> {
    draft
        .fields
        .iter()
        .find(|(known, _)| known == name)
        .map(|(_, value)| value)
}

/// The text of `draft`'s field `name`, if it has one and it is text.
#[must_use]
pub fn text<'a>(draft: &'a Draft, name: &str) -> Option<&'a str> {
    match field(draft, name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

/// The drafts of the records among `records` whose message is
/// `message`, oldest first.
#[must_use]
pub fn with_message<'a, R: DraftSource>(records: &'a [R], message: &str) -> Vec<&'a Draft> {
    records
        .iter()
        .map(DraftSource::draft_of)
        .filter(|draft| draft.message == message)
        .collect()
}

/// The drafts of the records among `records` at `level`, oldest first.
#[must_use]
pub fn at_level<'a, R: DraftSource>(records: &'a [R], level: Level) -> Vec<&'a Draft> {
    records
        .iter()
        .map(DraftSource::draft_of)
        .filter(|draft| draft.level == level)
        .collect()
}

/// The drafts of the records among `records` at `level` whose message
/// is `message`, oldest first.
#[must_use]
pub fn at_level_with<'a, R: DraftSource>(
    records: &'a [R],
    level: Level,
    message: &str,
) -> Vec<&'a Draft> {
    at_level(records, level)
        .into_iter()
        .filter(|draft| draft.message == message)
        .collect()
}

/// The field `name` of each record in `hub`'s ring whose message is
/// `message`, oldest first. A record without the field adds nothing.
#[must_use]
pub fn fields_of(hub: &Hub, message: &str, name: &str) -> Vec<Value> {
    with_message(&hub.ring(), message)
        .into_iter()
        .filter_map(|draft| field(draft, name).cloned())
        .collect()
}

/// What a probe saw: the record and the wall time it was given.
#[derive(Clone, Debug)]
pub struct Seen {
    /// The record.
    pub record: Arc<LogRecord>,
    /// The wall time the hub gave it.
    pub wall: Timestamp,
}

/// A sink that reports each record on a channel. With a gate, each write
/// first waits for one token.
#[derive(Debug)]
pub struct Probe {
    name: &'static str,
    seen: Sender<Seen>,
    gate: Option<Receiver<()>>,
}

impl Probe {
    /// A probe and the receiver of what it sees.
    #[must_use]
    pub fn new(name: &'static str) -> (Self, Receiver<Seen>) {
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
    #[must_use]
    pub fn gated(name: &'static str) -> (Self, Sender<()>, Receiver<Seen>) {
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

/// What a follower probe heard, in order.
#[derive(Clone, Debug)]
pub enum Heard {
    /// A record, with its wall time.
    Record(Seen),
    /// This many records were dropped before the next one.
    Dropped(u64),
    /// The ring's records are out.
    CaughtUp,
    /// A notice about the log, with its text.
    Notice(String),
    /// A gated probe waits at its gate before a record.
    AtGate,
    /// The follower ended: its thread let it go.
    Ended,
}

/// A log follower that reports what it hears on a channel. With a gate,
/// each record first waits for one token; with a limit, the record after
/// it fails, as a reader that has gone does.
#[derive(Debug)]
pub struct FollowerProbe {
    heard: Sender<Heard>,
    gate: Option<Receiver<()>>,
    records_left: Option<usize>,
}

impl FollowerProbe {
    /// A probe and the receiver of what it hears.
    #[must_use]
    pub fn new() -> (Self, Receiver<Heard>) {
        let (heard, rx) = mpsc::channel();
        (
            Self {
                heard,
                gate: None,
                records_left: None,
            },
            rx,
        )
    }

    /// A probe that waits for a token before each record, the sender of
    /// the tokens, and the receiver of what it hears.
    #[must_use]
    pub fn gated() -> (Self, Sender<()>, Receiver<Heard>) {
        let (mut probe, rx) = Self::new();
        let (open, gate) = mpsc::channel();
        probe.gate = Some(gate);
        (probe, open, rx)
    }

    /// A probe that takes `count` records and fails on the next, and the
    /// receiver of what it hears.
    #[must_use]
    pub fn failing_after(count: usize) -> (Self, Receiver<Heard>) {
        let (mut probe, rx) = Self::new();
        probe.records_left = Some(count);
        (probe, rx)
    }

    fn hear(&self, heard: Heard) -> io::Result<()> {
        self.heard.send(heard).map_err(io::Error::other)
    }
}

impl Follower for FollowerProbe {
    fn record(&mut self, record: &LogRecord, wall: Timestamp) -> io::Result<()> {
        if let Some(gate) = &self.gate {
            self.hear(Heard::AtGate)?;
            gate.recv().map_err(io::Error::other)?;
        }
        if let Some(left) = &mut self.records_left {
            if *left == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            *left -= 1;
        }
        self.hear(Heard::Record(Seen {
            record: Arc::new(record.clone()),
            wall,
        }))
    }

    fn dropped(&mut self, count: u64) -> io::Result<()> {
        self.hear(Heard::Dropped(count))
    }

    fn caught_up(&mut self) -> io::Result<()> {
        self.hear(Heard::CaughtUp)
    }

    fn notice(&mut self, text: &str) -> io::Result<()> {
        self.hear(Heard::Notice(text.to_owned()))
    }
}

impl Drop for FollowerProbe {
    fn drop(&mut self) {
        // A test that stopped listening has its answer already.
        self.hear(Heard::Ended).unwrap_or_default();
    }
}

/// The session log, `latest.jsonl`, of a state folder `state` such as a
/// test's own temporary folder, as `XDG_STATE_HOME` names it.
///
/// # Panics
///
/// When `state` is relative, which a test's own folder never is.
#[must_use]
#[track_caller]
pub fn session_log_file(state: &Path) -> PathBuf {
    #[expect(clippy::expect_used, reason = "test support should fail loudly")]
    let dir = log_dir(Some(state.as_os_str()), None).expect("an absolute state folder");
    dir.join(LATEST)
}

/// Write `contents` as the session log of the state folder `state`
/// ([`session_log_file`]).
///
/// # Panics
///
/// When `state` is relative or the file cannot be written, which a test's
/// own folder never is.
#[track_caller]
pub fn write_session_log(state: &Path, contents: &[u8]) {
    let file = session_log_file(state);
    if let Some(dir) = file.parent() {
        #[expect(clippy::expect_used, reason = "test support should fail loudly")]
        std::fs::create_dir_all(dir).expect("make the log folder");
    }
    #[expect(clippy::expect_used, reason = "test support should fail loudly")]
    std::fs::write(file, contents).expect("write the session log");
}

/// The drafts of the records in the session log `file`, oldest first, as
/// the compositor's JSONL sink wrote them.
///
/// # Panics
///
/// When the file cannot be read or a line of it is no record.
#[must_use]
#[track_caller]
pub fn read_session_log(file: &Path) -> Vec<Draft> {
    let text = assert_ok!("the session log", std::fs::read_to_string(file));
    text.lines()
        .map(|line| {
            let stored = assert_ok!("a line of the session log", read_line(line));
            stored.record.draft().clone()
        })
        .collect()
}

/// The wall time the log tests' records and lines carry: 2026-12-21
/// 08:00:00 UTC.
///
/// # Panics
///
/// Never: the time is a literal that parses.
#[must_use]
#[track_caller]
pub fn wall0() -> Timestamp {
    #[expect(clippy::expect_used, reason = "test support should fail loudly")]
    "2026-12-21T08:00:00Z"
        .parse()
        .expect("the fixed wall time parses")
}

/// A record from the WM with only a level, the target `wm.layout` and
/// `message`, as the hub keeps it.
///
/// # Panics
///
/// Never: the target is a literal that is valid.
#[must_use]
#[track_caller]
pub fn bare(level: Level, message: &str) -> Arc<LogRecord> {
    let hub = Hub::new(FakeClock::at(wall0()));
    #[expect(clippy::expect_used, reason = "test support should fail loudly")]
    let target = Target::new("wm.layout").expect("a valid target");
    hub.record(Process::Wm, Draft::new(level, target, message.to_owned()));
    assert_one!("the ring after one record", hub.ring())
}

/// The style of the text lines the tests compare: no color, in UTC.
pub const PLAIN: TextStyle = TextStyle {
    color: false,
    zone: TimeZone::UTC,
};

/// The text line of `record` at `wall`, in the [`PLAIN`] style, as `wmonad
/// log` shows it.
#[must_use]
pub fn plain_text(record: &LogRecord, wall: Timestamp) -> String {
    let mut out = String::new();
    text_line(&mut out, record, wall, &PLAIN);
    out
}

/// The JSON line of `record`, with its wall time `wall` when there is
/// one, as the session log stores it.
#[must_use]
pub fn json_text(record: &LogRecord, wall: Option<Timestamp>) -> String {
    let mut out = String::new();
    json_line(&mut out, record, wall);
    out
}
