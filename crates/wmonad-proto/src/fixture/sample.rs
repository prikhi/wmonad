//! The `sample` family, generated from `crates/wmonad-proto/fixture/wmonad/sample/v1/sample.proto`.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

use std::collections::BTreeMap;

use crate::wire::{self, DecodeError, EncodeError, Reader, Wire, Writer};

/// The most bytes a frame's body may hold under this protocol major, in
/// both directions (ADR 0034).
pub(crate) const FRAME_CAP: u32 = 1_048_576;

/// The most bytes the WM's saved state may hold under this protocol
/// major (docs/architecture.md section 4.4).
pub(crate) const STATE_CAP: u32 = 262_144;

/// What kind of window a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// The kind is not known.
    Unspecified,
    /// An ordinary window.
    Normal,
    /// A dialog, which arrived in minor 1.
    Dialog,
}

impl Kind {
    /// The value's number in the schema, which the wire carries.
    #[must_use]
    pub(crate) const fn number(self) -> u32 {
        match self {
            Self::Unspecified => 0,
            Self::Normal => 1,
            Self::Dialog => 3,
        }
    }

    /// The minor version this value arrived in. Send it only to a peer
    /// whose agreed version has it, since a reader refuses a value its
    /// schema lacks.
    #[must_use]
    pub(crate) const fn since(self) -> u32 {
        match self {
            Self::Unspecified | Self::Normal => 0,
            Self::Dialog => 1,
        }
    }
}

impl Wire for Kind {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.number().write(w)
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        match u32::read(r)? {
            0 => Ok(Self::Unspecified),
            1 => Ok(Self::Normal),
            3 => Ok(Self::Dialog),
            value => Err(DecodeError::UnknownValue {
                enumeration: "Kind",
                value,
            }),
        }
    }
}

/// A record with every scalar and every shape.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Everything {
    /// A flag.
    pub(crate) flag: bool,
    /// A small count.
    pub(crate) small: u32,
    /// A large count.
    pub(crate) large: u64,
    /// A small signed number.
    pub(crate) signed_small: i32,
    /// A large signed number.
    pub(crate) signed_large: i64,
    /// A single-precision number.
    pub(crate) single: f32,
    /// A double-precision number.
    pub(crate) double: f64,
    /// Some text.
    pub(crate) text: String,
    /// Some bytes.
    pub(crate) blob: Vec<u8>,
    /// A kind.
    pub(crate) kind: Kind,
    /// A nested record.
    pub(crate) inner: EverythingInner,
    /// A record from another family.
    pub(crate) point: crate::fixture::other::Point,
    /// Text that may be missing, which arrived in minor 1.
    pub(crate) note: Option<String>,
    /// A list of numbers.
    pub(crate) numbers: Vec<u32>,
    /// A list of records.
    pub(crate) inners: Vec<EverythingInner>,
    /// Marks by name.
    pub(crate) marks: BTreeMap<String, u64>,
    /// A choice.
    pub(crate) choice: Choice,
    /// A field named with a Rust keyword.
    pub(crate) r#type: u32,
}

impl Wire for Everything {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(
            14 + usize::from(self.note.is_some())
                + usize::from(!self.numbers.is_empty())
                + usize::from(!self.inners.is_empty())
                + usize::from(!self.marks.is_empty()),
            w,
        )?;
        wire::key(1, w)?;
        self.flag.write(w)?;
        wire::key(2, w)?;
        self.small.write(w)?;
        wire::key(3, w)?;
        self.large.write(w)?;
        wire::key(4, w)?;
        self.signed_small.write(w)?;
        wire::key(5, w)?;
        self.signed_large.write(w)?;
        wire::key(6, w)?;
        self.single.write(w)?;
        wire::key(7, w)?;
        self.double.write(w)?;
        wire::key(8, w)?;
        self.text.write(w)?;
        wire::key(9, w)?;
        self.blob.write(w)?;
        wire::key(10, w)?;
        self.kind.write(w)?;
        wire::key(11, w)?;
        self.inner.write(w)?;
        wire::key(12, w)?;
        self.point.write(w)?;
        if let Some(value) = &self.note {
            wire::key(13, w)?;
            value.write(w)?;
        }
        if !self.numbers.is_empty() {
            wire::key(14, w)?;
            wire::write_list(&self.numbers, w)?;
        }
        if !self.inners.is_empty() {
            wire::key(15, w)?;
            wire::write_list(&self.inners, w)?;
        }
        if !self.marks.is_empty() {
            wire::key(16, w)?;
            wire::write_map(&self.marks, w)?;
        }
        wire::key(17, w)?;
        self.choice.write(w)?;
        wire::key(18, w)?;
        self.r#type.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            flag: Option<bool>,
            small: Option<u32>,
            large: Option<u64>,
            signed_small: Option<i32>,
            signed_large: Option<i64>,
            single: Option<f32>,
            double: Option<f64>,
            text: Option<String>,
            blob: Option<Vec<u8>>,
            kind: Option<Kind>,
            inner: Option<EverythingInner>,
            point: Option<crate::fixture::other::Point>,
            note: Option<String>,
            numbers: Option<Vec<u32>>,
            inners: Option<Vec<EverythingInner>>,
            marks: Option<BTreeMap<String, u64>>,
            choice: Option<Choice>,
            r#type: Option<u32>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Everything", |r, key| match key {
            1 => wire::set(&mut slots.flag, <bool>::read(r)?, "Everything", 1),
            2 => wire::set(&mut slots.small, <u32>::read(r)?, "Everything", 2),
            3 => wire::set(&mut slots.large, <u64>::read(r)?, "Everything", 3),
            4 => wire::set(&mut slots.signed_small, <i32>::read(r)?, "Everything", 4),
            5 => wire::set(&mut slots.signed_large, <i64>::read(r)?, "Everything", 5),
            6 => wire::set(&mut slots.single, <f32>::read(r)?, "Everything", 6),
            7 => wire::set(&mut slots.double, <f64>::read(r)?, "Everything", 7),
            8 => wire::set(&mut slots.text, <String>::read(r)?, "Everything", 8),
            9 => wire::set(&mut slots.blob, <Vec<u8>>::read(r)?, "Everything", 9),
            10 => wire::set(&mut slots.kind, <Kind>::read(r)?, "Everything", 10),
            11 => wire::set(
                &mut slots.inner,
                <EverythingInner>::read(r)?,
                "Everything",
                11,
            ),
            12 => wire::set(
                &mut slots.point,
                <crate::fixture::other::Point>::read(r)?,
                "Everything",
                12,
            ),
            13 => wire::set(&mut slots.note, <String>::read(r)?, "Everything", 13),
            14 => wire::set(&mut slots.numbers, wire::read_list(r)?, "Everything", 14),
            15 => wire::set(&mut slots.inners, wire::read_list(r)?, "Everything", 15),
            16 => wire::set(&mut slots.marks, wire::read_map(r)?, "Everything", 16),
            17 => wire::set(&mut slots.choice, <Choice>::read(r)?, "Everything", 17),
            18 => wire::set(&mut slots.r#type, <u32>::read(r)?, "Everything", 18),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            flag: wire::required(slots.flag, "Everything", "flag", 1)?,
            small: wire::required(slots.small, "Everything", "small", 2)?,
            large: wire::required(slots.large, "Everything", "large", 3)?,
            signed_small: wire::required(slots.signed_small, "Everything", "signed_small", 4)?,
            signed_large: wire::required(slots.signed_large, "Everything", "signed_large", 5)?,
            single: wire::required(slots.single, "Everything", "single", 6)?,
            double: wire::required(slots.double, "Everything", "double", 7)?,
            text: wire::required(slots.text, "Everything", "text", 8)?,
            blob: wire::required(slots.blob, "Everything", "blob", 9)?,
            kind: wire::required(slots.kind, "Everything", "kind", 10)?,
            inner: wire::required(slots.inner, "Everything", "inner", 11)?,
            point: wire::required(slots.point, "Everything", "point", 12)?,
            note: slots.note,
            numbers: slots.numbers.unwrap_or_default(),
            inners: slots.inners.unwrap_or_default(),
            marks: slots.marks.unwrap_or_default(),
            choice: wire::required(slots.choice, "Everything", "choice", 17)?,
            r#type: wire::required(slots.r#type, "Everything", "type", 18)?,
        })
    }
}

impl wire::Message for Everything {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

impl wire::Framed for Everything {
    const FRAME_TYPE: u32 = 4;
}

/// One of several things, a oneof alone in its message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Choice {
    /// A number.
    Number(u32),
    /// A nested record, which the Rust codec holds in a box.
    Inner(Box<EverythingInner>),
    /// A point from another family.
    Point(crate::fixture::other::Point),
    /// A word, from the newer minor.
    Word(String),
}

impl Choice {
    /// The minor version this variant arrived in. Send it only to a peer
    /// whose agreed version has it, since a reader refuses a variant its
    /// schema lacks.
    #[must_use]
    pub(crate) const fn since(&self) -> u32 {
        match self {
            Self::Number(_) | Self::Inner(_) | Self::Point(_) => 0,
            Self::Word(_) => 1,
        }
    }
}

impl Wire for Choice {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        match self {
            Self::Number(value) => {
                wire::map_header(1, w)?;
                wire::key(1, w)?;
                value.write(w)
            }
            Self::Inner(value) => {
                wire::map_header(1, w)?;
                wire::key(2, w)?;
                value.write(w)
            }
            Self::Point(value) => {
                wire::map_header(1, w)?;
                wire::key(3, w)?;
                value.write(w)
            }
            Self::Word(value) => {
                wire::map_header(1, w)?;
                wire::key(4, w)?;
                value.write(w)
            }
        }
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let (key, end) = wire::union_start(r, "Choice")?;
        let value = match key {
            1 => Self::Number(<u32>::read(r)?),
            2 => Self::Inner(Box::new(<EverythingInner>::read(r)?)),
            3 => Self::Point(<crate::fixture::other::Point>::read(r)?),
            4 => Self::Word(<String>::read(r)?),
            key => {
                return Err(DecodeError::UnknownVariant {
                    message: "Choice",
                    key,
                });
            }
        };
        wire::union_end(r, end, "Choice")?;
        Ok(value)
    }
}

impl wire::Message for Choice {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A record without floats, so it derives `Eq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Exact {
    /// A count.
    pub(crate) count: u32,
}

impl Wire for Exact {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1, w)?;
        wire::key(1, w)?;
        self.count.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            count: Option<u32>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Exact", |r, key| match key {
            1 => wire::set(&mut slots.count, <u32>::read(r)?, "Exact", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            count: wire::required(slots.count, "Exact", "count", 1)?,
        })
    }
}

impl wire::Message for Exact {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A record that holds another record twice, once optional, so it derives
/// `Copy` as that record does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Corners {
    /// The first corner.
    pub(crate) first: Exact,
    /// The second corner, when there is one.
    pub(crate) second: Option<Exact>,
}

impl Wire for Corners {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1 + usize::from(self.second.is_some()), w)?;
        wire::key(1, w)?;
        self.first.write(w)?;
        if let Some(value) = &self.second {
            wire::key(2, w)?;
            value.write(w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            first: Option<Exact>,
            second: Option<Exact>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Corners", |r, key| match key {
            1 => wire::set(&mut slots.first, <Exact>::read(r)?, "Corners", 1),
            2 => wire::set(&mut slots.second, <Exact>::read(r)?, "Corners", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            first: wire::required(slots.first, "Corners", "first", 1)?,
            second: slots.second,
        })
    }
}

impl wire::Message for Corners {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A map of floats, so it cannot derive `Eq`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scores {
    /// Scores by name.
    pub(crate) scores: BTreeMap<String, f64>,
}

impl Wire for Scores {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(usize::from(!self.scores.is_empty()), w)?;
        if !self.scores.is_empty() {
            wire::key(1, w)?;
            wire::write_map(&self.scores, w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            scores: Option<BTreeMap<String, f64>>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Scores", |r, key| match key {
            1 => wire::set(&mut slots.scores, wire::read_map(r)?, "Scores", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            scores: slots.scores.unwrap_or_default(),
        })
    }
}

impl wire::Message for Scores {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A record that holds an enum of another family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shaded {
    /// The shade.
    pub(crate) shade: crate::fixture::other::SparseShade,
}

impl Wire for Shaded {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1, w)?;
        wire::key(1, w)?;
        self.shade.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            shade: Option<crate::fixture::other::SparseShade>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Shaded", |r, key| match key {
            1 => wire::set(
                &mut slots.shade,
                <crate::fixture::other::SparseShade>::read(r)?,
                "Shaded",
                1,
            ),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            shade: wire::required(slots.shade, "Shaded", "shade", 1)?,
        })
    }
}

impl wire::Message for Shaded {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A record that holds itself through a list and a map, so its strategy and
/// generator must stop at a depth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tree {
    /// The node's label.
    pub(crate) label: String,
    /// The nodes below it.
    pub(crate) children: Vec<Self>,
    /// Nodes below it, by name.
    pub(crate) named: BTreeMap<String, Self>,
}

impl Wire for Tree {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(
            1 + usize::from(!self.children.is_empty()) + usize::from(!self.named.is_empty()),
            w,
        )?;
        wire::key(1, w)?;
        self.label.write(w)?;
        if !self.children.is_empty() {
            wire::key(2, w)?;
            wire::write_list(&self.children, w)?;
        }
        if !self.named.is_empty() {
            wire::key(3, w)?;
            wire::write_map(&self.named, w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            label: Option<String>,
            children: Option<Vec<Tree>>,
            named: Option<BTreeMap<String, Tree>>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Tree", |r, key| match key {
            1 => wire::set(&mut slots.label, <String>::read(r)?, "Tree", 1),
            2 => wire::set(&mut slots.children, wire::read_list(r)?, "Tree", 2),
            3 => wire::set(&mut slots.named, wire::read_map(r)?, "Tree", 3),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            label: wire::required(slots.label, "Tree", "label", 1)?,
            children: slots.children.unwrap_or_default(),
            named: slots.named.unwrap_or_default(),
        })
    }
}

impl wire::Message for Tree {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A record inside another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EverythingInner {
    /// Its name.
    pub(crate) name: String,
}

impl Wire for EverythingInner {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1, w)?;
        wire::key(1, w)?;
        self.name.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            name: Option<String>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Everything.Inner", |r, key| match key {
            1 => wire::set(&mut slots.name, <String>::read(r)?, "Everything.Inner", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            name: wire::required(slots.name, "Everything.Inner", "name", 1)?,
        })
    }
}

impl wire::Message for EverythingInner {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}
