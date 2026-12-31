//! The `session` family, generated from `protocol/wmonad/session/v1/session.proto`.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

use crate::wire::{self, DecodeError, EncodeError, Reader, Wire, Writer};

/// The most bytes a frame's body may hold under this protocol major, in
/// both directions (ADR 0034).
pub const FRAME_CAP: u32 = 16_777_216;

/// The most bytes the WM's saved state may hold under this protocol
/// major (docs/architecture.md section 4.4).
pub const STATE_CAP: u32 = 4_194_304;

/// The WM's first frame: the protocol versions it speaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    /// Each major version the WM speaks, at most once, in any order. It is
    /// never empty.
    pub versions: Vec<HelloVersion>,
    /// The WM library's version and commit, for logs, the mismatch notice and
    /// `wmonad doctor`. No code branches on it.
    pub build: Option<String>,
}

impl Wire for Hello {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(
            usize::from(!self.versions.is_empty()) + usize::from(self.build.is_some()),
            w,
        )?;
        if !self.versions.is_empty() {
            wire::key(1, w)?;
            wire::write_list(&self.versions, w)?;
        }
        if let Some(value) = &self.build {
            wire::key(2, w)?;
            value.write(w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            versions: Option<Vec<HelloVersion>>,
            build: Option<String>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Hello", |r, key| match key {
            1 => wire::set(&mut slots.versions, wire::read_list(r)?, "Hello", 1),
            2 => wire::set(&mut slots.build, <String>::read(r)?, "Hello", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            versions: slots.versions.unwrap_or_default(),
            build: slots.build,
        })
    }
}

impl wire::Message for Hello {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

impl wire::Framed for Hello {
    const FRAME_TYPE: u32 = 1;
}

/// The compositor's first frame when the two sides share a major version:
/// the version every later frame uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelloAck {
    /// The highest major version both sides speak.
    pub major: u32,
    /// The lower of the two sides' highest minor versions of it.
    pub minor: u32,
}

impl Wire for HelloAck {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.major.write(w)?;
        wire::key(2, w)?;
        self.minor.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            major: Option<u32>,
            minor: Option<u32>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "HelloAck", |r, key| match key {
            1 => wire::set(&mut slots.major, <u32>::read(r)?, "HelloAck", 1),
            2 => wire::set(&mut slots.minor, <u32>::read(r)?, "HelloAck", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            major: wire::required(slots.major, "HelloAck", "major", 1)?,
            minor: wire::required(slots.minor, "HelloAck", "minor", 2)?,
        })
    }
}

impl wire::Message for HelloAck {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

impl wire::Framed for HelloAck {
    const FRAME_TYPE: u32 = 2;
}

/// The compositor's first frame when the two sides share no major version.
/// The compositor closes the socket after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloRefused {
    /// Why, as text for logs.
    pub reason: String,
}

impl Wire for HelloRefused {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1, w)?;
        wire::key(1, w)?;
        self.reason.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            reason: Option<String>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "HelloRefused", |r, key| match key {
            1 => wire::set(&mut slots.reason, <String>::read(r)?, "HelloRefused", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            reason: wire::required(slots.reason, "HelloRefused", "reason", 1)?,
        })
    }
}

impl wire::Message for HelloRefused {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

impl wire::Framed for HelloRefused {
    const FRAME_TYPE: u32 = 3;
}

/// What the session is, sent in the same write as the `HelloAck`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionStart {
    /// The seed of the WM's random streams, so a replay makes the same
    /// choices.
    pub rng_seed: u64,
    /// How many WMs the compositor started before this one in the session,
    /// from 0.
    pub spawn: u32,
    /// What this session has.
    pub facts: SessionStartFacts,
    /// The wall clock against the monotonic clock, so the WM reads the time of
    /// day from a cycle's `now` and never from a clock of its own.
    pub clock: Clock,
}

impl Wire for SessionStart {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(4, w)?;
        wire::key(1, w)?;
        self.rng_seed.write(w)?;
        wire::key(2, w)?;
        self.spawn.write(w)?;
        wire::key(3, w)?;
        self.facts.write(w)?;
        wire::key(4, w)?;
        self.clock.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            rng_seed: Option<u64>,
            spawn: Option<u32>,
            facts: Option<SessionStartFacts>,
            clock: Option<Clock>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "SessionStart", |r, key| match key {
            1 => wire::set(&mut slots.rng_seed, <u64>::read(r)?, "SessionStart", 1),
            2 => wire::set(&mut slots.spawn, <u32>::read(r)?, "SessionStart", 2),
            3 => wire::set(
                &mut slots.facts,
                <SessionStartFacts>::read(r)?,
                "SessionStart",
                3,
            ),
            4 => wire::set(&mut slots.clock, <Clock>::read(r)?, "SessionStart", 4),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            rng_seed: wire::required(slots.rng_seed, "SessionStart", "rng_seed", 1)?,
            spawn: wire::required(slots.spawn, "SessionStart", "spawn", 2)?,
            facts: wire::required(slots.facts, "SessionStart", "facts", 3)?,
            clock: wire::required(slots.clock, "SessionStart", "clock", 4)?,
        })
    }
}

impl wire::Message for SessionStart {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

impl wire::Framed for SessionStart {
    const FRAME_TYPE: u32 = 4;
}

/// One instant on both of the compositor's clocks. The WM reads the time of
/// day as `unix + (now - monotonic)` for a cycle's `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// The monotonic clock, in milliseconds, as a cycle's `now` reads it.
    pub monotonic: u64,
    /// The wall clock at the same instant, in milliseconds since
    /// 1970-01-01 00:00 UTC.
    pub unix: i64,
}

impl Wire for Clock {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.monotonic.write(w)?;
        wire::key(2, w)?;
        self.unix.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            monotonic: Option<u64>,
            unix: Option<i64>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Clock", |r, key| match key {
            1 => wire::set(&mut slots.monotonic, <u64>::read(r)?, "Clock", 1),
            2 => wire::set(&mut slots.unix, <i64>::read(r)?, "Clock", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            monotonic: wire::required(slots.monotonic, "Clock", "monotonic", 1)?,
            unix: wire::required(slots.unix, "Clock", "unix", 2)?,
        })
    }
}

impl wire::Message for Clock {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A fresh clock record, sent when the last one went stale.
///
/// The monotonic clock does not count a suspend, and the wall clock can be
/// set. This record replaces the one from `SessionStart` or from the last
/// `ClockChanged`, and the WM reads the time of day from it from this cycle
/// on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockChanged {
    /// The fresh record.
    pub clock: Clock,
}

impl Wire for ClockChanged {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1, w)?;
        wire::key(1, w)?;
        self.clock.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            clock: Option<Clock>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "ClockChanged", |r, key| match key {
            1 => wire::set(&mut slots.clock, <Clock>::read(r)?, "ClockChanged", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            clock: wire::required(slots.clock, "ClockChanged", "clock", 1)?,
        })
    }
}

impl wire::Message for ClockChanged {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// One manage cycle's events, from the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManageStart {
    /// The cycle's number. Its `ManageFinish` carries the same one.
    pub seq: u64,
    /// The compositor's monotonic clock when the cycle starts, in
    /// milliseconds.
    pub now: u64,
    /// Every event since the last cycle, in the order they happened.
    pub events: Vec<Event>,
    /// The state the last WM saved, in the first cycle of a WM that joins
    /// after one saved some: opaque bytes the compositor kept for it
    /// (docs/architecture.md section 4.4). The WM reads it after the cycle's
    /// events. Absent in every later cycle.
    pub saved_state: Option<Vec<u8>>,
    /// Where the pointer is when the cycle starts.
    pub pointer: Option<crate::generated::input::Point>,
}

impl Wire for ManageStart {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(
            2 + usize::from(!self.events.is_empty())
                + usize::from(self.saved_state.is_some())
                + usize::from(self.pointer.is_some()),
            w,
        )?;
        wire::key(1, w)?;
        self.seq.write(w)?;
        wire::key(2, w)?;
        self.now.write(w)?;
        if !self.events.is_empty() {
            wire::key(3, w)?;
            wire::write_list(&self.events, w)?;
        }
        if let Some(value) = &self.saved_state {
            wire::key(4, w)?;
            value.write(w)?;
        }
        if let Some(value) = &self.pointer {
            wire::key(5, w)?;
            value.write(w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            seq: Option<u64>,
            now: Option<u64>,
            events: Option<Vec<Event>>,
            saved_state: Option<Vec<u8>>,
            pointer: Option<crate::generated::input::Point>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "ManageStart", |r, key| match key {
            1 => wire::set(&mut slots.seq, <u64>::read(r)?, "ManageStart", 1),
            2 => wire::set(&mut slots.now, <u64>::read(r)?, "ManageStart", 2),
            3 => wire::set(&mut slots.events, wire::read_list(r)?, "ManageStart", 3),
            4 => wire::set(
                &mut slots.saved_state,
                <Vec<u8>>::read(r)?,
                "ManageStart",
                4,
            ),
            5 => wire::set(
                &mut slots.pointer,
                <crate::generated::input::Point>::read(r)?,
                "ManageStart",
                5,
            ),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            seq: wire::required(slots.seq, "ManageStart", "seq", 1)?,
            now: wire::required(slots.now, "ManageStart", "now", 2)?,
            events: slots.events.unwrap_or_default(),
            saved_state: slots.saved_state,
            pointer: slots.pointer,
        })
    }
}

impl wire::Message for ManageStart {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

impl wire::Framed for ManageStart {
    const FRAME_TYPE: u32 = 5;
}

/// One event of a manage cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// An output was connected, or changed its rectangle.
    OutputConnected(crate::generated::outputs::Connected),
    /// A window opened.
    WindowOpened(crate::generated::windows::Opened),
    /// A window closed.
    WindowClosed(crate::generated::windows::Closed),
    /// The clock record went stale.
    ClockChanged(ClockChanged),
    /// A window's title or app id changed.
    WindowChanged(crate::generated::windows::Changed),
    /// The user moved the pointer into a window.
    PointerEntered(crate::generated::input::Entered),
    /// The user pressed a pointer button on a window.
    PointerClicked(crate::generated::input::Clicked),
    /// The user moved the pointer onto a part of an output where no window
    /// is.
    PointerEnteredOutput(crate::generated::input::OutputEntered),
    /// The user pressed a pointer button on a part of an output where no
    /// window is.
    PointerClickedOutput(crate::generated::input::OutputClicked),
    /// A program the WM asked to start did not start. No compositor sends
    /// it before the spawn of #52.
    SpawnFailed(crate::generated::diagnostics::SpawnFailed),
}

impl Event {
    /// The minor version this variant arrived in. Send it only to a peer
    /// whose agreed version has it, since a reader refuses a variant its
    /// schema lacks.
    #[must_use]
    pub const fn since(&self) -> u32 {
        match self {
            Self::OutputConnected(_)
            | Self::WindowOpened(_)
            | Self::WindowClosed(_)
            | Self::ClockChanged(_) => 0,
            Self::WindowChanged(_) => 1,
            Self::PointerEntered(_) | Self::PointerClicked(_) => 3,
            Self::PointerEnteredOutput(_) | Self::PointerClickedOutput(_) => 4,
            Self::SpawnFailed(_) => 5,
        }
    }
}

impl Wire for Event {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        match self {
            Self::OutputConnected(value) => {
                wire::map_header(1, w)?;
                wire::key(1, w)?;
                value.write(w)
            }
            Self::WindowOpened(value) => {
                wire::map_header(1, w)?;
                wire::key(2, w)?;
                value.write(w)
            }
            Self::WindowClosed(value) => {
                wire::map_header(1, w)?;
                wire::key(3, w)?;
                value.write(w)
            }
            Self::ClockChanged(value) => {
                wire::map_header(1, w)?;
                wire::key(4, w)?;
                value.write(w)
            }
            Self::WindowChanged(value) => {
                wire::map_header(1, w)?;
                wire::key(5, w)?;
                value.write(w)
            }
            Self::PointerEntered(value) => {
                wire::map_header(1, w)?;
                wire::key(6, w)?;
                value.write(w)
            }
            Self::PointerClicked(value) => {
                wire::map_header(1, w)?;
                wire::key(7, w)?;
                value.write(w)
            }
            Self::PointerEnteredOutput(value) => {
                wire::map_header(1, w)?;
                wire::key(8, w)?;
                value.write(w)
            }
            Self::PointerClickedOutput(value) => {
                wire::map_header(1, w)?;
                wire::key(9, w)?;
                value.write(w)
            }
            Self::SpawnFailed(value) => {
                wire::map_header(1, w)?;
                wire::key(10, w)?;
                value.write(w)
            }
        }
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (key, end) = wire::union_start(r, "Event")?;
        let value = match key {
            1 => Self::OutputConnected(<crate::generated::outputs::Connected>::read(r)?),
            2 => Self::WindowOpened(<crate::generated::windows::Opened>::read(r)?),
            3 => Self::WindowClosed(<crate::generated::windows::Closed>::read(r)?),
            4 => Self::ClockChanged(<ClockChanged>::read(r)?),
            5 => Self::WindowChanged(<crate::generated::windows::Changed>::read(r)?),
            6 => Self::PointerEntered(<crate::generated::input::Entered>::read(r)?),
            7 => Self::PointerClicked(<crate::generated::input::Clicked>::read(r)?),
            8 => Self::PointerEnteredOutput(<crate::generated::input::OutputEntered>::read(r)?),
            9 => Self::PointerClickedOutput(<crate::generated::input::OutputClicked>::read(r)?),
            10 => Self::SpawnFailed(<crate::generated::diagnostics::SpawnFailed>::read(r)?),
            key => {
                return Err(DecodeError::UnknownVariant {
                    message: "Event",
                    key,
                });
            }
        };
        wire::union_end(r, end, "Event")?;
        Ok(value)
    }
}

impl wire::Message for Event {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// One manage cycle's commands, from the WM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManageFinish {
    /// The number of the `ManageStart` this answers.
    pub seq: u64,
    /// Every command, applied together in one frame.
    pub commands: Vec<Command>,
    /// The WM's state after the cycle, for the next WM to read, when it
    /// differs from the state it last sent: opaque bytes the compositor keeps
    /// and never reads, at most the state cap.
    pub saved_state: Option<Vec<u8>>,
}

impl Wire for ManageFinish {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(
            1 + usize::from(!self.commands.is_empty()) + usize::from(self.saved_state.is_some()),
            w,
        )?;
        wire::key(1, w)?;
        self.seq.write(w)?;
        if !self.commands.is_empty() {
            wire::key(2, w)?;
            wire::write_list(&self.commands, w)?;
        }
        if let Some(value) = &self.saved_state {
            wire::key(3, w)?;
            value.write(w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            seq: Option<u64>,
            commands: Option<Vec<Command>>,
            saved_state: Option<Vec<u8>>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "ManageFinish", |r, key| match key {
            1 => wire::set(&mut slots.seq, <u64>::read(r)?, "ManageFinish", 1),
            2 => wire::set(&mut slots.commands, wire::read_list(r)?, "ManageFinish", 2),
            3 => wire::set(
                &mut slots.saved_state,
                <Vec<u8>>::read(r)?,
                "ManageFinish",
                3,
            ),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            seq: wire::required(slots.seq, "ManageFinish", "seq", 1)?,
            commands: slots.commands.unwrap_or_default(),
            saved_state: slots.saved_state,
        })
    }
}

impl wire::Message for ManageFinish {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

impl wire::Framed for ManageFinish {
    const FRAME_TYPE: u32 = 6;
}

/// One command of a manage cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Place a window in a rectangle.
    SetGeometry(crate::generated::windows::SetGeometry),
    /// Draw a window's border, or draw none.
    SetBorder(crate::generated::windows::SetBorder),
    /// Put a window above the other windows of its output.
    Raise(crate::generated::windows::Raise),
    /// Give the keyboard to a window, or to no window.
    Focus(crate::generated::input::Focus),
    /// Move the pointer.
    WarpPointer(crate::generated::input::WarpPointer),
    /// Tell the user what went wrong in the WM and what to do next. The
    /// compositor keeps it in its diagnostic ring.
    /// Boxed, as it is large and rare, so it does not grow every command.
    Diagnostic(Box<crate::generated::diagnostics::Diagnostic>),
}

impl Command {
    /// The minor version this variant arrived in. Send it only to a peer
    /// whose agreed version has it, since a reader refuses a variant its
    /// schema lacks.
    #[must_use]
    pub const fn since(&self) -> u32 {
        match self {
            Self::SetGeometry(_) | Self::SetBorder(_) | Self::Raise(_) => 0,
            Self::Focus(_) | Self::WarpPointer(_) => 3,
            Self::Diagnostic(_) => 5,
        }
    }
}

impl Wire for Command {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        match self {
            Self::SetGeometry(value) => {
                wire::map_header(1, w)?;
                wire::key(1, w)?;
                value.write(w)
            }
            Self::SetBorder(value) => {
                wire::map_header(1, w)?;
                wire::key(2, w)?;
                value.write(w)
            }
            Self::Raise(value) => {
                wire::map_header(1, w)?;
                wire::key(3, w)?;
                value.write(w)
            }
            Self::Focus(value) => {
                wire::map_header(1, w)?;
                wire::key(4, w)?;
                value.write(w)
            }
            Self::WarpPointer(value) => {
                wire::map_header(1, w)?;
                wire::key(5, w)?;
                value.write(w)
            }
            Self::Diagnostic(value) => {
                wire::map_header(1, w)?;
                wire::key(6, w)?;
                value.write(w)
            }
        }
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (key, end) = wire::union_start(r, "Command")?;
        let value = match key {
            1 => Self::SetGeometry(<crate::generated::windows::SetGeometry>::read(r)?),
            2 => Self::SetBorder(<crate::generated::windows::SetBorder>::read(r)?),
            3 => Self::Raise(<crate::generated::windows::Raise>::read(r)?),
            4 => Self::Focus(<crate::generated::input::Focus>::read(r)?),
            5 => Self::WarpPointer(<crate::generated::input::WarpPointer>::read(r)?),
            6 => Self::Diagnostic(Box::new(<crate::generated::diagnostics::Diagnostic>::read(
                r,
            )?)),
            key => {
                return Err(DecodeError::UnknownVariant {
                    message: "Command",
                    key,
                });
            }
        };
        wire::union_end(r, end, "Command")?;
        Ok(value)
    }
}

impl wire::Message for Command {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// One major version and the highest minor of it the WM speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelloVersion {
    /// The major version.
    pub major: u32,
    /// The highest minor version of it.
    pub max_minor: u32,
}

impl Wire for HelloVersion {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.major.write(w)?;
        wire::key(2, w)?;
        self.max_minor.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            major: Option<u32>,
            max_minor: Option<u32>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Hello.Version", |r, key| match key {
            1 => wire::set(&mut slots.major, <u32>::read(r)?, "Hello.Version", 1),
            2 => wire::set(&mut slots.max_minor, <u32>::read(r)?, "Hello.Version", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            major: wire::required(slots.major, "Hello.Version", "major", 1)?,
            max_minor: wire::required(slots.max_minor, "Hello.Version", "max_minor", 2)?,
        })
    }
}

impl wire::Message for HelloVersion {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// What this session has, each a typed fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionStartFacts {
    /// Whether the compositor runs in a window on another session.
    pub nested: bool,
    /// Whether `XWayland` runs, so X11 windows can open.
    pub xwayland: bool,
}

impl Wire for SessionStartFacts {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.nested.write(w)?;
        wire::key(2, w)?;
        self.xwayland.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            nested: Option<bool>,
            xwayland: Option<bool>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "SessionStart.Facts", |r, key| match key {
            1 => wire::set(&mut slots.nested, <bool>::read(r)?, "SessionStart.Facts", 1),
            2 => wire::set(
                &mut slots.xwayland,
                <bool>::read(r)?,
                "SessionStart.Facts",
                2,
            ),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            nested: wire::required(slots.nested, "SessionStart.Facts", "nested", 1)?,
            xwayland: wire::required(slots.xwayland, "SessionStart.Facts", "xwayland", 2)?,
        })
    }
}

impl wire::Message for SessionStartFacts {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}
