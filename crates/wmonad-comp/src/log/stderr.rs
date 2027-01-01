//! The stderr sink: one text line per record.

use std::ffi::OsStr;
use std::io::{self, IsTerminal, Write};

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::format::{TextStyle, text_line};
use super::record::LogRecord;
use super::sink::Sink;

/// Whether stderr gets color: only on a terminal, and never when
/// `NO_COLOR` is set to anything but the empty string
/// (<https://no-color.org>).
#[must_use]
pub fn use_color(is_terminal: bool, no_color: Option<&OsStr>) -> bool {
    is_terminal && no_color.is_none_or(OsStr::is_empty)
}

/// Writes text lines to a stream, stderr in a real run, with the time of
/// day in the local time zone.
#[derive(Debug)]
pub struct StderrSink<W> {
    out: W,
    style: TextStyle,
    line: String,
}

/// The time zone found, or UTC and a note saying why, when none was.
#[must_use]
pub fn zone_or_utc(found: Result<TimeZone, jiff::Error>) -> (TimeZone, Option<String>) {
    match found {
        Ok(zone) => (zone, None),
        Err(err) => (TimeZone::UTC, Some(format!("stderr shows UTC: {err}"))),
    }
}

/// Whether this process's stderr is a terminal, which decides its color.
#[must_use]
#[expect(
    clippy::disallowed_methods,
    reason = "console output: the log hub's stderr sink owns stderr"
)]
pub(super) fn stderr_is_terminal() -> bool {
    io::stderr().is_terminal()
}

impl StderrSink<io::Stderr> {
    /// A sink for this process's stderr, showing times in `zone`.
    #[must_use]
    #[expect(
        clippy::disallowed_methods,
        reason = "console output: the log hub's stderr sink owns stderr"
    )]
    pub fn stderr(color: bool, zone: TimeZone) -> Self {
        Self::new(io::stderr(), color, zone)
    }
}

impl<W: Write + Send + 'static> StderrSink<W> {
    /// A sink writing to `out`, showing times in `zone`.
    pub const fn new(out: W, color: bool, zone: TimeZone) -> Self {
        Self {
            out,
            style: TextStyle { color, zone },
            line: String::new(),
        }
    }
}

impl<W: Write + Send + 'static> Sink for StderrSink<W> {
    fn name(&self) -> &'static str {
        "stderr"
    }

    fn write(&mut self, record: &LogRecord, wall: Timestamp) -> io::Result<()> {
        self.line.clear();
        text_line(&mut self.line, record, wall, &self.style);
        self.out.write_all(self.line.as_bytes())
    }
}
