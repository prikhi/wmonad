//! The `windows` family, generated from `protocol/wmonad/windows/v1/windows.proto`.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

use crate::wire::{self, DecodeError, EncodeError, Reader, Wire, Writer};

/// What a program says about its window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Props {
    /// The title. It is empty when the program sets none.
    pub title: String,
    /// The Wayland app id. For an X11 window it is the class.
    pub app_id: String,
    /// What only an X11 window reports. It is absent for a Wayland window.
    pub x11: Option<PropsX11>,
}

impl Wire for Props {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2 + usize::from(self.x11.is_some()), w)?;
        wire::key(1, w)?;
        self.title.write(w)?;
        wire::key(2, w)?;
        self.app_id.write(w)?;
        if let Some(value) = &self.x11 {
            wire::key(3, w)?;
            value.write(w)?;
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            title: Option<String>,
            app_id: Option<String>,
            x11: Option<PropsX11>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Props", |r, key| match key {
            1 => wire::set(&mut slots.title, <String>::read(r)?, "Props", 1),
            2 => wire::set(&mut slots.app_id, <String>::read(r)?, "Props", 2),
            3 => wire::set(&mut slots.x11, <PropsX11>::read(r)?, "Props", 3),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            title: wire::required(slots.title, "Props", "title", 1)?,
            app_id: wire::required(slots.app_id, "Props", "app_id", 2)?,
            x11: slots.x11,
        })
    }
}

impl wire::Message for Props {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A window opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    /// The window's id, which the compositor never gives another window in
    /// the session.
    pub window: u64,
    /// What its program says about it.
    pub props: Props,
}

impl Wire for Opened {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.window.write(w)?;
        wire::key(2, w)?;
        self.props.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            window: Option<u64>,
            props: Option<Props>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Opened", |r, key| match key {
            1 => wire::set(&mut slots.window, <u64>::read(r)?, "Opened", 1),
            2 => wire::set(&mut slots.props, <Props>::read(r)?, "Opened", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            window: wire::required(slots.window, "Opened", "window", 1)?,
            props: wire::required(slots.props, "Opened", "props", 2)?,
        })
    }
}

impl wire::Message for Opened {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A window's title or app id changed after it opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    /// The window's id.
    pub window: u64,
    /// What its program says about it now.
    pub props: Props,
}

impl Wire for Changed {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.window.write(w)?;
        wire::key(2, w)?;
        self.props.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            window: Option<u64>,
            props: Option<Props>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Changed", |r, key| match key {
            1 => wire::set(&mut slots.window, <u64>::read(r)?, "Changed", 1),
            2 => wire::set(&mut slots.props, <Props>::read(r)?, "Changed", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            window: wire::required(slots.window, "Changed", "window", 1)?,
            props: wire::required(slots.props, "Changed", "props", 2)?,
        })
    }
}

impl wire::Message for Changed {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// A window closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed {
    /// The window's id.
    pub window: u64,
}

impl Wire for Closed {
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
        wire::entries(r, "Closed", |r, key| match key {
            1 => wire::set(&mut slots.window, <u64>::read(r)?, "Closed", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            window: wire::required(slots.window, "Closed", "window", 1)?,
        })
    }
}

impl wire::Message for Closed {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// Place a window in a rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetGeometry {
    /// The window's id.
    pub window: u64,
    /// Where it goes, in the layout of all outputs.
    pub rect: crate::generated::outputs::Rect,
}

impl Wire for SetGeometry {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.window.write(w)?;
        wire::key(2, w)?;
        self.rect.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            window: Option<u64>,
            rect: Option<crate::generated::outputs::Rect>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "SetGeometry", |r, key| match key {
            1 => wire::set(&mut slots.window, <u64>::read(r)?, "SetGeometry", 1),
            2 => wire::set(
                &mut slots.rect,
                <crate::generated::outputs::Rect>::read(r)?,
                "SetGeometry",
                2,
            ),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            window: wire::required(slots.window, "SetGeometry", "window", 1)?,
            rect: wire::required(slots.rect, "SetGeometry", "rect", 2)?,
        })
    }
}

impl wire::Message for SetGeometry {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// Draw a window's border, or draw none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetBorder {
    /// The window's id.
    pub window: u64,
    /// Whether the border shows.
    pub shown: bool,
}

impl Wire for SetBorder {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(2, w)?;
        wire::key(1, w)?;
        self.window.write(w)?;
        wire::key(2, w)?;
        self.shown.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            window: Option<u64>,
            shown: Option<bool>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "SetBorder", |r, key| match key {
            1 => wire::set(&mut slots.window, <u64>::read(r)?, "SetBorder", 1),
            2 => wire::set(&mut slots.shown, <bool>::read(r)?, "SetBorder", 2),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            window: wire::required(slots.window, "SetBorder", "window", 1)?,
            shown: wire::required(slots.shown, "SetBorder", "shown", 2)?,
        })
    }
}

impl wire::Message for SetBorder {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// Put a window above every other window, of every output.
///
/// The outputs share one order of windows, so a window that spills onto a
/// second output is drawn above that output's windows that it was raised
/// after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Raise {
    /// The window's id.
    pub window: u64,
}

impl Wire for Raise {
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
        wire::entries(r, "Raise", |r, key| match key {
            1 => wire::set(&mut slots.window, <u64>::read(r)?, "Raise", 1),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            window: wire::required(slots.window, "Raise", "window", 1)?,
        })
    }
}

impl wire::Message for Raise {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}

/// The properties only an X11 window has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropsX11 {
    /// The class part of `WM_CLASS`.
    pub class: String,
    /// The instance part of `WM_CLASS`.
    pub instance: String,
    /// `WM_WINDOW_ROLE`. It is empty when the program sets none.
    pub role: String,
}

impl Wire for PropsX11 {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        wire::map_header(3, w)?;
        wire::key(1, w)?;
        self.class.write(w)?;
        wire::key(2, w)?;
        self.instance.write(w)?;
        wire::key(3, w)?;
        self.role.write(w)?;
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        #[derive(Default)]
        struct Slots {
            class: Option<String>,
            instance: Option<String>,
            role: Option<String>,
        }
        let mut slots = Slots::default();
        wire::entries(r, "Props.X11", |r, key| match key {
            1 => wire::set(&mut slots.class, <String>::read(r)?, "Props.X11", 1),
            2 => wire::set(&mut slots.instance, <String>::read(r)?, "Props.X11", 2),
            3 => wire::set(&mut slots.role, <String>::read(r)?, "Props.X11", 3),
            _ => wire::skip(r),
        })?;
        Ok(Self {
            class: wire::required(slots.class, "Props.X11", "class", 1)?,
            instance: wire::required(slots.instance, "Props.X11", "instance", 2)?,
            role: wire::required(slots.role, "Props.X11", "role", 3)?,
        })
    }
}

impl wire::Message for PropsX11 {
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        wire::to_bytes(self)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        wire::from_bytes(bytes)
    }
}
