//! A flight-recorder trace file (`docs/architecture.md`, section 4.6): a
//! CBOR sequence of a header map, then one array per entry of the ring,
//! oldest first. Frames are stored verbatim, so an old trace stays
//! readable with the codec of its recorded version.
//!
//! A dump's snapshot is taken on the event loop and its file is written
//! on a thread, one dump at a time: one asked for while another writes
//! waits its turn. The file is written under a `.part` name and linked
//! to its trace name when whole, so a failed or cut-off write never
//! stands as a trace.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use cbor4ii::core::enc::Encode;
use cbor4ii::core::types::{Array, Bytes, Map, Null};
use cbor4ii::core::utils::BufWriter;
use rustix::io::Errno;
use rustix::process::{Pid, test_kill_process};
use thiserror::Error;
use tracing::warn;

use crate::log::state_dir;
use crate::private_dir::{Existing, Parents, make_private_dir};
use crate::wm::recorder::{Entry, EntryKind, Moved};
use crate::wm::tap::{Direction, Marker};

/// The version of the trace format this build writes.
pub(crate) const TRACE_FORMAT: u64 = 1;

/// How many traces the compositor keeps in the traces folder, the newest:
/// the owner's ruling on #61.
pub(crate) const KEEP_TRACES: usize = 5;

/// The end of a trace file's name.
const SUFFIX: &str = ".wmtrace";

/// The end of the name a trace is written under until it is whole.
const PART: &str = ".wmtrace.part";

/// How many names, a millisecond apart, a dump tries when its own is
/// taken.
const NAME_TRIES: u64 = 16;

/// The compositor's dumps: where they go, whether one is writing, and
/// the ones that wait for it.
#[derive(Debug, Default)]
pub(crate) struct Traces {
    /// The traces folder a test set. `None` resolves it from the
    /// environment, as a session does.
    pub(crate) dir: Option<PathBuf>,
    /// A dump is writing its file. Another waits until it replies, so
    /// dumps never run side by side or prune each other's files.
    pub(crate) writing: bool,
    /// The clients whose dump waits for the one writing, oldest first.
    pub(crate) waiting: super::DumpQueue,
}

/// Where a trace came from (`docs/agents/testing.md`: every committed
/// trace says it is synthetic).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// Dumped from a running compositor.
    Recorded,
    /// Made by a test or a tool, never from a session.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "test traces are written by tests only")
    )]
    Synthetic,
}

/// The header of a trace file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TraceHeader {
    /// Where the trace came from.
    pub source: Source,
    /// The compositor's build.
    pub compositor: String,
    /// The protocol version the compositor speaks, as `major.minor`.
    pub protocol: String,
    /// The version agreed with the joined WM, as `major.minor`, when one
    /// is joined.
    pub agreed: Option<String>,
    /// When the snapshot was taken, in milliseconds since the Unix epoch.
    /// It names the file.
    pub taken_ms: u64,
}

/// A snapshot of the ring to write, with its header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TraceSnapshot {
    /// The header, written first.
    pub header: TraceHeader,
    /// The ring's entries, oldest first.
    pub entries: Vec<Entry>,
}

/// Why a dump wrote no trace.
#[derive(Debug, Error)]
pub(crate) enum TraceError {
    /// The traces folder could not be made or made private.
    #[error(
        "could not set up the traces folder {path}: {source}. Check that the folder is writable, then run `wmonad msg dump-trace` again."
    )]
    Dir {
        /// The folder.
        path: PathBuf,
        /// What failed.
        source: io::Error,
    },
    /// The trace file could not be written.
    #[error(
        "could not write the trace to {path}: {source}. Check that the folder is writable and has room, then run `wmonad msg dump-trace` again."
    )]
    Write {
        /// The file.
        path: PathBuf,
        /// What failed.
        source: io::Error,
    },
    /// Neither `XDG_STATE_HOME` nor `HOME` is an absolute path.
    #[error(
        "no state folder: set XDG_STATE_HOME or HOME to an absolute path, then run `wmonad msg dump-trace` again."
    )]
    NoStateDir,
    /// The dump's writer ended before it replied: it could not start, or
    /// it stopped part-way.
    #[error(
        "the trace's writer stopped before it finished: run `wmonad msg dump-trace` again, and if it stops again, read the compositor's log."
    )]
    Stopped,
}

/// The traces folder: `$XDG_STATE_HOME/wmonad/traces`, beside the session
/// logs, else `$HOME/.local/state/wmonad/traces`. Relative paths are
/// ignored, as the XDG base directory spec says.
#[must_use]
pub(crate) fn trace_dir(xdg_state_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    state_dir(xdg_state_home, home).map(|state| state.join("traces"))
}

/// The reply to a dump that wrote no trace: a refusal that says what to do.
#[must_use]
pub(crate) fn refusal(err: &TraceError) -> serde_json::Value {
    serde_json::json!({"error": "dump-trace", "message": err.to_string()})
}

/// Write `snapshot` to a new trace in `dir`, named by the time it was
/// taken, then keep only the newest [`KEEP_TRACES`] traces.
///
/// # Errors
///
/// When the folder cannot be made private, or the file cannot be written
/// or named. No trace stands then. A failed prune keeps the new trace and
/// only logs.
pub(crate) fn write_trace_file(
    dir: &Path,
    snapshot: &TraceSnapshot,
) -> Result<PathBuf, TraceError> {
    make_private_dir(dir, Parents::Make, Existing::Followed).map_err(|source| TraceError::Dir {
        path: dir.to_path_buf(),
        source,
    })?;
    let taken = snapshot.header.taken_ms;
    let part = dir.join(part_name(taken, std::process::id()));
    let written = encode_trace(snapshot)
        .map_err(|err| TraceError::Write {
            path: part.clone(),
            source: io::Error::other(err.0),
        })
        .and_then(|bytes| write_part(&part, &bytes))
        .and_then(|()| name_part(dir, &part, taken));
    match written {
        Ok(path) => {
            prune(dir, &path);
            Ok(path)
        }
        Err(err) => {
            // The part may not exist when its own creation failed.
            let _gone = fs::remove_file(&part);
            Err(err)
        }
    }
}

/// Write `bytes` to `part`, readable by the user alone.
fn write_part(part: &Path, bytes: &[u8]) -> Result<(), TraceError> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(part)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|source| TraceError::Write {
            path: part.to_path_buf(),
            source,
        })
}

/// Give the whole `part` the first free trace name from `taken` on, then
/// remove the part. A link never takes a name that exists, so two
/// compositors that share the folder never overwrite each other's trace.
fn name_part(dir: &Path, part: &Path, taken: u64) -> Result<PathBuf, TraceError> {
    name_part_by(dir, part, taken, |from, to| fs::hard_link(from, to))
}

/// [`name_part`], with `link` making the trace's name. A file system with
/// no hard links refuses the link: then a free name is taken by a rename,
/// which a dump of another compositor could race for the same name.
fn name_part_by(
    dir: &Path,
    part: &Path,
    taken: u64,
    link: impl Fn(&Path, &Path) -> io::Result<()>,
) -> Result<PathBuf, TraceError> {
    for ms in (0..NAME_TRIES).map(|later| taken.saturating_add(later)) {
        let path = dir.join(trace_name(ms));
        match link(part, &path) {
            Ok(()) => {
                if let Err(err) = fs::remove_file(part) {
                    warn!(%err, path = %part.display(), "could not remove a written trace's part");
                }
                return Ok(path);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) if path.symlink_metadata().is_err() => {
                return fs::rename(part, &path)
                    .map(|()| path.clone())
                    .map_err(|source| TraceError::Write { path, source });
            }
            Err(_) => {}
        }
    }
    Err(TraceError::Write {
        path: dir.join(trace_name(taken)),
        source: io::ErrorKind::AlreadyExists.into(),
    })
}

/// The name a trace taken at `ms` is written under by the process `pid`,
/// until it is whole.
fn part_name(ms: u64, pid: u32) -> String {
    format!("trace-{ms}-{pid}{PART}")
}

/// Whether `name` is a part that no dump still writes: one of this
/// process, whose one dump at a time is done, or of a process that is
/// gone. A part of another live compositor is its dump in progress.
fn stale_part(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("trace-")
        .and_then(|rest| rest.strip_suffix(PART))
    else {
        return false;
    };
    let pid = rest
        .rsplit_once('-')
        .and_then(|(_, pid)| pid.parse::<i32>().ok())
        .and_then(Pid::from_raw);
    match pid {
        None => true,
        Some(pid)
            if pid.as_raw_nonzero().get() == i32::try_from(std::process::id()).unwrap_or(0) =>
        {
            true
        }
        // A process that exists but is not ours refuses the test with
        // EPERM: it is alive.
        Some(pid) => matches!(test_kill_process(pid), Err(Errno::SRCH)),
    }
}

/// The name of a trace taken at `ms`.
fn trace_name(ms: u64) -> String {
    format!("trace-{ms}{SUFFIX}")
}

/// The time in a name the compositor gave a trace.
fn trace_time(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("trace-")?.strip_suffix(SUFFIX)?;
    digits
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| digits.parse().ok())
        .flatten()
}

/// Delete all but the newest [`KEEP_TRACES`] traces in `dir`, counting
/// `keep`, the one just written, which stays even when a clock that
/// stepped back makes it the oldest. Only names the compositor gives
/// count, so a trace renamed to keep it stays. A part that no dump still
/// writes goes too (see [`stale_part`]).
fn prune(dir: &Path, keep: &Path) {
    let listing = match fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(err) => {
            warn!(%err, dir = %dir.display(), "could not list the traces to prune");
            return;
        }
    };
    let mut traces = Vec::new();
    let mut gone = Vec::new();
    for path in listing.filter_map(Result::ok).map(|entry| entry.path()) {
        let Some(name) = path.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        if stale_part(name) {
            gone.push(path);
        } else if let Some(time) = trace_time(name)
            && path != keep
        {
            traces.push((time, path));
        }
    }
    traces.sort_unstable_by(|a, b| b.cmp(a));
    gone.extend(
        traces
            .into_iter()
            .skip(KEEP_TRACES - 1)
            .map(|(_, path)| path),
    );
    for path in gone {
        if let Err(err) = fs::remove_file(&path) {
            warn!(%err, path = %path.display(), "could not prune an old trace");
        }
    }
}

/// Why a snapshot could not be encoded: the writer could not grow.
#[derive(Debug)]
pub(crate) struct Unencoded(String);

/// `snapshot` as a CBOR sequence: the header map, then each entry.
///
/// # Errors
///
/// When the bytes cannot be held.
pub(crate) fn encode_trace(snapshot: &TraceSnapshot) -> Result<Vec<u8>, Unencoded> {
    let mut out = BufWriter::new(Vec::new());
    put_header(&mut out, &snapshot.header)?;
    for entry in &snapshot.entries {
        put_entry(&mut out, entry)?;
    }
    Ok(out.into_inner())
}

/// The header: a map with a text key per field.
fn put_header(out: &mut BufWriter, header: &TraceHeader) -> Result<(), Unencoded> {
    let source = match header.source {
        Source::Recorded => "recorded",
        Source::Synthetic => "synthetic",
    };
    Map::bounded(6, out).map_err(unencoded)?;
    put(out, &"format")?;
    put(out, &TRACE_FORMAT)?;
    put(out, &"source")?;
    put(out, &source)?;
    put(out, &"compositor")?;
    put(out, &header.compositor.as_str())?;
    put(out, &"protocol")?;
    put(out, &header.protocol.as_str())?;
    put(out, &"agreed")?;
    match &header.agreed {
        Some(agreed) => put(out, &agreed.as_str())?,
        None => put(out, &Null)?,
    }
    put(out, &"taken")?;
    put(out, &header.taken_ms)
}

/// One entry: an array of its kind's name, its time in milliseconds on
/// the compositor's clock, then what the kind carries.
fn put_entry(out: &mut BufWriter, entry: &Entry) -> Result<(), Unencoded> {
    let at = u64::try_from(entry.at.as_millis()).unwrap_or(u64::MAX);
    match &entry.kind {
        EntryKind::Moved {
            spawn,
            direction,
            what,
            bytes,
        } => {
            let name = match what {
                Moved::Magic => "magic",
                Moved::Frame => "frame",
                Moved::Unframed => "unframed",
                Moved::Partial => "partial",
            };
            Array::bounded(5, out).map_err(unencoded)?;
            put(out, &name)?;
            put(out, &at)?;
            put(out, spawn)?;
            put(out, &direction_name(*direction))?;
            put(out, &Bytes(&bytes[..]))
        }
        EntryKind::Oversized {
            spawn,
            direction,
            number,
            length,
        } => {
            Array::bounded(6, out).map_err(unencoded)?;
            put(out, &"oversized")?;
            put(out, &at)?;
            put(out, spawn)?;
            put(out, &direction_name(*direction))?;
            put(out, number)?;
            put(out, length)
        }
        EntryKind::Marker(marker) => match marker {
            Marker::WmSpawned { spawn } | Marker::WmExited { spawn } => {
                let name = if matches!(marker, Marker::WmSpawned { .. }) {
                    "spawned"
                } else {
                    "exited"
                };
                Array::bounded(3, out).map_err(unencoded)?;
                put(out, &name)?;
                put(out, &at)?;
                put(out, spawn)
            }
            Marker::Fallback => {
                Array::bounded(2, out).map_err(unencoded)?;
                put(out, &"fallback")?;
                put(out, &at)
            }
            Marker::DeadlineMiss { spawn, seq, hard } => {
                Array::bounded(5, out).map_err(unencoded)?;
                put(out, &"deadline-miss")?;
                put(out, &at)?;
                put(out, spawn)?;
                put(out, seq)?;
                put(out, &if *hard { "hard" } else { "soft" })
            }
        },
    }
}

/// The name of a direction in a trace.
const fn direction_name(direction: Direction) -> &'static str {
    match direction {
        Direction::ToWm => "to-wm",
        Direction::FromWm => "from-wm",
    }
}

/// Write one CBOR item.
fn put(out: &mut BufWriter, item: &impl Encode) -> Result<(), Unencoded> {
    item.encode(out).map_err(unencoded)
}

/// The writer's error as an [`Unencoded`].
fn unencoded(err: impl std::fmt::Debug) -> Unencoded {
    Unencoded(format!("{err:?}"))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;
    use std::time::Duration;

    use test_assert::{
        assert_elem, assert_err, assert_len, assert_matches, assert_not_elem, assert_ok,
    };
    use wmonad_test_support::fs::{make_dir, names};
    use wmonad_test_support::trace::{Value, int, items, text};

    use super::*;

    fn header(taken_ms: u64) -> TraceHeader {
        TraceHeader {
            source: Source::Synthetic,
            compositor: "0.1.0".to_owned(),
            protocol: "1.2".to_owned(),
            agreed: Some("1.1".to_owned()),
            taken_ms,
        }
    }

    fn snapshot(taken_ms: u64, entries: Vec<Entry>) -> TraceSnapshot {
        TraceSnapshot {
            header: header(taken_ms),
            entries,
        }
    }

    fn at(ms: u64, kind: EntryKind) -> Entry {
        Entry {
            at: Duration::from_millis(ms),
            kind,
        }
    }

    /// An entry of each kind, a millisecond apart.
    fn one_of_each_kind() -> Vec<Entry> {
        vec![
            at(1, EntryKind::Marker(Marker::WmSpawned { spawn: 3 })),
            at(
                2,
                EntryKind::Moved {
                    spawn: 3,
                    direction: Direction::FromWm,
                    what: Moved::Magic,
                    bytes: Arc::from(&b"wmnd"[..]),
                },
            ),
            at(
                3,
                EntryKind::Moved {
                    spawn: 3,
                    direction: Direction::ToWm,
                    what: Moved::Frame,
                    bytes: Arc::from(&[0, 0, 0, 1, 0x80][..]),
                },
            ),
            at(
                4,
                EntryKind::Moved {
                    spawn: 3,
                    direction: Direction::FromWm,
                    what: Moved::Unframed,
                    bytes: Arc::from(&[0, 0, 0, 0][..]),
                },
            ),
            at(
                5,
                EntryKind::Oversized {
                    spawn: 3,
                    direction: Direction::FromWm,
                    number: 8,
                    length: 9_000_000,
                },
            ),
            at(6, EntryKind::Marker(Marker::Fallback)),
            at(
                7,
                EntryKind::Marker(Marker::DeadlineMiss {
                    spawn: 3,
                    seq: 12,
                    hard: true,
                }),
            ),
            at(8, EntryKind::Marker(Marker::WmExited { spawn: 3 })),
        ]
    }

    #[test]
    fn a_trace_is_its_header_then_each_entry_in_order() {
        let entries = one_of_each_kind();
        let bytes = assert_ok!(
            "the trace encodes",
            encode_trace(&snapshot(1_700_000_000_000, entries))
        );
        assert_eq!(
            items(&bytes),
            [
                Value::Map(vec![
                    (text("format"), int(1)),
                    (text("source"), text("synthetic")),
                    (text("compositor"), text("0.1.0")),
                    (text("protocol"), text("1.2")),
                    (text("agreed"), text("1.1")),
                    (text("taken"), int(1_700_000_000_000)),
                ]),
                Value::Array(vec![text("spawned"), int(1), int(3)]),
                Value::Array(vec![
                    text("magic"),
                    int(2),
                    int(3),
                    text("from-wm"),
                    Value::Bytes(b"wmnd".to_vec()),
                ]),
                Value::Array(vec![
                    text("frame"),
                    int(3),
                    int(3),
                    text("to-wm"),
                    Value::Bytes(vec![0, 0, 0, 1, 0x80]),
                ]),
                Value::Array(vec![
                    text("unframed"),
                    int(4),
                    int(3),
                    text("from-wm"),
                    Value::Bytes(vec![0, 0, 0, 0]),
                ]),
                Value::Array(vec![
                    text("oversized"),
                    int(5),
                    int(3),
                    text("from-wm"),
                    int(8),
                    int(9_000_000),
                ]),
                Value::Array(vec![text("fallback"), int(6)]),
                Value::Array(vec![
                    text("deadline-miss"),
                    int(7),
                    int(3),
                    int(12),
                    text("hard"),
                ]),
                Value::Array(vec![text("exited"), int(8), int(3)]),
            ]
        );
    }

    #[test]
    fn a_recorded_trace_with_no_wm_joined_says_so_in_its_header() {
        let mut empty = snapshot(5, Vec::new());
        empty.header.source = Source::Recorded;
        empty.header.agreed = None;
        let bytes = assert_ok!("the trace encodes", encode_trace(&empty));
        let fields = assert_matches!(
            "the items of an empty ring's trace",
            items(&bytes).as_slice(),
            [Value::Map(fields)] => fields.clone()
        );
        assert_elem!(
            "the header's fields",
            &(text("source"), text("recorded")),
            &fields
        );
        assert_elem!(
            "the header's fields",
            &(text("agreed"), Value::Null),
            &fields
        );
    }

    #[test]
    fn a_dump_writes_a_private_trace_named_by_its_time_and_no_part() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let traces = dir.path().join("wmonad/traces");
        let path = assert_ok!(
            "the trace is written",
            write_trace_file(&traces, &snapshot(42, Vec::new()))
        );
        assert_eq!(path, traces.join("trace-42.wmtrace"));
        assert_eq!(names(&traces), ["trace-42.wmtrace"]);
        let mode = fs::metadata(&path)
            .expect("the trace's metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let written = fs::read(&path).expect("the trace reads");
        assert_eq!(
            written,
            assert_ok!("the trace encodes", encode_trace(&snapshot(42, Vec::new())))
        );
    }

    #[test]
    fn a_dump_whose_name_is_taken_takes_the_next_millisecond() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        fs::write(dir.path().join("trace-42.wmtrace"), b"older").expect("an older trace");
        let path = assert_ok!(
            "the trace is written",
            write_trace_file(dir.path(), &snapshot(42, Vec::new()))
        );
        assert_eq!(path, dir.path().join("trace-43.wmtrace"));
        assert_eq!(
            fs::read(dir.path().join("trace-42.wmtrace")).expect("the older trace"),
            b"older"
        );
    }

    #[test]
    fn a_dump_that_cannot_write_leaves_no_trace() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        // A folder where the part would go: opening it to write fails.
        let part = part_name(42, std::process::id());
        make_dir(&dir.path().join(&part), 0o700);
        let err = assert_err!(
            "no trace can be written",
            write_trace_file(dir.path(), &snapshot(42, Vec::new()))
        );
        assert_matches!("the dump's error", err, TraceError::Write { .. });
        assert_eq!(names(dir.path()), [part]);
    }

    #[test]
    fn a_dump_whose_every_name_is_taken_leaves_no_part() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        for ms in 42..42 + NAME_TRIES {
            fs::write(dir.path().join(trace_name(ms)), b"older").expect("an older trace");
        }
        let err = assert_err!(
            "no name is free",
            write_trace_file(dir.path(), &snapshot(42, Vec::new()))
        );
        let source =
            assert_matches!("the dump's error", err, TraceError::Write { source, .. } => source);
        assert_eq!(source.kind(), io::ErrorKind::AlreadyExists);
        assert_len!("the traces after the dump", 16, &names(dir.path()));
        assert_not_elem!(
            "the traces after the dump",
            &part_name(42, std::process::id()),
            &names(dir.path())
        );
    }

    #[test]
    fn a_folder_with_no_hard_links_takes_a_free_name_by_a_rename() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        fs::write(dir.path().join(trace_name(42)), b"older").expect("an older trace");
        let part = dir.path().join(part_name(42, std::process::id()));
        fs::write(&part, b"new").expect("a whole part");
        let no_links = |_: &Path, _: &Path| Err(io::ErrorKind::Unsupported.into());
        let path = assert_ok!("a free name", name_part_by(dir.path(), &part, 42, no_links));
        assert_eq!(path, dir.path().join(trace_name(43)));
        assert_eq!(fs::read(&path).expect("the new trace"), b"new");
        assert_eq!(
            fs::read(dir.path().join(trace_name(42))).expect("the older trace"),
            b"older"
        );
    }

    #[test]
    fn a_dump_keeps_the_newest_five_of_the_traces_the_compositor_named() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        for ms in [9, 10, 11, 12, 13, 100] {
            fs::write(dir.path().join(trace_name(ms)), b"").expect("an older trace");
        }
        fs::write(dir.path().join("trace-keep-me.wmtrace"), b"").expect("a renamed trace");
        fs::write(dir.path().join("notes.txt"), b"").expect("another file");
        fs::write(dir.path().join("trace-7.wmtrace.part"), b"").expect("a cut-off dump");
        assert_ok!(
            "the trace is written",
            write_trace_file(dir.path(), &snapshot(50, Vec::new()))
        );
        // As numbers, 100 is the newest: as text it would sort first.
        assert_eq!(
            names(dir.path()),
            [
                "notes.txt",
                "trace-100.wmtrace",
                "trace-11.wmtrace",
                "trace-12.wmtrace",
                "trace-13.wmtrace",
                "trace-50.wmtrace",
                "trace-keep-me.wmtrace",
            ]
        );
    }

    #[test]
    fn waits_a_dump_removes_only_the_parts_no_dump_still_writes() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let mut exited = std::process::Command::new("true")
            .spawn()
            .expect("start true");
        exited.wait().expect("reap true");
        let parts = [
            // Of this process, whose dump is done.
            part_name(3, std::process::id()),
            // Of a process that is gone.
            part_name(4, exited.id()),
            // Of init, a live process that is not this one: its dump may
            // still be writing.
            part_name(5, 1),
        ];
        for part in &parts {
            fs::write(dir.path().join(part), b"").expect("a part");
        }
        assert_ok!(
            "the trace is written",
            write_trace_file(dir.path(), &snapshot(50, Vec::new()))
        );
        assert_eq!(
            names(dir.path()),
            [parts[2].clone(), "trace-50.wmtrace".to_owned()]
        );
    }

    #[test]
    fn a_dump_older_by_name_than_every_trace_still_stands() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        for ms in 100..106 {
            fs::write(dir.path().join(trace_name(ms)), b"").expect("a newer trace");
        }
        assert_ok!(
            "the trace is written",
            write_trace_file(dir.path(), &snapshot(1, Vec::new()))
        );
        assert_eq!(
            names(dir.path()),
            [
                "trace-1.wmtrace",
                "trace-102.wmtrace",
                "trace-103.wmtrace",
                "trace-104.wmtrace",
                "trace-105.wmtrace",
            ]
        );
    }

    #[test]
    fn only_a_name_of_digits_is_a_trace_time() {
        assert_eq!(trace_time("trace-12.wmtrace"), Some(12));
        assert_eq!(trace_time("trace-+12.wmtrace"), None);
        assert_eq!(trace_time("trace-.wmtrace"), None);
        assert_eq!(trace_time("trace-12.wmtrace.part"), None);
        assert_eq!(trace_time("12.wmtrace"), None);
    }

    #[test]
    fn the_traces_folder_is_beside_the_session_logs() {
        assert_eq!(
            trace_dir(Some(OsStr::new("/state")), Some(OsStr::new("/home/u"))),
            Some(PathBuf::from("/state/wmonad/traces"))
        );
        assert_eq!(
            trace_dir(Some(OsStr::new("relative")), Some(OsStr::new("/home/u"))),
            Some(PathBuf::from("/home/u/.local/state/wmonad/traces"))
        );
        assert_eq!(trace_dir(None, Some(OsStr::new("relative"))), None);
    }
}
