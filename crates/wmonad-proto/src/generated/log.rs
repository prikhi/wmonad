//! The `log` family, generated from `protocol/wmonad/log/v1/log.proto`.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

use crate::wire::{self, DecodeError, EncodeError, Reader, Wire, Writer};

/// How severe a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    /// The value's number in the schema, which the wire carries.
    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            Self::Error => 0,
            Self::Warn => 1,
            Self::Info => 2,
            Self::Debug => 3,
            Self::Trace => 4,
        }
    }

    /// The minor version this value arrived in. Send it only to a peer
    /// whose agreed version has it, since a reader refuses a value its
    /// schema lacks.
    #[must_use]
    pub const fn since(self) -> u32 {
        match self {
            Self::Error | Self::Warn | Self::Info | Self::Debug | Self::Trace => 0,
        }
    }
}

impl Wire for Level {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.number().write(w)
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        match u32::read(r)? {
            0 => Ok(Self::Error),
            1 => Ok(Self::Warn),
            2 => Ok(Self::Info),
            3 => Ok(Self::Debug),
            4 => Ok(Self::Trace),
            value => Err(DecodeError::UnknownValue {
                enumeration: "Level",
                value,
            }),
        }
    }
}

/// The most detailed level a filter lets through, or none at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Threshold {
    /// No record.
    Off,
    /// Errors only.
    Error,
    /// Warnings and errors.
    Warn,
    /// Info and above.
    Info,
    /// Debug and above.
    Debug,
    /// Every record.
    Trace,
}

impl Threshold {
    /// The value's number in the schema, which the wire carries.
    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Error => 1,
            Self::Warn => 2,
            Self::Info => 3,
            Self::Debug => 4,
            Self::Trace => 5,
        }
    }

    /// The minor version this value arrived in. Send it only to a peer
    /// whose agreed version has it, since a reader refuses a value its
    /// schema lacks.
    #[must_use]
    pub const fn since(self) -> u32 {
        match self {
            Self::Off | Self::Error | Self::Warn | Self::Info | Self::Debug | Self::Trace => 0,
        }
    }
}

impl Wire for Threshold {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.number().write(w)
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        match u32::read(r)? {
            0 => Ok(Self::Off),
            1 => Ok(Self::Error),
            2 => Ok(Self::Warn),
            3 => Ok(Self::Info),
            4 => Ok(Self::Debug),
            5 => Ok(Self::Trace),
            value => Err(DecodeError::UnknownValue {
                enumeration: "Threshold",
                value,
            }),
        }
    }
}

/// The WM's log filter, from the compositor after the hello and on every
/// change. The WM builds no record the filter holds back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFilterSet {
    /// The filter's generation, which each `LogBatch` names, so the
    /// compositor can tell records made under an older filter.
    pub filter_generation: u64,
    /// The threshold of a target no directive names.
    pub default: Threshold,
    /// The threshold of each dotted target, such as `wm.layout`, and of the
    /// targets below it, by whole segments. The most specific one wins, and
    /// of two for the same target, the later.
    pub directives: Vec<LogDirective>,
}

impl Wire for LogFilterSet {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2 + usize::from(!self.directives.is_empty()), w)?;
        wire::key(1, w)?;
        self.filter_generation.write(w)?;
        wire::key(2, w)?;
        self.default.write(w)?;
        if !self.directives.is_empty() {
            wire::key(3, w)?;
            wire::write_list(&self.directives, w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            filter_generation: Option<u64>,
            default: Option<Threshold>,
            directives: Option<Vec<LogDirective>>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "LogFilterSet", |r, key| match key {
            1 => wire::set(
                &mut slots.filter_generation,
                <u64>::read(r)?,
                "LogFilterSet",
                1,
            ),
            2 => wire::set(&mut slots.default, <Threshold>::read(r)?, "LogFilterSet", 2),
            3 => wire::set(
                &mut slots.directives,
                wire::read_list(r)?,
                "LogFilterSet",
                3,
            ),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            filter_generation: wire::required(
                slots.filter_generation,
                "LogFilterSet",
                "filter_generation",
                1,
            )?,
            default: wire::required(slots.default, "LogFilterSet", "default", 2)?,
            directives: slots.directives.unwrap_or_default(),
        })
    }
}

impl wire::Message for LogFilterSet {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

impl wire::Framed for LogFilterSet {
    const FRAME_TYPE: u32 = 7;
}

/// One target's threshold in a filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogDirective {
    /// The dotted target, such as `wm.layout`, as `docs/agents/logging.md`
    /// ("Targets") shapes one: at most 64 bytes.
    pub target: String,
    /// Its threshold.
    pub threshold: Threshold,
}

impl Wire for LogDirective {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.target.write(w)?;
        wire::key(2, w)?;
        self.threshold.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            target: Option<String>,
            threshold: Option<Threshold>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "LogDirective", |r, key| match key {
            1 => wire::set(&mut slots.target, <String>::read(r)?, "LogDirective", 1),
            2 => wire::set(
                &mut slots.threshold,
                <Threshold>::read(r)?,
                "LogDirective",
                2,
            ),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            target: wire::required(slots.target, "LogDirective", "target", 1)?,
            threshold: wire::required(slots.threshold, "LogDirective", "threshold", 2)?,
        })
    }
}

impl wire::Message for LogDirective {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// The WM's log records since its last batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogBatch {
    /// The records, oldest first.
    pub records: Vec<LogRecord>,
    /// How many records the WM dropped since its last batch, because its
    /// queue was full or a record was too big to send even cut.
    pub dropped: u64,
    /// The generation of the filter the records were made under.
    pub filter_generation: u64,
}

impl Wire for LogBatch {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2 + usize::from(!self.records.is_empty()), w)?;
        if !self.records.is_empty() {
            wire::key(1, w)?;
            wire::write_list(&self.records, w)?;
        }
        wire::key(2, w)?;
        self.dropped.write(w)?;
        wire::key(3, w)?;
        self.filter_generation.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            records: Option<Vec<LogRecord>>,
            dropped: Option<u64>,
            filter_generation: Option<u64>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "LogBatch", |r, key| match key {
            1 => wire::set(&mut slots.records, wire::read_list(r)?, "LogBatch", 1),
            2 => wire::set(&mut slots.dropped, <u64>::read(r)?, "LogBatch", 2),
            3 => wire::set(&mut slots.filter_generation, <u64>::read(r)?, "LogBatch", 3),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            records: slots.records.unwrap_or_default(),
            dropped: wire::required(slots.dropped, "LogBatch", "dropped", 2)?,
            filter_generation: wire::required(
                slots.filter_generation,
                "LogBatch",
                "filter_generation",
                3,
            )?,
        })
    }
}

impl wire::Message for LogBatch {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

impl wire::Framed for LogBatch {
    const FRAME_TYPE: u32 = 8;
}

/// One log record the WM made. The compositor gives it its number, its
/// time, its process and the WM's generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRecord {
    /// How severe it is.
    pub level: Level,
    /// Where it comes from: a dotted target under `wm` or `user`, as
    /// `docs/agents/logging.md` ("Targets") shapes one: at most 64 bytes.
    pub target: String,
    /// The message.
    pub message: String,
    /// Named values, in order.
    pub fields: Vec<LogField>,
    /// The manage cycle it belongs to, by its `seq`, if any.
    pub event: Option<u64>,
    /// The windows it is about.
    pub windows: Vec<u64>,
    /// Where in the WM's source it was made, if known.
    pub location: Option<LogLocation>,
}

impl Wire for LogRecord {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(
            3 + usize::from(!self.fields.is_empty())
                + usize::from(self.event.is_some())
                + usize::from(!self.windows.is_empty())
                + usize::from(self.location.is_some()),
            w,
        )?;
        wire::key(1, w)?;
        self.level.write(w)?;
        wire::key(2, w)?;
        self.target.write(w)?;
        wire::key(3, w)?;
        self.message.write(w)?;
        if !self.fields.is_empty() {
            wire::key(4, w)?;
            wire::write_list(&self.fields, w)?;
        }
        if let Some(value) = &self.event {
            wire::key(5, w)?;
            value.write(w)?;
        }
        if !self.windows.is_empty() {
            wire::key(6, w)?;
            wire::write_list(&self.windows, w)?;
        }
        if let Some(value) = &self.location {
            wire::key(7, w)?;
            value.write(w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            level: Option<Level>,
            target: Option<String>,
            message: Option<String>,
            fields: Option<Vec<LogField>>,
            event: Option<u64>,
            windows: Option<Vec<u64>>,
            location: Option<LogLocation>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "LogRecord", |r, key| match key {
            1 => wire::set(&mut slots.level, <Level>::read(r)?, "LogRecord", 1),
            2 => wire::set(&mut slots.target, <String>::read(r)?, "LogRecord", 2),
            3 => wire::set(&mut slots.message, <String>::read(r)?, "LogRecord", 3),
            4 => wire::set(&mut slots.fields, wire::read_list(r)?, "LogRecord", 4),
            5 => wire::set(&mut slots.event, <u64>::read(r)?, "LogRecord", 5),
            6 => wire::set(&mut slots.windows, wire::read_list(r)?, "LogRecord", 6),
            7 => wire::set(&mut slots.location, <LogLocation>::read(r)?, "LogRecord", 7),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            level: wire::required(slots.level, "LogRecord", "level", 1)?,
            target: wire::required(slots.target, "LogRecord", "target", 2)?,
            message: wire::required(slots.message, "LogRecord", "message", 3)?,
            fields: slots.fields.unwrap_or_default(),
            event: slots.event,
            windows: slots.windows.unwrap_or_default(),
            location: slots.location,
        })
    }
}

impl wire::Message for LogRecord {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// One named value of a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogField {
    /// The name.
    pub name: String,
    /// The value.
    pub value: LogValue,
}

impl Wire for LogField {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.name.write(w)?;
        wire::key(2, w)?;
        self.value.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            name: Option<String>,
            value: Option<LogValue>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "LogField", |r, key| match key {
            1 => wire::set(&mut slots.name, <String>::read(r)?, "LogField", 1),
            2 => wire::set(&mut slots.value, <LogValue>::read(r)?, "LogField", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            name: wire::required(slots.name, "LogField", "name", 1)?,
            value: wire::required(slots.value, "LogField", "value", 2)?,
        })
    }
}

impl wire::Message for LogField {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A field's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogValue {
    /// Text.
    Text(String),
    /// A signed integer.
    Int(i64),
    /// An unsigned integer.
    Uint(u64),
    /// A boolean.
    Flag(bool),
}

impl LogValue {
    /// The minor version this variant arrived in. Send it only to a peer
    /// whose agreed version has it, since a reader refuses a variant its
    /// schema lacks.
    #[must_use]
    pub const fn since(&self) -> u32 {
        match self {
            Self::Text(_) | Self::Int(_) | Self::Uint(_) | Self::Flag(_) => 0,
        }
    }
}

impl Wire for LogValue {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        match self {
            Self::Text(value) => {
                wire::map_header(1, w)?;
                wire::key(1, w)?;
                value.write(w)
            }
            Self::Int(value) => {
                wire::map_header(1, w)?;
                wire::key(2, w)?;
                value.write(w)
            }
            Self::Uint(value) => {
                wire::map_header(1, w)?;
                wire::key(3, w)?;
                value.write(w)
            }
            Self::Flag(value) => {
                wire::map_header(1, w)?;
                wire::key(4, w)?;
                value.write(w)
            }
        }
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (key, end) = wire::union_start(r, "LogValue")?;
        let value = match key {
            1 => Self::Text(<String>::read(r)?),
            2 => Self::Int(<i64>::read(r)?),
            3 => Self::Uint(<u64>::read(r)?),
            4 => Self::Flag(<bool>::read(r)?),
            key => {
                return Err(DecodeError::UnknownVariant {
                    message: "LogValue",
                    key,
                });
            }
        };
        wire::union_end(r, end, "LogValue")?;
        Ok(value)
    }
}

impl wire::Message for LogValue {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// Where in the source a record was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLocation {
    /// The source file.
    pub file: String,
    /// The line in it.
    pub line: u32,
}

impl Wire for LogLocation {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.file.write(w)?;
        wire::key(2, w)?;
        self.line.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            file: Option<String>,
            line: Option<u32>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "LogLocation", |r, key| match key {
            1 => wire::set(&mut slots.file, <String>::read(r)?, "LogLocation", 1),
            2 => wire::set(&mut slots.line, <u32>::read(r)?, "LogLocation", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            file: wire::required(slots.file, "LogLocation", "file", 1)?,
            line: wire::required(slots.line, "LogLocation", "line", 2)?,
        })
    }
}

impl wire::Message for LogLocation {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}
