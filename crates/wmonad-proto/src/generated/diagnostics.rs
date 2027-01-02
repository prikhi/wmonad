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
    /// A step of the WM threw. The step guard raises it. When config code
    /// threw, its layout or choice is the subject, with the place the config
    /// made it as the location. When that code has stock code, the stock tall
    /// layout for a layout or the default config's choice of its kind, a
    /// layout's subject also gives its place and tag, and a choice's gives
    /// none. The throw then counts toward the fault budget of that layout on
    /// that tag, or of that choice, and the WM ran the step again with the
    /// stock code in the place of the code that threw. When that attempt threw
    /// in the config code of another layout or choice, the throw counts for
    /// that code too, and the WM ran the step again with that code replaced as
    /// well, once for each code that throws. Otherwise the WM dropped the step
    /// whole, with its effects and its records, and went on from the model
    /// before it. A throw that blames no config code, such as one in the stock
    /// code, names the step as its subject.
    StepThrew,
    /// The WM exited by itself while it was joined: no restart asked it to,
    /// and no stop of the compositor's ended it. The compositor raises it, and
    /// the supervisor counts it as a failure of the WM.
    WmExited,
    /// The compositor refused the WM's hello, because the two share no
    /// protocol major version. The compositor raises it, and the supervisor
    /// steps down to the next WM of its chain.
    HelloRefused,
    /// The WM failed before it joined: it did not spawn, it exited or closed
    /// its socket before or during its hello, its hello did not come by the
    /// deadline, or the compositor could not watch it once its hello came.
    /// The compositor raises it, and the supervisor counts it as a failure of
    /// the WM.
    WmDidNotStart,
    /// The compositor stopped the joined WM, because of what it saw in the
    /// WM's session: a message it could not read, a cycle the WM did not
    /// answer in time, or a connection that closed or failed while the WM
    /// still ran. The compositor raises it, and the supervisor counts the
    /// WM's end as a failure.
    WmEnded,
    /// A step of the WM ran past the config's step budget, so the WM stopped
    /// it. The step guard raises it. When the budget stopped the step in the
    /// config code of a layout or choice, that code is its subject, as for a
    /// throw of that code, above, and the place the config made it its
    /// location. The run past the budget counts for that code alone, apart
    /// from throws, when the code has stock code. Otherwise nothing counts,
    /// and the step is its subject when no config code ran. After the step's
    /// first run past the budget, the WM ran the step once more with the
    /// stock config: the stock tall layout in the place of each layout, and
    /// the default config's choice of each kind in the place of each choice.
    /// When that attempt ran past the budget too, the WM dropped the step
    /// whole, with its effects and its records, and went on from the model
    /// before it. That drop has a diagnostic of its own, with the step as its
    /// subject.
    StepOverBudget,
    /// The config code of one layout at its place on a tag, or of the choice
    /// of one kind, threw, or ran past the step budget, in as many steps as
    /// the config's fault budget allows within its window: throws and runs
    /// past the budget count apart. The WM quarantines that code: it no longer
    /// runs it, and runs the stock code in its place. A quarantine for
    /// throws lasts until the WM restarts, and one for runs past the budget
    /// also ends with the window. The step guard raises it once for each
    /// quarantine, with the place the config made the code as its location.
    /// Its subject names the kind of failure, the layout or choice, and where
    /// it runs: a layout's place and tag.
    FaultBudgetSpent,
    /// A log record's message or field threw when the WM forced it, so the
    /// record went out with a stand-in text in its place, and the step it
    /// belongs to kept its effects. The log guard raises it, with the
    /// record's place in the source as its location, if it has one.
    LogRecordThrew,
    /// A step of the config's build exited with a failure, such as GHC on
    /// an error in the config. At the session's start the last WM that
    /// built starts. On mod+q the old WM keeps running. The compositor
    /// raises it, with an excerpt of the build's output from its first GHC
    /// error, and the place of that error as its location when GHC named
    /// one. Its next step names the kept build log.
    BuildStepFailed,
    /// Every step of the config's build succeeded, but no WM binary is
    /// where the build should leave it, as when a build script writes it
    /// elsewhere. At the session's start the last WM that built starts. On
    /// mod+q the old WM keeps running. The compositor raises it.
    BuildLeftNoWm,
    /// The tool that the config's build route needs, such as ghc or stack, is
    /// not on PATH, so the build could not run. At the session's start the
    /// last WM that built starts. On mod+q the old WM keeps running. The
    /// compositor raises it.
    BuildToolMissing,
    /// The config's build could not write a folder it builds in, as when
    /// the disk is full. At the session's start the last WM that built
    /// starts. On mod+q the old WM keeps running. The compositor raises it.
    BuildCannotWrite,
    /// The front door's build on mod+q ended without a result line, as when
    /// it crashed. The old WM keeps running. The compositor raises it.
    BuildNoResult,
    /// The front door could not start for the build on mod+q, or the
    /// compositor could not watch it. The old WM keeps running. The
    /// compositor raises it.
    BuildDidNotStart,
    /// A log record's message or field ran past the config's step budget when
    /// the WM forced it, so the WM stopped forcing it and dropped the record
    /// whole, as the step guard drops a step. The step it belongs to kept its
    /// effects. The log guard raises it, with the record's place in the
    /// source as its location, if it has one.
    LogRecordOverBudget,
    /// A binding's key is a plain string that is no key, such as "M-Q-x". The
    /// WM's load raises it, with the string and what is wrong with it, and the
    /// place the config made the binding as its location. The config fails to
    /// load: the rebuild's check keeps the old WM, and a WM that starts with
    /// it exits after its first answer.
    KeyNotAKey,
    /// A binding's key is a plain string with a keysym name in angle brackets
    /// that xkbcommon does not have, such as "M-<Rteurn>". The WM's load
    /// raises it, as for a string that is no key, above, and the config fails
    /// to load the same way.
    KeyUnknownName,
    /// More than one binding has the same key once each is normalized. A
    /// keysym with a lower case form becomes that form with Shift, so "M-A"
    /// and "M-S-a" are one key. The WM's load raises it once for each such
    /// key, with the first binding's place as its location. A diagnostic has
    /// one location, so its text names the place of each later binding.
    /// The config fails to load as for a string that is no key, above.
    KeyBoundTwice,
    /// A binding's key is a chord the compositor keeps for itself: mod+q,
    /// mod+shift+q or ctrl+mod+Escape. The WM's load raises it once for each
    /// such key, with its first binding's place as its location. The config
    /// fails to load as for a string that is no key, above.
    KeyReserved,
    /// A value of the config threw when the WM's load forced it. Such a value
    /// is the config itself, its tags, its layouts and their names, or a
    /// binding's action, key, description or group. The WM's load raises it.
    /// Its subject is what threw, and its location is the binding's place when
    /// a binding threw. The config fails to load as for a string that is no
    /// key, above.
    ConfigValueThrew,
    /// The new WM's check of its config failed and gave no diagnostic the
    /// compositor could read. The check is its --check run, on mod+q or at the
    /// session's start. It ended without a report, as when it crashed, was
    /// killed or could not start. Or it wrote a report that does not read, or
    /// the lines of its diagnostics did not come whole. On mod+q the old WM
    /// keeps running. At the session's start the last WM that built starts.
    /// The compositor raises it, with what says which. Its next step names the
    /// kept build log, which holds the check's stdout and stderr. A check whose
    /// diagnostics read raises no code of its own: each of them enters the
    /// ring.
    BuildCheckFailed,
    /// A value of the config ran past the config's step budget when the WM's
    /// load forced it, so the load stopped it. It covers each value the code
    /// for a value that threw, above, names. The WM's load raises it, with the
    /// value as its subject and the binding's place as its location. A throw
    /// and a run past the budget count apart. The config fails to load as for
    /// a string that is no key, above.
    ConfigValueRanPast,
    /// The new WM's check of its config did not finish within the front door's
    /// time limit, so the front door stopped it. The check is its --check run,
    /// on mod+q or at the session's start. On mod+q the old WM keeps running.
    /// At the session's start the last WM that built starts. The compositor
    /// raises it, with a next step that names what to look for. That is a
    /// config value that never ends, or a main that waits before it calls
    /// wmonad. The next step also names the kept build log.
    BuildCheckTimedOut,
}

impl Code {
    /// The value's number in the schema, which the wire carries.
    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            Self::StepThrew => 0,
            Self::WmExited => 1,
            Self::HelloRefused => 2,
            Self::WmDidNotStart => 3,
            Self::WmEnded => 4,
            Self::StepOverBudget => 5,
            Self::FaultBudgetSpent => 6,
            Self::LogRecordThrew => 7,
            Self::BuildStepFailed => 8,
            Self::BuildLeftNoWm => 9,
            Self::BuildToolMissing => 10,
            Self::BuildCannotWrite => 11,
            Self::BuildNoResult => 12,
            Self::BuildDidNotStart => 13,
            Self::LogRecordOverBudget => 14,
            Self::KeyNotAKey => 15,
            Self::KeyUnknownName => 16,
            Self::KeyBoundTwice => 17,
            Self::KeyReserved => 18,
            Self::ConfigValueThrew => 19,
            Self::BuildCheckFailed => 20,
            Self::ConfigValueRanPast => 21,
            Self::BuildCheckTimedOut => 22,
        }
    }

    /// The minor version this value arrived in. Send it only to a peer
    /// whose agreed version has it, since a reader refuses a value its
    /// schema lacks.
    #[must_use]
    pub const fn since(self) -> u32 {
        match self {
            Self::StepThrew
            | Self::WmExited
            | Self::HelloRefused
            | Self::WmDidNotStart
            | Self::WmEnded => 5,
            Self::StepOverBudget | Self::FaultBudgetSpent | Self::LogRecordThrew => 6,
            Self::BuildStepFailed
            | Self::BuildLeftNoWm
            | Self::BuildToolMissing
            | Self::BuildCannotWrite
            | Self::BuildNoResult
            | Self::BuildDidNotStart
            | Self::LogRecordOverBudget => 7,
            Self::KeyNotAKey
            | Self::KeyUnknownName
            | Self::KeyBoundTwice
            | Self::KeyReserved
            | Self::ConfigValueThrew
            | Self::BuildCheckFailed
            | Self::ConfigValueRanPast
            | Self::BuildCheckTimedOut => 8,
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
            3 => Ok(Self::WmDidNotStart),
            4 => Ok(Self::WmEnded),
            5 => Ok(Self::StepOverBudget),
            6 => Ok(Self::FaultBudgetSpent),
            7 => Ok(Self::LogRecordThrew),
            8 => Ok(Self::BuildStepFailed),
            9 => Ok(Self::BuildLeftNoWm),
            10 => Ok(Self::BuildToolMissing),
            11 => Ok(Self::BuildCannotWrite),
            12 => Ok(Self::BuildNoResult),
            13 => Ok(Self::BuildDidNotStart),
            14 => Ok(Self::LogRecordOverBudget),
            15 => Ok(Self::KeyNotAKey),
            16 => Ok(Self::KeyUnknownName),
            17 => Ok(Self::KeyBoundTwice),
            18 => Ok(Self::KeyReserved),
            19 => Ok(Self::ConfigValueThrew),
            20 => Ok(Self::BuildCheckFailed),
            21 => Ok(Self::ConfigValueRanPast),
            22 => Ok(Self::BuildCheckTimedOut),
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

    /// The minor version this value arrived in. Send it only to a peer
    /// whose agreed version has it, since a reader refuses a value its
    /// schema lacks.
    #[must_use]
    pub const fn since(self) -> u32 {
        match self {
            Self::Error | Self::Warning => 5,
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
    pub location: Option<crate::generated::log::LogLocation>,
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
            location: Option<crate::generated::log::LogLocation>,
            subject: Option<String>,
            output: Option<String>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Diagnostic", |r, key| match key {
            1 => wire::set(&mut slots.code, <Code>::read(r)?, "Diagnostic", 1),
            2 => wire::set(&mut slots.severity, <Severity>::read(r)?, "Diagnostic", 2),
            3 => wire::set(&mut slots.what, <String>::read(r)?, "Diagnostic", 3),
            4 => wire::set(&mut slots.next, <String>::read(r)?, "Diagnostic", 4),
            5 => wire::set(
                &mut slots.location,
                <crate::generated::log::LogLocation>::read(r)?,
                "Diagnostic",
                5,
            ),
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
