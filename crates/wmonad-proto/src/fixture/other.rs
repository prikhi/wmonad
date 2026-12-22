//! The `other` family, generated from `crates/wmonad-proto/fixture/wmonad/other/v1/other.proto`.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

use crate::wire::{self, DecodeError, EncodeError, Reader, Wire, Writer};

/// A point, from another family.
#[derive(Debug, Clone, PartialEq, Eq)]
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
