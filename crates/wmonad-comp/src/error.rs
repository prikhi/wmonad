//! The ways starting or running a backend can fail.

use std::fmt;

use crate::control::ControlError;

/// Why the nested backend could not start or stopped with an error.
#[derive(Debug)]
pub enum NestedError {
    /// The event loop could not be created or run.
    EventLoop(smithay::reexports::calloop::Error),
    /// The Wayland display or its socket could not be set up.
    Wayland(std::io::Error),
    /// The seat's keyboard could not load its keymap.
    Keyboard(smithay::input::keyboard::Error),
    /// The window on the host session could not be opened.
    Window(smithay::backend::winit::Error),
    /// The control socket could not start.
    Control(ControlError),
}

impl fmt::Display for NestedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EventLoop(err) => write!(f, "the event loop failed: {err}"),
            Self::Wayland(err) => write!(f, "the Wayland display could not start: {err}"),
            Self::Keyboard(err) => write!(f, "the keyboard could not load its keymap: {err}"),
            Self::Window(err) => write!(f, "the nested window could not open: {err}"),
            Self::Control(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for NestedError {}

/// Why the headless backend could not start, accept a client or run.
#[derive(Debug)]
pub enum HeadlessError {
    /// The event loop could not be created or run.
    EventLoop(smithay::reexports::calloop::Error),
    /// The Wayland display, its socket or a client connection failed.
    Wayland(std::io::Error),
    /// The seat's keyboard could not load its keymap.
    Keyboard(smithay::input::keyboard::Error),
    /// The control socket could not start.
    Control(ControlError),
}

impl fmt::Display for HeadlessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EventLoop(err) => write!(f, "the event loop failed: {err}"),
            Self::Wayland(err) => write!(f, "the Wayland display failed: {err}"),
            Self::Keyboard(err) => write!(f, "the keyboard could not load its keymap: {err}"),
            Self::Control(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for HeadlessError {}
