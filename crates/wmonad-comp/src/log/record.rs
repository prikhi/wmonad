//! The log record: one line of the merged stream, from either process.

use std::fmt;
use std::time::Duration;

use super::target::Target;

/// How serious a record is, from the most to the least serious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Something failed, and the user loses a feature.
    Error,
    /// Something failed, but wmonad recovered.
    Warn,
    /// A lifecycle event.
    Info,
    /// One line per decision.
    Debug,
    /// One line per event or per frame.
    Trace,
}

impl Level {
    /// The level in upper case, as the text format shows it.
    #[must_use]
    pub const fn upper(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Trace => "TRACE",
        }
    }

    /// The level in lower case, as the JSON format writes it.
    #[must_use]
    pub const fn lower(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }
}

impl From<tracing::Level> for Level {
    fn from(level: tracing::Level) -> Self {
        match level {
            tracing::Level::ERROR => Self::Error,
            tracing::Level::WARN => Self::Warn,
            tracing::Level::INFO => Self::Info,
            tracing::Level::DEBUG => Self::Debug,
            tracing::Level::TRACE => Self::Trace,
        }
    }
}

/// The process that wrote a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Process {
    /// The Rust compositor.
    Comp,
    /// The Haskell WM.
    Wm,
}

impl Process {
    /// The name the JSON format writes.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Comp => "comp",
            Self::Wm => "wm",
        }
    }
}

/// The value of one structured field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// Text, or any value that only has a text form.
    Text(String),
    /// A signed integer.
    Int(i64),
    /// An unsigned integer.
    Uint(u64),
    /// A boolean.
    Bool(bool),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Int(n) => write!(f, "{n}"),
            Self::Uint(n) => write!(f, "{n}"),
            Self::Bool(b) => write!(f, "{b}"),
        }
    }
}

/// One structured field of a record, such as `output = HEADLESS-1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The field's name.
    pub name: String,
    /// The field's value.
    pub value: Value,
}

impl Field {
    /// A field with this name and value.
    #[must_use]
    pub fn new(name: impl Into<String>, value: Value) -> Self {
        Self {
            name: name.into(),
            value,
        }
    }
}

/// Where in the source a record was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// The source file.
    pub file: String,
    /// The line in the file.
    pub line: u32,
}

/// A record before the hub stamps it: what its writer knows.
///
/// The hub adds the sequence number, the monotonic time and the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// How serious the record is.
    pub level: Level,
    /// Where the record comes from, such as `comp.input`.
    pub target: Target,
    /// The message text.
    pub message: String,
    /// The structured fields, in the order they were written.
    pub fields: Vec<Field>,
    /// The manage cycle that the record belongs to, if any.
    pub event: Option<u64>,
    /// The windows that the record is about.
    pub windows: Vec<u64>,
    /// The config generation that wrote the record, if known.
    pub generation: Option<u64>,
    /// Where in the source the record was written, if known.
    pub location: Option<Location>,
}

impl Draft {
    /// A draft with only a level, a target and a message.
    #[must_use]
    pub fn new(level: Level, target: Target, message: impl Into<String>) -> Self {
        Self {
            level,
            target,
            message: message.into(),
            fields: Vec::new(),
            event: None,
            windows: Vec::new(),
            generation: None,
            location: None,
        }
    }
}

/// One record of the merged log stream.
///
/// A record has no wall-clock time. Only the sinks add it, when they write
/// the record out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRecord {
    /// The session-unique sequence number. It starts at 1, and the hub
    /// gives each record the next number.
    pub seq: u64,
    /// The monotonic time since the hub started.
    pub mono: Duration,
    /// The process that wrote the record.
    pub process: Process,
    /// How serious the record is.
    pub level: Level,
    /// Where the record comes from, such as `comp.input`.
    pub target: Target,
    /// The message text.
    pub message: String,
    /// The structured fields, in the order they were written.
    pub fields: Vec<Field>,
    /// The manage cycle that the record belongs to, if any.
    pub event: Option<u64>,
    /// The windows that the record is about.
    pub windows: Vec<u64>,
    /// The config generation that wrote the record, if known.
    pub generation: Option<u64>,
    /// Where in the source the record was written, if known.
    pub location: Option<Location>,
}

impl LogRecord {
    /// Stamp a draft with its sequence number, time and process.
    #[must_use]
    pub fn stamp(draft: Draft, seq: u64, mono: Duration, process: Process) -> Self {
        let Draft {
            level,
            target,
            message,
            fields,
            event,
            windows,
            generation,
            location,
        } = draft;
        Self {
            seq,
            mono,
            process,
            level,
            target,
            message,
            fields,
            event,
            windows,
            generation,
            location,
        }
    }

    /// About how many bytes the record holds in memory, to cap the ring.
    #[must_use]
    pub fn approx_bytes(&self) -> usize {
        let fields: usize = self
            .fields
            .iter()
            .map(|field| {
                let value = match &field.value {
                    Value::Text(text) => text.len(),
                    Value::Int(_) | Value::Uint(_) | Value::Bool(_) => 0,
                };
                size_of::<Field>() + field.name.len() + value
            })
            .sum();
        size_of::<Self>()
            + self.target.as_str().len()
            + self.message.len()
            + fields
            + self.windows.len() * size_of::<u64>()
            + self.location.as_ref().map_or(0, |loc| loc.file.len())
    }
}
