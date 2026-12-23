//! The one point every byte between the compositor and its WM passes, for
//! the flight recorder (`docs/architecture.md`, section 4.6).
//!
//! The hello's reader and writer and the session's reader and writer tell
//! the same [`Tap`] each run of bytes as it moves, in order, the magic and
//! the hello frames included. They all hear it through one [`TapSlot`],
//! which outlives every WM, so a recorder hears a WM's crash and the next
//! WM, and replacing the slot's tap reaches all of them at once. Until the
//! recorder exists, the tap is [`NoTap`].

use std::cell::RefCell;
use std::fmt::Debug;
use std::rc::Rc;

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
///
/// A tap records and returns: it runs while the session's state is
/// borrowed, so it must not call back into the compositor or the session.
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

/// The one place the compositor's tap lives: every hello and session
/// hears through it, so a tap put in it reaches all of them.
#[derive(Debug)]
pub(crate) struct TapSlot(RefCell<Rc<dyn Tap>>);

impl TapSlot {
    /// A slot holding [`NoTap`].
    pub(crate) fn new() -> Rc<Self> {
        Rc::new(Self(RefCell::new(Rc::new(NoTap))))
    }

    /// Put `tap` in the slot, for every hello and session from now on.
    pub(crate) fn set(&self, tap: Rc<dyn Tap>) {
        *self.0.borrow_mut() = tap;
    }
}

impl Tap for TapSlot {
    fn bytes(&self, direction: Direction, bytes: &[u8]) {
        let tap = Rc::clone(&self.0.borrow());
        tap.bytes(direction, bytes);
    }
}
