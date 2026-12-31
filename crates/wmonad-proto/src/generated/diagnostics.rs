//! The `diagnostics` family, generated from `protocol/wmonad/diagnostics/v1/diagnostics.proto`.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

use crate::wire::{self, DecodeError, EncodeError, Reader, Wire, Writer};

/// What went wrong, as a stable code.
///
/// A code shows as `WMONAD-` and its number in four digits, such as
/// `WMONAD-0002`, on the banner, in the log record's `code` field and in
/// `wmonad msg errors`. A number is never renumbered or reused: a removed
/// code's number is reserved. Each issue that raises a new failure adds its
/// code here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// A step of the WM threw, so the WM dropped it whole, with its effects
    /// and its records, and went on from the model before it. The step guard
    /// raises it, with the step as its subject.
    StepThrew,
    /// The WM exited while it was joined, and the supervisor did not ask it
    /// to. The compositor raises it, and the supervisor starts a WM again.
    WmExited,
    /// The compositor refused the WM's hello, because the two share no
    /// protocol major version. The compositor raises it, and the supervisor
    /// steps down to the next WM of its chain.
    HelloRefused,
}

impl Code {
    /// The value's number in the schema, which the wire carries.
    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            Self::StepThrew => 0,
            Self::WmExited => 1,
            Self::HelloRefused => 2,
        }
    }
}

impl Wire for Code {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.number().write(w)
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        match u32::read(r)? {
            0 => Ok(Self::StepThrew),
            1 => Ok(Self::WmExited),
            2 => Ok(Self::HelloRefused),
            value => Err(DecodeError::UnknownValue {
                enumeration: "Code",
                value,
            }),
        }
    }
}

/// How severe a diagnostic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    /// Something failed, and the user loses a feature.
    Error,
    /// Something failed, but wmonad recovered.
    Warning,
}

impl Severity {
    /// The value's number in the schema, which the wire carries.
    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            Self::Error => 0,
            Self::Warning => 1,
        }
    }
}

impl Wire for Severity {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.number().write(w)
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        match u32::read(r)? {
            0 => Ok(Self::Error),
            1 => Ok(Self::Warning),
            value => Err(DecodeError::UnknownValue {
                enumeration: "Severity",
                value,
            }),
        }
    }
}

/// One failure a user must see: what went wrong and what to do next. Two
/// diagnostics are the same when their code, location and subject agree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// What went wrong, as a stable code.
    pub code: Code,
    /// How severe it is.
    pub severity: Severity,
    /// What went wrong, as a sentence for the user.
    pub what: String,
    /// What to do next, as a sentence for the user. Every diagnostic says
    /// it.
    pub next: String,
    /// Where in the user's source it went wrong, if a place is known.
    pub location: Option<Location>,
    /// What it is about, such as a binding's, a rule's or a layout's name, if
    /// anything.
    pub subject: Option<String>,
    /// Another tool's output, such as GHC's, in that tool's own words, if a
    /// tool said why.
    pub output: Option<String>,
}

impl Wire for Diagnostic {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(
            4 + usize::from(self.location.is_some())
                + usize::from(self.subject.is_some())
                + usize::from(self.output.is_some()),
            w,
        )?;
        wire::key(1, w)?;
        self.code.write(w)?;
        wire::key(2, w)?;
        self.severity.write(w)?;
        wire::key(3, w)?;
        self.what.write(w)?;
        wire::key(4, w)?;
        self.next.write(w)?;
        if let Some(value) = &self.location {
            wire::key(5, w)?;
            value.write(w)?;
        }
        if let Some(value) = &self.subject {
            wire::key(6, w)?;
            value.write(w)?;
        }
        if let Some(value) = &self.output {
            wire::key(7, w)?;
            value.write(w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            code: Option<Code>,
            severity: Option<Severity>,
            what: Option<String>,
            next: Option<String>,
            location: Option<Location>,
            subject: Option<String>,
            output: Option<String>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Diagnostic", |r, key| match key {
            1 => wire::set(&mut slots.code, <Code>::read(r)?, "Diagnostic", 1),
            2 => wire::set(&mut slots.severity, <Severity>::read(r)?, "Diagnostic", 2),
            3 => wire::set(&mut slots.what, <String>::read(r)?, "Diagnostic", 3),
            4 => wire::set(&mut slots.next, <String>::read(r)?, "Diagnostic", 4),
            5 => wire::set(&mut slots.location, <Location>::read(r)?, "Diagnostic", 5),
            6 => wire::set(&mut slots.subject, <String>::read(r)?, "Diagnostic", 6),
            7 => wire::set(&mut slots.output, <String>::read(r)?, "Diagnostic", 7),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            code: wire::required(slots.code, "Diagnostic", "code", 1)?,
            severity: wire::required(slots.severity, "Diagnostic", "severity", 2)?,
            what: wire::required(slots.what, "Diagnostic", "what", 3)?,
            next: wire::required(slots.next, "Diagnostic", "next", 4)?,
            location: slots.location,
            subject: slots.subject,
            output: slots.output,
        })
    }
}

impl wire::Message for Diagnostic {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A place in a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// The file's path, as the tool that read it names it.
    pub file: String,
    /// The line, from 1.
    pub line: u32,
}

impl Wire for Location {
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
        wire::entries(r, "Location", |r, key| match key {
            1 => wire::set(&mut slots.file, <String>::read(r)?, "Location", 1),
            2 => wire::set(&mut slots.line, <u32>::read(r)?, "Location", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            file: wire::required(slots.file, "Location", "file", 1)?,
            line: wire::required(slots.line, "Location", "line", 2)?,
        })
    }
}

impl wire::Message for Location {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A program the WM asked the compositor to start did not start. The
/// compositor starts no program for the WM yet: the spawn of #52 sends
/// this, and no compositor sends it before then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnFailed {
    /// The program, as the WM named it.
    pub program: String,
    /// Why it did not start, in the system's own words.
    pub error: String,
}

impl Wire for SpawnFailed {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.program.write(w)?;
        wire::key(2, w)?;
        self.error.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            program: Option<String>,
            error: Option<String>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "SpawnFailed", |r, key| match key {
            1 => wire::set(&mut slots.program, <String>::read(r)?, "SpawnFailed", 1),
            2 => wire::set(&mut slots.error, <String>::read(r)?, "SpawnFailed", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            program: wire::required(slots.program, "SpawnFailed", "program", 1)?,
            error: wire::required(slots.error, "SpawnFailed", "error", 2)?,
        })
    }
}

impl wire::Message for SpawnFailed {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}
