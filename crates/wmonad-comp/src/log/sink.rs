//! Sinks: the places records are written to, and the thread that writes
//! them so that no write blocks the event loop.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::SystemTime;

use tracing::warn;

use super::format::{format_json, format_text};
use super::record::LogRecord;

/// A place that records are written to.
pub trait Sink: Send {
    /// Write one record. `wall` is the wall-clock time the sink adds.
    ///
    /// # Errors
    ///
    /// Returns the IO error that stopped the write. The sink thread then
    /// stops using this sink.
    fn write(&mut self, wall: SystemTime, record: &LogRecord) -> io::Result<()>;

    /// A short name for the sink, for the warning when it stops.
    fn name(&self) -> &'static str;
}

/// Text lines on the compositor's stderr.
#[derive(Debug, Clone, Copy)]
pub struct StderrSink {
    color: bool,
}

impl StderrSink {
    /// A stderr sink with color when stderr is a terminal and `NO_COLOR`
    /// is unset or empty.
    #[must_use]
    pub fn new() -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        Self {
            color: io::stderr().is_terminal() && !no_color,
        }
    }
}

impl Default for StderrSink {
    fn default() -> Self {
        Self::new()
    }
}

impl Sink for StderrSink {
    fn write(&mut self, wall: SystemTime, record: &LogRecord) -> io::Result<()> {
        let mut line = format_text(record, wall, self.color);
        line.push('\n');
        io::stderr().lock().write_all(line.as_bytes())
    }

    fn name(&self) -> &'static str {
        "stderr"
    }
}

/// When the JSONL sink starts a new file, and how many it keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rotation {
    /// A file that would grow past this many bytes ends, and the next
    /// record starts a new file.
    pub max_bytes: u64,
    /// The most files the log directory keeps, the current one included.
    pub keep: usize,
}

impl Rotation {
    /// The session's rotation: 20 MiB files, 5 of them.
    pub const SESSION: Self = Self {
        max_bytes: 20 * 1024 * 1024,
        keep: 5,
    };
}

impl Default for Rotation {
    fn default() -> Self {
        Self::SESSION
    }
}

/// The name of the link to the current file.
pub const LATEST: &str = "latest.jsonl";

/// JSON lines in numbered files in one directory.
///
/// Files are named `wmonad-N.jsonl`. Each run starts a new file, with the
/// next number. [`LATEST`] links to the current file, so you can read
/// the newest records without knowing the number.
#[derive(Debug)]
pub struct JsonlSink {
    dir: PathBuf,
    rotation: Rotation,
    file: File,
    number: u64,
    written: u64,
}

impl JsonlSink {
    /// Start a new file in `dir`, which is made with mode 0700 if it is
    /// missing.
    ///
    /// # Errors
    ///
    /// Returns the IO error that stopped the directory, the file or the
    /// link from being made.
    pub fn open(dir: &Path, rotation: Rotation) -> io::Result<Self> {
        DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        let number = numbered_files(dir)?.last().map_or(1, |(n, _)| n + 1);
        let file = start_file(dir, number, rotation)?;
        Ok(Self {
            dir: dir.to_owned(),
            rotation,
            file,
            number,
            written: 0,
        })
    }

    /// The path of the file the sink writes to now.
    #[must_use]
    pub fn current(&self) -> PathBuf {
        self.dir.join(file_name(self.number))
    }
}

impl Sink for JsonlSink {
    fn write(&mut self, wall: SystemTime, record: &LogRecord) -> io::Result<()> {
        let mut line = format_json(record, Some(wall));
        line.push('\n');
        let len = line.len() as u64;
        if self.written > 0 && self.written + len > self.rotation.max_bytes {
            self.number += 1;
            self.file = start_file(&self.dir, self.number, self.rotation)?;
            self.written = 0;
        }
        self.file.write_all(line.as_bytes())?;
        self.written += len;
        Ok(())
    }

    fn name(&self) -> &'static str {
        "jsonl"
    }
}

/// The name of file number `number`.
fn file_name(number: u64) -> String {
    format!("wmonad-{number}.jsonl")
}

/// The numbered files in `dir`, lowest number first.
fn numbered_files(dir: &Path) -> io::Result<Vec<(u64, PathBuf)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let number = name
            .to_str()
            .and_then(|name| name.strip_prefix("wmonad-"))
            .and_then(|rest| rest.strip_suffix(".jsonl"))
            .and_then(|digits| digits.parse::<u64>().ok());
        if let Some(number) = number {
            files.push((number, entry.path()));
        }
    }
    files.sort_unstable();
    Ok(files)
}

/// Make file number `number` with mode 0600, point [`LATEST`] at it, and
/// delete the oldest files past the rotation's count.
fn start_file(dir: &Path, number: u64, rotation: Rotation) -> io::Result<File> {
    let name = file_name(number);
    let file = OpenOptions::new()
        .append(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(&name))?;
    let staged = dir.join(format!(".{LATEST}.{number}"));
    match fs::remove_file(&staged) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    symlink(&name, &staged)?;
    fs::rename(&staged, dir.join(LATEST))?;
    let files = numbered_files(dir)?;
    let extra = files.len().saturating_sub(rotation.keep.max(1));
    for (_, path) in files.into_iter().take(extra) {
        fs::remove_file(path)?;
    }
    Ok(file)
}

/// The log directory under the XDG state directory:
/// `$XDG_STATE_HOME/wmonad/logs`, or `$HOME/.local/state/wmonad/logs`
/// when `XDG_STATE_HOME` is unset or not absolute. `var` reads one
/// environment variable.
pub fn state_log_dir(var: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let absolute = |name: &str| {
        var(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let state = absolute("XDG_STATE_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".local").join("state")))?;
    Some(state.join("wmonad").join("logs"))
}

/// The most records that wait for the sink thread. When the thread falls
/// that far behind, new records skip the sinks, and the ring still keeps
/// them.
pub const SINK_QUEUE: usize = 8192;

/// A thread that owns the sinks and writes each record to them, fed by a
/// bounded queue so that a slow sink never blocks the caller.
#[derive(Debug)]
pub struct SinkThread {
    sender: Option<SyncSender<(SystemTime, LogRecord)>>,
    handle: Option<JoinHandle<()>>,
    dropped: Arc<AtomicU64>,
    wall: fn() -> SystemTime,
}

impl SinkThread {
    /// Start the thread with these sinks and a queue of `capacity`
    /// records. `wall` reads the wall clock for each record.
    ///
    /// # Errors
    ///
    /// Returns the IO error that stopped the thread from starting.
    pub fn spawn(
        sinks: Vec<Box<dyn Sink>>,
        capacity: usize,
        wall: fn() -> SystemTime,
    ) -> io::Result<Self> {
        let (sender, receiver) = sync_channel(capacity);
        let handle = thread::Builder::new()
            .name("wmonad-log".to_owned())
            .spawn(move || write_all(sinks, &receiver))?;
        Ok(Self {
            sender: Some(sender),
            handle: Some(handle),
            dropped: Arc::new(AtomicU64::new(0)),
            wall,
        })
    }

    /// Queue a record for the sinks, stamped with the wall-clock time now.
    /// When the queue is full, the record skips the sinks and the drop
    /// count grows.
    pub fn send(&self, record: LogRecord) {
        let Some(sender) = &self.sender else {
            return;
        };
        match sender.try_send(((self.wall)(), record)) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// How many records skipped the sinks because the queue was full.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

impl Drop for SinkThread {
    /// Write what is queued, then stop the thread.
    fn drop(&mut self) {
        drop(self.sender.take());
        if let Some(handle) = self.handle.take() {
            // A sink that panicked has nothing left to write.
            handle.join().ok();
        }
    }
}

/// The sink thread's loop: write each record to every sink, and stop
/// using a sink after its first error.
fn write_all(mut sinks: Vec<Box<dyn Sink>>, receiver: &Receiver<(SystemTime, LogRecord)>) {
    while let Ok((wall, record)) = receiver.recv() {
        let mut failed = Vec::new();
        sinks.retain_mut(|sink| match sink.write(wall, &record) {
            Ok(()) => true,
            Err(err) => {
                failed.push((sink.name(), err));
                false
            }
        });
        // This thread holds no lock of the hub, so it may log. The sink
        // is gone already, so the warning cannot fail in it again.
        for (sink, err) in failed {
            warn!(sink, %err, "a log sink failed and stopped");
        }
    }
}
