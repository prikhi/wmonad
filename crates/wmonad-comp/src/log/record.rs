//! The log record and the pieces it is made of.

use std::borrow::Cow;
use std::fmt;
use std::mem::size_of;
use std::time::Duration;

use thiserror::Error;

/// The longest target, in bytes.
pub const TARGET_MAX: usize = 64;

/// The most bytes a record's message holds, and each of its text fields,
/// for every source (ADR 0038): the cap that the WM's runtime holds each
/// log batch to.
pub const MESSAGE_MAX: usize = 16 * 1024;

/// The process a record comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Process {
    /// The Rust compositor.
    Comp,
    /// The Haskell window manager.
    Wm,
}

impl Process {
    /// The name the sinks write: `comp` or `wm`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Comp => "comp",
            Self::Wm => "wm",
        }
    }
}

/// How severe a record is, most severe first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Something failed, and the user loses a feature.
    Error,
    /// Something failed, but wmonad recovered.
    Warn,
    /// A lifecycle event.
    Info,
    /// One decision.
    Debug,
    /// One event or one frame.
    Trace,
}

impl Level {
    /// The upper-case name the text sink writes, such as `DEBUG`.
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

    /// The lower-case name the JSON sink writes, such as `debug`.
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

impl From<Level> for tracing::Level {
    fn from(level: Level) -> Self {
        match level {
            Level::Error => Self::ERROR,
            Level::Warn => Self::WARN,
            Level::Info => Self::INFO,
            Level::Debug => Self::DEBUG,
            Level::Trace => Self::TRACE,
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

/// A dotted, lower-case name for where a record comes from, such as
/// `comp.input.keyboard` (`docs/agents/logging.md`, "Targets").
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Target(Cow<'static, str>);

/// Why a string is not a target.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum TargetError {
    /// The string is longer than [`TARGET_MAX`] bytes.
    #[error("a target has at most {TARGET_MAX} bytes, this one has {0}")]
    TooLong(usize),
    /// The string does not match `[a-z][a-z0-9_]*(\.[a-z0-9_]+)*`.
    #[error("a target is dotted lower-case words, like comp.input: {0:?}")]
    Malformed(String),
}

impl Target {
    /// Check that `name` is a target.
    ///
    /// # Errors
    ///
    /// Fails when `name` is too long or not dotted lower-case words.
    pub fn new(name: impl Into<Cow<'static, str>>) -> Result<Self, TargetError> {
        let name = name.into();
        if name.len() > TARGET_MAX {
            return Err(TargetError::TooLong(name.len()));
        }
        if well_formed(&name) {
            Ok(Self(name))
        } else {
            Err(TargetError::Malformed(name.into_owned()))
        }
    }

    /// The target for Rust code in the module `path`, such as
    /// `wmonad_comp::input` (becomes `comp.input`) or `smithay::wayland`
    /// (stays `smithay.wayland`). Another wmonad crate `wmonad_x` maps to
    /// `comp.x`, and any other crate `c` to `smithay.c`. A name too long
    /// is cut at a whole segment.
    #[must_use]
    pub fn from_module_path(path: &str) -> Self {
        let mut parts = path.split("::");
        let krate = parts.next().unwrap_or_default();
        let mut out = String::with_capacity(path.len());
        match krate {
            "wmonad_comp" | "wmonad_compositor" => out.push_str("comp"),
            "smithay" => out.push_str("smithay"),
            other => {
                if let Some(rest) = other.strip_prefix("wmonad_") {
                    out.push_str("comp");
                    if !push_segment(&mut out, rest) {
                        return Self(Cow::Owned(out));
                    }
                } else {
                    out.push_str("smithay");
                    if !push_segment(&mut out, other) {
                        return Self(Cow::Owned(out));
                    }
                }
            }
        }
        for part in parts {
            if !push_segment(&mut out, part) {
                break;
            }
        }
        Self(Cow::Owned(out))
    }

    /// The target as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether `name` matches `[a-z][a-z0-9_]*(\.[a-z0-9_]+)*`.
fn well_formed(name: &str) -> bool {
    let mut segments = name.split('.');
    let first_ok = segments.next().is_some_and(|first| {
        first.starts_with(|c: char| c.is_ascii_lowercase()) && first.chars().all(segment_char)
    });
    first_ok && segments.all(|s| !s.is_empty() && s.chars().all(segment_char))
}

const fn segment_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'
}

/// Append `.segment`, lower-cased with other characters made `_`. An
/// empty segment is skipped. False when the segment would take the target
/// past [`TARGET_MAX`]: then nothing is appended, and the target ends here.
fn push_segment(out: &mut String, segment: &str) -> bool {
    if segment.is_empty() {
        return true;
    }
    if out.len() + 1 + segment.len() > TARGET_MAX {
        return false;
    }
    out.push('.');
    out.extend(segment.chars().map(|c| {
        let c = c.to_ascii_lowercase();
        if segment_char(c) { c } else { '_' }
    }));
    true
}

/// A field's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// Text.
    Text(String),
    /// A signed integer.
    Int(i64),
    /// An unsigned integer.
    Uint(u64),
    /// A boolean.
    Bool(bool),
}

/// Where in the source a record was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// The source file.
    pub file: Cow<'static, str>,
    /// The line in it.
    pub line: u32,
}

/// What a record says before the hub gives it a number and a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    /// How severe it is.
    pub level: Level,
    /// Where it comes from.
    pub target: Target,
    /// The message.
    pub message: String,
    /// Named values, in order.
    pub fields: Vec<(String, Value)>,
    /// The manage cycle it belongs to, if any.
    pub event: Option<u64>,
    /// The windows it is about.
    pub windows: Vec<u64>,
    /// The WM generation that made it, if any.
    pub generation: Option<u64>,
    /// Where in the source it was made.
    pub location: Option<Location>,
}

impl Draft {
    /// The draft with its message and each text field cut to
    /// [`MESSAGE_MAX`] bytes, at a character boundary. A cut message gets a
    /// `message_bytes` field with the length it had, and a cut field
    /// `NAME` a `NAME_bytes` field, after the draft's own fields. A cut
    /// text gives back the memory past its end. A text that fits stays as
    /// it is.
    pub(super) fn cut(mut self) -> Self {
        if let Some(bytes) = cut_text(&mut self.message) {
            self.mark_cut(bytes);
        }
        let marks: Vec<(String, Value)> = self
            .fields
            .iter_mut()
            .filter_map(|(name, value)| match value {
                Value::Text(text) => {
                    cut_text(text).map(|bytes| (format!("{name}_bytes"), bytes_value(bytes)))
                }
                Value::Int(_) | Value::Uint(_) | Value::Bool(_) => None,
            })
            .collect();
        self.fields.extend(marks);
        self
    }

    /// Add the `message_bytes` field: the message had `bytes` before it
    /// was cut.
    pub(crate) fn mark_cut(&mut self, bytes: usize) {
        self.fields
            .push(("message_bytes".to_owned(), bytes_value(bytes)));
    }

    /// A draft with only a level, target and message.
    #[must_use]
    pub const fn new(level: Level, target: Target, message: String) -> Self {
        Self {
            level,
            target,
            message,
            fields: Vec::new(),
            event: None,
            windows: Vec::new(),
            generation: None,
            location: None,
        }
    }
}

/// Cut `text` to [`MESSAGE_MAX`] bytes at a character boundary, giving
/// back the memory past its end, and give the bytes it had, if it was cut.
fn cut_text(text: &mut String) -> Option<usize> {
    let bytes = text.len();
    if bytes <= MESSAGE_MAX {
        return None;
    }
    let end = text.floor_char_boundary(MESSAGE_MAX);
    text.truncate(end);
    text.shrink_to_fit();
    Some(bytes)
}

/// A length in bytes as a field's value.
fn bytes_value(bytes: usize) -> Value {
    Value::Uint(u64::try_from(bytes).unwrap_or(u64::MAX))
}

/// One record in the merged stream. Only the hub makes them, so every
/// record has a session-unique number. Wall time is not here: each sink
/// adds its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogRecord {
    seq: u64,
    mono: Duration,
    process: Process,
    draft: Draft,
}

impl LogRecord {
    pub(super) const fn new(seq: u64, mono: Duration, process: Process, draft: Draft) -> Self {
        Self {
            seq,
            mono,
            process,
            draft,
        }
    }

    /// The record's number in the session, from 1.
    #[must_use]
    pub const fn seq(&self) -> u64 {
        self.seq
    }

    /// Monotonic time since the hub started.
    #[must_use]
    pub const fn mono(&self) -> Duration {
        self.mono
    }

    /// The process it comes from.
    #[must_use]
    pub const fn process(&self) -> Process {
        self.process
    }

    /// Everything else the record says.
    #[must_use]
    pub const fn draft(&self) -> &Draft {
        &self.draft
    }

    /// About how many bytes the record holds, for the ring's and the
    /// sink queues' byte caps.
    #[must_use]
    pub fn size(&self) -> usize {
        let d = &self.draft;
        let fields: usize = d
            .fields
            .iter()
            .map(|(key, value)| {
                key.len()
                    + size_of::<(String, Value)>()
                    + match value {
                        Value::Text(text) => text.len(),
                        Value::Int(_) | Value::Uint(_) | Value::Bool(_) => 0,
                    }
            })
            .sum();
        size_of::<Self>()
            + d.target.as_str().len()
            + d.message.len()
            + fields
            + d.windows.len() * size_of::<u64>()
            + d.location.as_ref().map_or(0, |l| l.file.len())
    }
}
