//! The session file sink: one JSON object per line, in
//! `$XDG_STATE_HOME/wmonad/logs`.
//!
//! Each run writes its own numbered file, `wmonad-N.jsonl`, and points
//! `latest.jsonl` at it. A run holds a lock on its live file, so another
//! run's pruning never deletes it. A write that fails is cut back to the
//! last whole line. A new file is linked and old ones pruned only once a
//! line is written to it, so a full disk never prunes the history.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use rustix::fs::{FlockOperation, flock};
use thiserror::Error;

use super::format::json_line;
use super::record::LogRecord;
use super::sink::Sink;
use crate::private_dir::{Existing, Parents, make_private_dir};

/// A file is rotated before it would pass this many bytes.
pub const ROTATE_BYTES: u64 = 20 * 1024 * 1024;
/// How many numbered files the directory keeps, not counting another
/// run's live file.
pub const KEEP_FILES: usize = 5;
/// The link to the newest file.
pub const LATEST: &str = "latest.jsonl";
/// How many file numbers `open` tries when other runs take them first.
const NUMBER_TRIES: u32 = 16;

/// When the sink starts a new file and how many it keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonlCaps {
    /// Start a new file before one passes this many bytes.
    pub rotate_bytes: u64,
    /// Keep this many numbered files.
    pub keep: usize,
}

impl Default for JsonlCaps {
    fn default() -> Self {
        Self {
            rotate_bytes: ROTATE_BYTES,
            keep: KEEP_FILES,
        }
    }
}

/// Why the session file could not be opened.
#[derive(Debug, Error)]
pub enum JsonlError {
    /// The log directory could not be made or made private.
    #[error("could not set up the log directory {path}: {source}")]
    Dir {
        /// The directory.
        path: PathBuf,
        /// What failed.
        source: io::Error,
    },
    /// No new numbered file could be made and locked.
    #[error("could not create a log file in {path}: {source}")]
    Create {
        /// The directory.
        path: PathBuf,
        /// What failed.
        source: io::Error,
    },
}

/// The state directory: `$XDG_STATE_HOME/wmonad`, else
/// `$HOME/.local/state/wmonad`. Relative paths are ignored, as the XDG
/// base directory spec says. `None` when neither is usable.
#[must_use]
pub(crate) fn state_dir(xdg_state_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    fn absolute(dir: Option<&OsStr>) -> Option<&Path> {
        dir.map(Path::new).filter(|p| p.is_absolute())
    }
    absolute(xdg_state_home)
        .map(Path::to_path_buf)
        .or_else(|| absolute(home).map(|h| h.join(".local/state")))
        .map(|state| state.join("wmonad"))
}

/// The log directory: `$XDG_STATE_HOME/wmonad/logs`, else
/// `$HOME/.local/state/wmonad/logs`. Relative paths are ignored, as the
/// XDG base directory spec says. `None` when neither is usable.
#[must_use]
pub fn log_dir(xdg_state_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    state_dir(xdg_state_home, home).map(|state| state.join("logs"))
}

/// Writes JSON lines to the run's numbered file.
#[derive(Debug)]
pub struct JsonlSink {
    dir: PathBuf,
    caps: JsonlCaps,
    file: File,
    number: u64,
    /// The bytes of whole lines in the file.
    len: u64,
    /// Whether the file still waits for its first line before it is
    /// linked and old files are pruned.
    unsettled: bool,
    line: String,
    notes: Vec<String>,
}

impl JsonlSink {
    /// Make `dir` (private to the user) and start a new numbered file in
    /// it. Once its first line is written, `latest.jsonl` points at it and
    /// old files are pruned.
    ///
    /// # Errors
    ///
    /// Fails when the directory or the file cannot be made.
    pub fn open(dir: &Path, caps: JsonlCaps) -> Result<Self, JsonlError> {
        let dir_error = |source| JsonlError::Dir {
            path: dir.to_path_buf(),
            source,
        };
        make_private_dir(dir, Parents::Make, Existing::Followed).map_err(dir_error)?;
        let (number, file) = create_next(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            caps,
            file,
            number,
            len: 0,
            unsettled: true,
            line: String::new(),
            notes: Vec::new(),
        })
    }

    /// The file the sink writes now.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.dir.join(file_name(self.number))
    }

    /// Point `latest.jsonl` at the live file and prune old files, noting
    /// what failed.
    fn settle(&mut self) {
        if let Err(err) = link_latest(&self.dir, &file_name(self.number)) {
            self.notes.push(format!("could not update {LATEST}: {err}"));
        }
        prune(&self.dir, self.caps.keep, self.number, &mut self.notes);
    }

    fn rotate(&mut self) -> Result<(), JsonlError> {
        let (number, file) = create_next(&self.dir)?;
        self.file = file;
        self.number = number;
        self.len = 0;
        self.unsettled = true;
        Ok(())
    }
}

impl Sink for JsonlSink {
    fn name(&self) -> &'static str {
        "file"
    }

    fn write(&mut self, record: &LogRecord, wall: Timestamp) -> io::Result<()> {
        self.line.clear();
        json_line(&mut self.line, record, Some(wall));
        let size = self.line.len() as u64;
        if self.len > 0
            && self.len + size > self.caps.rotate_bytes
            && let Err(err) = self.rotate()
        {
            self.notes
                .push(format!("could not start a new log file: {err}"));
        }
        match self.file.write_all(self.line.as_bytes()) {
            Ok(()) => {
                self.len += size;
                if self.unsettled {
                    self.unsettled = false;
                    self.settle();
                }
                Ok(())
            }
            Err(err) => {
                // Cut a torn line off, so the file stays whole lines.
                if let Err(cut) = self.file.set_len(self.len) {
                    self.notes
                        .push(format!("could not cut a torn line off: {cut}"));
                }
                Err(err)
            }
        }
    }

    fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }
}

fn file_name(number: u64) -> String {
    format!("wmonad-{number}.jsonl")
}

/// The number in a `wmonad-N.jsonl` name.
fn file_number(name: &OsStr) -> Option<u64> {
    name.to_str()?
        .strip_prefix("wmonad-")?
        .strip_suffix(".jsonl")?
        .parse()
        .ok()
}

/// The numbered files in `dir`, newest first.
fn numbered(dir: &Path) -> io::Result<Vec<u64>> {
    let mut numbers: Vec<u64> = fs::read_dir(dir)?
        .filter_map(|entry| file_number(&entry.ok()?.file_name()))
        .collect();
    numbers.sort_unstable_by(|a, b| b.cmp(a));
    Ok(numbers)
}

/// Make and lock the next numbered file, private to the user.
fn create_next(dir: &Path) -> Result<(u64, File), JsonlError> {
    let create_error = |source| JsonlError::Create {
        path: dir.to_path_buf(),
        source,
    };
    let mut number = numbered(dir)
        .map_err(create_error)?
        .first()
        .map_or(1, |n| n + 1);
    let mut last = io::Error::other("no file number was free");
    for _ in 0..NUMBER_TRIES {
        match OpenOptions::new()
            .append(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join(file_name(number)))
        {
            Ok(file) => {
                flock(&file, FlockOperation::NonBlockingLockExclusive)
                    .map_err(|e| create_error(e.into()))?;
                return Ok((number, file));
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                number += 1;
                last = err;
            }
            Err(err) => return Err(create_error(err)),
        }
    }
    Err(create_error(last))
}

/// Point `latest.jsonl` at `name` by renaming a staged link over it, so a
/// reader never sees it missing. A staged link that cannot take its place
/// is removed.
fn link_latest(dir: &Path, name: &str) -> io::Result<()> {
    let staged = dir.join(format!(".{LATEST}.{}", std::process::id()));
    // A link left by an earlier run with this process id; usually none.
    fs::remove_file(&staged).unwrap_or_default();
    symlink(name, &staged)?;
    fs::rename(&staged, dir.join(LATEST)).inspect_err(|_| {
        // The rename's error is the one reported.
        fs::remove_file(&staged).unwrap_or_default();
    })
}

/// Remove numbered files past the newest `keep`, except `live` and any
/// file another run holds locked.
fn prune(dir: &Path, keep: usize, live: u64, notes: &mut Vec<String>) {
    let numbers = match numbered(dir) {
        Ok(numbers) => numbers,
        Err(err) => {
            notes.push(format!("could not list old log files: {err}"));
            return;
        }
    };
    for number in numbers.into_iter().skip(keep).filter(|n| *n != live) {
        let path = dir.join(file_name(number));
        let Ok(file) = File::open(&path) else {
            continue;
        };
        if flock(&file, FlockOperation::NonBlockingLockExclusive).is_ok()
            && let Err(err) = fs::remove_file(&path)
        {
            notes.push(format!("could not remove {}: {err}", path.display()));
        }
    }
}
