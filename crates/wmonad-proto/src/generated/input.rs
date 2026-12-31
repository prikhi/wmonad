//! The `input` family, generated from `protocol/wmonad/input/v1/input.proto`.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

use crate::wire::{self, DecodeError, EncodeError, Reader, Wire, Writer};

/// A point in the layout of all outputs, in the pixels of an output's
/// rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    /// The distance from the left edge of the layout.
    pub x: i32,
    /// The distance from the top edge of the layout.
    pub y: i32,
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

/// The user moved the pointer into a window. A warp that puts the pointer in
/// a window, or a window that moves under a still pointer, is not an enter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entered {
    /// The window's id.
    pub window: u64,
}

impl Wire for Entered {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1, w)?;
        wire::key(1, w)?;
        self.window.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            window: Option<u64>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Entered", |r, key| match key {
            1 => wire::set(&mut slots.window, <u64>::read(r)?, "Entered", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            window: wire::required(slots.window, "Entered", "window", 1)?,
        })
    }
}

impl wire::Message for Entered {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// The user pressed a pointer button on a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clicked {
    /// The window's id.
    pub window: u64,
}

impl Wire for Clicked {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1, w)?;
        wire::key(1, w)?;
        self.window.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            window: Option<u64>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Clicked", |r, key| match key {
            1 => wire::set(&mut slots.window, <u64>::read(r)?, "Clicked", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            window: wire::required(slots.window, "Clicked", "window", 1)?,
        })
    }
}

impl wire::Message for Clicked {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// The user moved the pointer onto a part of an output where no window is.
///
/// A warp that puts the pointer there, a window that closes or moves away
/// from under a still pointer, and a move with a button held are not an
/// enter, and neither is a move within that part of the same output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputEntered {
    /// The output's connector name, as `Connected` gives it.
    pub output: String,
}

impl Wire for OutputEntered {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1, w)?;
        wire::key(1, w)?;
        self.output.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            output: Option<String>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "OutputEntered", |r, key| match key {
            1 => wire::set(&mut slots.output, <String>::read(r)?, "OutputEntered", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            output: wire::required(slots.output, "OutputEntered", "output", 1)?,
        })
    }
}

impl wire::Message for OutputEntered {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// The user pressed a pointer button on a part of an output where no window
/// is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputClicked {
    /// The output's connector name, as `Connected` gives it.
    pub output: String,
}

impl Wire for OutputClicked {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1, w)?;
        wire::key(1, w)?;
        self.output.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            output: Option<String>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "OutputClicked", |r, key| match key {
            1 => wire::set(&mut slots.output, <String>::read(r)?, "OutputClicked", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            output: wire::required(slots.output, "OutputClicked", "output", 1)?,
        })
    }
}

impl wire::Message for OutputClicked {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// Give the keyboard to a window, or to no window, and say what a click on
/// another window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Focus {
    /// The window that gets the keyboard. When it is absent, no window gets it.
    pub window: Option<u64>,
    /// Whether a button press on a window other than `window` stays from that
    /// window's program, and the release of that button too, so the click only
    /// reaches the WM.
    pub click_just_focuses: bool,
}

impl Wire for Focus {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1 + usize::from(self.window.is_some()), w)?;
        if let Some(value) = &self.window {
            wire::key(1, w)?;
            value.write(w)?;
        }
        wire::key(2, w)?;
        self.click_just_focuses.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            window: Option<u64>,
            click_just_focuses: Option<bool>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Focus", |r, key| match key {
            1 => wire::set(&mut slots.window, <u64>::read(r)?, "Focus", 1),
            2 => wire::set(&mut slots.click_just_focuses, <bool>::read(r)?, "Focus", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            window: slots.window,
            click_just_focuses: wire::required(
                slots.click_just_focuses,
                "Focus",
                "click_just_focuses",
                2,
            )?,
        })
    }
}

impl wire::Message for Focus {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// Move the pointer to a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WarpPointer {
    /// Where the pointer goes.
    pub to: Point,
}

impl Wire for WarpPointer {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(1, w)?;
        wire::key(1, w)?;
        self.to.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            to: Option<Point>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "WarpPointer", |r, key| match key {
            1 => wire::set(&mut slots.to, <Point>::read(r)?, "WarpPointer", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            to: wire::required(slots.to, "WarpPointer", "to", 1)?,
        })
    }
}

impl wire::Message for WarpPointer {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}
