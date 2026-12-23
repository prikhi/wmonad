//! The one point every byte between the compositor and its WM passes, for
//! the flight recorder (`docs/architecture.md`, section 4.6).
//!
//! The hello's reader and writer and the session's reader and writer tell
//! the same [`Tap`] each run of bytes as it moves, in order, the magic and
//! the hello frames included. The supervisor hands one tap to every WM it
//! starts, so a recorder outlives a WM's crash. Until the recorder exists,
//! the tap is [`NoTap`].

use std::fmt::Debug;

/// Which way bytes moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// From the compositor to the WM.
    ToWm,
    /// From the WM to the compositor.
    FromWm,
}

/// Hears every run of bytes between the compositor and its WM, in the
/// order they moved. A run is what one read or write moved; frames may
/// span runs.
pub trait Tap: Debug {
    /// Bytes moved `direction`.
    fn bytes(&self, direction: Direction, bytes: &[u8]);
}

/// A tap that keeps nothing.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoTap;

impl Tap for NoTap {
    fn bytes(&self, _: Direction, _: &[u8]) {}
}
