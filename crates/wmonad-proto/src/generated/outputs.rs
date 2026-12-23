//! The `outputs` family, generated from `protocol/wmonad/outputs/v1/outputs.proto`.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

use crate::wire::{self, DecodeError, EncodeError, Reader, Wire, Writer};

/// A rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    /// The left edge.
    pub x: i32,
    /// The top edge.
    pub y: i32,
    /// The width.
    pub width: u32,
    /// The height.
    pub height: u32,
}

impl Wire for Rect {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(4, w)?;
        wire::key(1, w)?;
        self.x.write(w)?;
        wire::key(2, w)?;
        self.y.write(w)?;
        wire::key(3, w)?;
        self.width.write(w)?;
        wire::key(4, w)?;
        self.height.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            x: Option<i32>,
            y: Option<i32>,
            width: Option<u32>,
            height: Option<u32>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Rect", |r, key| match key {
            1 => wire::set(&mut slots.x, <i32>::read(r)?, "Rect", 1),
            2 => wire::set(&mut slots.y, <i32>::read(r)?, "Rect", 2),
            3 => wire::set(&mut slots.width, <u32>::read(r)?, "Rect", 3),
            4 => wire::set(&mut slots.height, <u32>::read(r)?, "Rect", 4),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            x: wire::required(slots.x, "Rect", "x", 1)?,
            y: wire::required(slots.y, "Rect", "y", 2)?,
            width: wire::required(slots.width, "Rect", "width", 3)?,
            height: wire::required(slots.height, "Rect", "height", 4)?,
        })
    }
}

impl wire::Message for Rect {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// An output was connected, or a connected output changed its rectangle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    /// The output's connector name, such as `DP-1`.
    pub output: String,
    /// Where the output sits in the layout of all outputs.
    pub rect: Rect,
}

impl Wire for Connected {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.output.write(w)?;
        wire::key(2, w)?;
        self.rect.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            output: Option<String>,
            rect: Option<Rect>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Connected", |r, key| match key {
            1 => wire::set(&mut slots.output, <String>::read(r)?, "Connected", 1),
            2 => wire::set(&mut slots.rect, <Rect>::read(r)?, "Connected", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            output: wire::required(slots.output, "Connected", "output", 1)?,
            rect: wire::required(slots.rect, "Connected", "rect", 2)?,
        })
    }
}

impl wire::Message for Connected {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}
