//! What `wmonad log` shows of the session file: the records it holds, as
//! text in the stderr form or as JSON lines, cut to a time window and a
//! count.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use jiff::{SignedDuration, Span, SpanRelativeTo, Timestamp};
use thiserror::Error;

use super::filter::Directives;
use super::format::{TextStyle, json_line, text_line};
use super::jsonl::{LATEST, log_dir};
use super::read::{Stored, read_line};
use super::start::LogEnv;
use super::stderr::use_color;
use crate::clock::Clock;

/// Which records to show, and how.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// JSON lines instead of text.
    pub json: bool,
    /// Only the newest this many.
    pub last: Option<usize>,
    /// Only those written at most this long ago.
    pub since: Option<SignedDuration>,
    /// Then each new record of the running session, until it ends.
    pub follow: bool,
    /// Only the records these directives let through. While it follows,
    /// the running session also makes the new records they let through,
    /// which it keeps nowhere else.
    pub filter: Option<Directives>,
    /// Only the records of this manage cycle: those whose event id it is.
    pub event: Option<u64>,
    /// Only the records from the first of this manage cycle, or of a later
    /// one, on: every record after it, whatever its cycle, as `since`
    /// keeps every record after a time.
    pub since_event: Option<u64>,
    /// Only the records about this window.
    pub window: Option<u64>,
}

impl Query {
    /// Whether `stored` is among the records this query shows, as its
    /// filter goes.
    pub(super) fn shows(&self, stored: &Stored) -> bool {
        let draft = stored.record.draft();
        self.filter
            .as_ref()
            .is_none_or(|filter| filter.lets(draft.level.into(), draft.target.as_str()))
            && self.event.is_none_or(|event| draft.event == Some(event))
            && self
                .window
                .is_none_or(|window| draft.windows.contains(&window))
    }
}

/// Where a query's `since_event` starts, as its records are read in
/// order: at the first record of that cycle or a later one.
#[derive(Debug, Clone, Copy)]
pub(super) struct EventStart {
    since: Option<u64>,
    reached: bool,
}

impl EventStart {
    /// The start of `query`, not reached yet unless it names no cycle.
    pub(super) const fn of(query: &Query) -> Self {
        Self {
            since: query.since_event,
            reached: query.since_event.is_none(),
        }
    }

    /// Whether `stored`, the next record in order, is at or past the
    /// start.
    pub(super) fn reached(&mut self, stored: &Stored) -> bool {
        if !self.reached {
            let event = stored.record.draft().event;
            self.reached = event
                .zip(self.since)
                .is_some_and(|(event, since)| event >= since);
        }
        self.reached
    }
}

/// What a [`show`] left out because it could not read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// How many lines are not records.
    pub unreadable: usize,
    /// The number of the first, from 1.
    pub first_unreadable: Option<usize>,
}

/// Write the records of `input`, a session file, to `out` as `query` asks.
///
/// `now` ends the time window, and a record with no wall time is outside
/// every window. Lines that are not records are left out and counted.
///
/// # Errors
///
/// When `input` cannot be read or `out` cannot be written.
pub fn show(
    input: impl BufRead,
    query: &Query,
    now: Timestamp,
    style: &TextStyle,
    out: &mut impl Write,
) -> Result<Shown, ShowError> {
    show_from(input, query, &mut EventStart::of(query), now, style, out)
}

/// [`show`], with `event_start` kept across this input and the records
/// that follow it, as a live session's ring and then its new records.
pub(super) fn show_from(
    input: impl BufRead,
    query: &Query,
    event_start: &mut EventStart,
    now: Timestamp,
    style: &TextStyle,
    out: &mut impl Write,
) -> Result<Shown, ShowError> {
    let start = query
        .since
        .map(|since| now.checked_sub(since).unwrap_or(Timestamp::MIN));
    let mut shown = Shown::default();
    let mut kept: VecDeque<Stored> = VecDeque::new();
    let mut line = String::new();
    for (index, read) in input.split(b'\n').enumerate() {
        let bytes = read.map_err(ShowError::Read)?;
        let stored = String::from_utf8(bytes)
            .ok()
            .and_then(|text| read_line(&text).ok());
        let Some(stored) = stored else {
            shown.unreadable += 1;
            shown.first_unreadable.get_or_insert(index + 1);
            continue;
        };
        // The start counts every record, whatever the other filters say.
        let reached = event_start.reached(&stored);
        if let Some(start) = start
            && stored.wall.is_none_or(|wall| wall < start)
        {
            continue;
        }
        if !reached || !query.shows(&stored) {
            continue;
        }
        match query.last {
            Some(last) => {
                if kept.len() == last {
                    kept.pop_front();
                }
                if last > 0 {
                    kept.push_back(stored);
                }
            }
            None => write_one(&mut line, &stored, query, style, out)?,
        }
    }
    for stored in &kept {
        write_one(&mut line, stored, query, style, out)?;
    }
    Ok(shown)
}

/// Write one record in the form `query` asks for.
pub(super) fn write_one(
    line: &mut String,
    stored: &Stored,
    query: &Query,
    style: &TextStyle,
    out: &mut impl Write,
) -> Result<(), ShowError> {
    line.clear();
    if query.json {
        json_line(line, &stored.record, stored.wall);
    } else {
        text_line(
            line,
            &stored.record,
            stored.wall.unwrap_or(Timestamp::UNIX_EPOCH),
            style,
        );
    }
    out.write_all(line.as_bytes()).map_err(ShowError::Write)
}

/// Why [`show`] stopped.
#[derive(Debug, Error)]
pub enum ShowError {
    /// The session file could not be read.
    #[error("cannot read the session log: {0}")]
    Read(#[source] io::Error),
    /// The output could not be written. A closed pipe, as `| head` leaves,
    /// is [`io::ErrorKind::BrokenPipe`].
    #[error("cannot write the log: {0}")]
    Write(#[source] io::Error),
}

/// Why the last session's log could not be shown.
#[derive(Debug, Error)]
pub enum LatestError {
    /// Neither `XDG_STATE_HOME` nor `HOME` is an absolute path.
    #[error("no log folder: set XDG_STATE_HOME or HOME to an absolute path")]
    NoFolder,
    /// No session has written its log yet.
    #[error("no session log at {} yet. A nested session writes one: start it with `wmonad --nested`", .0.display())]
    Missing(PathBuf),
    /// The log is there but cannot be opened or read.
    #[error("cannot read {}: {source}. Check that it is a file you can read", path.display())]
    Read {
        /// The log's path.
        path: PathBuf,
        /// Why it cannot be read.
        #[source]
        source: io::Error,
    },
    /// The output could not be written, and not because the reader left.
    #[error("cannot write the log to stdout: {0}")]
    Write(#[source] io::Error),
}

/// The newest session's log, `latest.jsonl` in the log folder that
/// `xdg_state_home` or `home` names.
///
/// # Errors
///
/// When neither names an absolute folder.
pub fn latest_log(
    xdg_state_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, LatestError> {
    log_dir(xdg_state_home, home)
        .map(|dir| dir.join(LATEST))
        .ok_or(LatestError::NoFolder)
}

/// Show the last session's log on `out` as `query` asks, for `wmonad log`.
///
/// It gives the notes for a person: lines left out, and times shown in UTC.
/// `out_is_terminal` and `NO_COLOR` decide the color, as for stderr. A
/// reader that closes `out` early, as `| head` does, ends the output with
/// no error.
///
/// # Errors
///
/// When the log is missing or cannot be read, or `out` cannot be written.
pub fn show_latest(
    query: &Query,
    env: &LogEnv,
    out_is_terminal: bool,
    out: &mut impl Write,
    clock: &dyn Clock,
) -> Result<Vec<String>, LatestError> {
    let path = latest_log(env.xdg_state_home.as_deref(), env.home.as_deref())?;
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(LatestError::Missing(path));
        }
        Err(source) => return Err(LatestError::Read { path, source }),
    };
    let style = TextStyle {
        color: use_color(out_is_terminal, env.no_color.as_deref()),
        zone: env.zone.clone(),
    };
    let mut notes: Vec<String> = env
        .zone_note
        .iter()
        .map(|note| format!("{note}; wmonad log shows UTC too"))
        .collect();
    match show(BufReader::new(file), query, clock.wall(), &style, out) {
        Ok(shown) => notes.extend(left_out(&path, shown)),
        Err(ShowError::Write(err)) if err.kind() == io::ErrorKind::BrokenPipe => {}
        Err(ShowError::Write(err)) => return Err(LatestError::Write(err)),
        Err(ShowError::Read(source)) => return Err(LatestError::Read { path, source }),
    }
    Ok(notes)
}

/// The note on the lines of `path` that are not records, if any.
fn left_out(path: &Path, shown: Shown) -> Option<String> {
    let first = shown.first_unreadable?;
    let path = path.display();
    Some(if shown.unreadable == 1 {
        format!("line {first} of {path} is not a log record and was left out")
    } else {
        format!(
            "{} lines of {path} are not log records and were left out; the first is line {first}",
            shown.unreadable
        )
    })
}

/// Why a `--since` value is not a time span.
#[derive(Debug, Error)]
pub enum SinceError {
    /// It does not parse, such as `5` with no unit, or has months or years.
    #[error("{text:?} is not a time span ({source}); write one such as 5m, 1h30m or 2d")]
    Unparsed {
        /// The value given.
        text: String,
        /// Why it does not parse.
        #[source]
        source: jiff::Error,
    },
    /// It is negative, such as `-5m` or `5m ago`.
    #[error(
        "{0:?} goes back in time; write how long ago it starts without \"ago\" or a minus, such as 5m"
    )]
    Negative(String),
}

/// A `--since` value: a span such as `5m`, `1h30m` or `2 days`, with a
/// day counted as 24 hours. Months and years have no fixed length and are
/// refused.
///
/// # Errors
///
/// When `text` is no such span, or a negative one.
pub fn parse_since(text: &str) -> Result<SignedDuration, SinceError> {
    let unparsed = |source| SinceError::Unparsed {
        text: text.to_owned(),
        source,
    };
    let span: Span = text.parse().map_err(unparsed)?;
    let since = span
        .to_duration(SpanRelativeTo::days_are_24_hours())
        .map_err(unparsed)?;
    if since.is_negative() {
        return Err(SinceError::Negative(text.to_owned()));
    }
    Ok(since)
}
