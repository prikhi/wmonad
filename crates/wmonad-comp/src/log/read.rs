//! The session file read back: each JSON line as the record it was written
//! from, for `wmonad log`. [`json_line`](super::json_line) writes the
//! lines, and a line read here writes the same line again.

use std::borrow::Cow;
use std::fmt;
use std::time::Duration;

use jiff::Timestamp;
use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use thiserror::Error;

use super::record::{Draft, Level, Location, LogRecord, Process, Target, TargetError, Value};

/// A record read from the session file, with the wall time its line holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    /// The record.
    pub record: LogRecord,
    /// When it was written, in UTC. Only the goldens leave it out.
    pub wall: Option<Timestamp>,
}

/// Why a line of the session file is not a record.
#[derive(Debug, Error)]
pub enum ReadError {
    /// The line is not a JSON object with the keys a record has.
    #[error("not a log record: {0}")]
    Shape(#[from] serde_json::Error),
    /// The process is neither `comp` nor `wm`.
    #[error("unknown process {0:?}")]
    Process(String),
    /// The level is not one of `error`, `warn`, `info`, `debug` and `trace`.
    #[error("unknown level {0:?}")]
    Level(String),
    /// The target is not a dotted target.
    #[error(transparent)]
    Target(#[from] TargetError),
    /// The wall time is not an RFC 3339 time in UTC.
    #[error("the wall time is not a time: {0}")]
    Wall(#[from] jiff::Error),
    /// The source location has a file and no line, or a line and no file.
    #[error("a source location needs both a file and a line")]
    Location,
}

/// The keys of one line, as [`json_line`](super::json_line) writes them.
/// Keys a newer writer adds are skipped.
#[derive(Deserialize)]
struct Written {
    seq: u64,
    mono_ns: u64,
    wall: Option<String>,
    process: String,
    level: String,
    target: String,
    msg: String,
    #[serde(default)]
    fields: Fields,
    event: Option<u64>,
    #[serde(default)]
    windows: Vec<u64>,
    #[serde(rename = "gen")]
    generation: Option<u64>,
    file: Option<String>,
    line: Option<u32>,
}

/// A record's fields in the order the line holds them.
#[derive(Default)]
struct Fields(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(FieldsVisitor)
    }
}

/// Reads the `fields` object one key at a time, so its order stays.
struct FieldsVisitor;

impl<'de> Visitor<'de> for FieldsVisitor {
    type Value = Fields;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object of text, integer and boolean fields")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Fields, A::Error> {
        let mut fields = Vec::new();
        while let Some((key, value)) = map.next_entry::<String, FieldValue>()? {
            fields.push((key, value.0));
        }
        Ok(Fields(fields))
    }
}

/// One field's value: a string, an integer or a boolean.
struct FieldValue(Value);

impl<'de> Deserialize<'de> for FieldValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(FieldValueVisitor)
    }
}

/// Reads a field's value. A non-negative integer reads as unsigned: both
/// kinds write the same digits.
struct FieldValueVisitor;

impl Visitor<'_> for FieldValueVisitor {
    type Value = FieldValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a string, an integer or a boolean")
    }

    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<FieldValue, E> {
        Ok(FieldValue(Value::Text(v.to_owned())))
    }

    fn visit_string<E: serde::de::Error>(self, v: String) -> Result<FieldValue, E> {
        Ok(FieldValue(Value::Text(v)))
    }

    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<FieldValue, E> {
        Ok(FieldValue(Value::Uint(v)))
    }

    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<FieldValue, E> {
        Ok(FieldValue(
            u64::try_from(v).map_or(Value::Int(v), Value::Uint),
        ))
    }

    fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<FieldValue, E> {
        Ok(FieldValue(Value::Bool(v)))
    }
}

/// The record one line of the session file holds.
///
/// # Errors
///
/// When the line is not a record [`json_line`](super::json_line) could
/// have written, such as the half-written last line of a crashed session.
pub fn read_line(line: &str) -> Result<Stored, ReadError> {
    let line: Written = serde_json::from_str(line)?;
    let process = match line.process.as_str() {
        "comp" => Process::Comp,
        "wm" => Process::Wm,
        _ => return Err(ReadError::Process(line.process)),
    };
    let level = match line.level.as_str() {
        "error" => Level::Error,
        "warn" => Level::Warn,
        "info" => Level::Info,
        "debug" => Level::Debug,
        "trace" => Level::Trace,
        _ => return Err(ReadError::Level(line.level)),
    };
    let location = match (line.file, line.line) {
        (Some(file), Some(number)) => Some(Location {
            file: Cow::Owned(file),
            line: number,
        }),
        (None, None) => None,
        _ => return Err(ReadError::Location),
    };
    let wall = line
        .wall
        .map(|wall| wall.parse::<Timestamp>())
        .transpose()?;
    let mut draft = Draft::new(level, Target::new(line.target)?, line.msg);
    draft.fields = line.fields.0;
    draft.event = line.event;
    draft.windows = line.windows;
    draft.generation = line.generation;
    draft.location = location;
    Ok(Stored {
        record: LogRecord::new(line.seq, Duration::from_nanos(line.mono_ns), process, draft),
        wall,
    })
}
