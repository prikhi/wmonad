//! The `other` family, generated from `crates/wmonad-proto/fixture/wmonad/other/v1/other.proto`.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

use crate::wire::{self, DecodeError, EncodeError, Reader, Wire, Writer};

/// A shade of a record, an enum inside a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SparseShade {
    /// No shade is known.
    Unspecified,
    /// A dark shade.
    Dark,
}

impl SparseShade {
    /// The value's number in the schema, which the wire carries.
    #[must_use]
    pub(crate) const fn number(self) -> u32 {
        match self {
            Self::Unspecified => 0,
            Self::Dark => 1,
        }
    }

    /// The minor version this value arrived in. Send it only to a peer
    /// whose agreed version has it, since a reader refuses a value its
    /// schema lacks.
    #[must_use]
    pub(crate) const fn since(self) -> u32 {
        match self {
            Self::Unspecified | Self::Dark => 0,
        }
    }
}

impl Wire for SparseShade {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.number().write(w)
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        match u32::read(r)? {
            0 => Ok(Self::Unspecified),
            1 => Ok(Self::Dark),
            value => Err(DecodeError::UnknownValue {
                enumeration: "Sparse.Shade",
                value,
            }),
        }
    }
}

/// A point, from another family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Point {
    /// Across.
    pub(crate) x: i32,
    /// Down.
    pub(crate) y: i32,
}

impl Wire for Point {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.x.write(w)?;
        wire::key(2, w)?;
        self.y.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            x: Option<i32>,
            y: Option<i32>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Point", |r, key| match key {
            1 => wire::set(&mut slots.x, <i32>::read(r)?, "Point", 1),
            2 => wire::set(&mut slots.y, <i32>::read(r)?, "Point", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            x: wire::required(slots.x, "Point", "x", 1)?,
            y: wire::required(slots.y, "Point", "y", 2)?,
        })
    }
}

impl wire::Message for Point {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A record with no fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Empty;

impl Wire for Empty {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(0, w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        wire::entries(r, "Empty", |r, _| wire::skip(r))?;
        Ok(Self)
    }
}

impl wire::Message for Empty {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A record whose fields may all be left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sparse {
    /// A shade, which may be missing.
    pub(crate) shade: Option<SparseShade>,
    /// Some bytes, which may be missing; named with a Haskell keyword.
    pub(crate) data: Option<Vec<u8>>,
    /// Some tags.
    pub(crate) tags: Vec<String>,
    /// A count under a key of two bytes.
    pub(crate) far: Option<u32>,
}

impl Wire for Sparse {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(
            usize::from(self.shade.is_some())
                + usize::from(self.data.is_some())
                + usize::from(!self.tags.is_empty())
                + usize::from(self.far.is_some()),
            w,
        )?;
        if let Some(value) = &self.shade {
            wire::key(1, w)?;
            value.write(w)?;
        }
        if let Some(value) = &self.data {
            wire::key(2, w)?;
            value.write(w)?;
        }
        if !self.tags.is_empty() {
            wire::key(3, w)?;
            wire::write_list(&self.tags, w)?;
        }
        if let Some(value) = &self.far {
            wire::key(24, w)?;
            value.write(w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            shade: Option<SparseShade>,
            data: Option<Vec<u8>>,
            tags: Option<Vec<String>>,
            far: Option<u32>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Sparse", |r, key| match key {
            1 => wire::set(&mut slots.shade, <SparseShade>::read(r)?, "Sparse", 1),
            2 => wire::set(&mut slots.data, <Vec<u8>>::read(r)?, "Sparse", 2),
            3 => wire::set(&mut slots.tags, wire::read_list(r)?, "Sparse", 3),
            24 => wire::set(&mut slots.far, <u32>::read(r)?, "Sparse", 24),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            shade: slots.shade,
            data: slots.data,
            tags: slots.tags.unwrap_or_default(),
            far: slots.far,
        })
    }
}

impl wire::Message for Sparse {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}
