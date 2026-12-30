//! The one point every byte between the compositor and its WMs passes,
//! for the flight recorder (`docs/architecture.md`, section 4.6).
//!
//! The hello's reader and writer and the session's reader and writer tell
//! the same [`Tap`] each run of bytes as it moves, in order, the magic and
//! the hello frames included, each run with the spawn number of the WM it
//! moved for. They all hear it through one [`TapSlot`], which outlives
//! every WM, so a recorder hears a WM's crash and the next WM, and
//! replacing the slot's tap reaches all of them at once. Each run's spawn number keeps one WM's stream apart from the
//! next's: a WM's last bytes can still be read after its exit is marked. The supervisor
//! and the session also tell the tap of the events the compositor knows
//! that are not bytes on the socket, as [`Marker`]s.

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

/// An event the compositor knows that is not bytes on the socket, for
/// the flight recorder (`docs/architecture.md`, section 4.6). `spawn` is
/// the WM's spawn number, the one its session start sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    /// A WM spawned.
    WmSpawned {
        /// Its spawn number.
        spawn: u32,
    },
    /// A WM exited.
    WmExited {
        /// Its spawn number.
        spawn: u32,
    },
    /// The fallback chain stepped down to the next WM.
    Fallback,
    /// A manage cycle missed a deadline: its soft one, or its hard one,
    /// where the WM is hung.
    DeadlineMiss {
        /// The WM's spawn number.
        spawn: u32,
        /// The cycle's number.
        seq: u64,
        /// Whether the deadline was the hard one.
        hard: bool,
    },
}

/// Hears every run of bytes between the compositor and its WMs, in the
/// order they moved. A run is what one read or write moved; frames may
/// span runs.
///
/// A tap records and returns: it runs while the session's state is
/// borrowed, so it must not call back into the compositor or the session.
pub trait Tap: Debug {
    /// Bytes moved `direction` for the WM of spawn number `spawn`.
    fn bytes(&self, spawn: u32, direction: Direction, bytes: &[u8]);

    /// An event the compositor knows that is not bytes on the socket.
    /// The default keeps nothing, so a tap that only hears bytes needs
    /// no change.
    fn marker(&self, _marker: Marker) {}
}

/// A tap that keeps nothing.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoTap;

impl Tap for NoTap {
    fn bytes(&self, _: u32, _: Direction, _: &[u8]) {}
}

/// The one place the compositor's tap lives: every hello and session
/// hears through it, so a tap put in it reaches all of them.
#[derive(Debug)]
pub(crate) struct TapSlot(RefCell<Rc<dyn Tap>>);

impl TapSlot {
    /// A slot holding `tap`.
    pub(crate) fn new(tap: Rc<dyn Tap>) -> Rc<Self> {
        Rc::new(Self(RefCell::new(tap)))
    }

    /// Put `tap` in the slot, for every hello and session from now on.
    pub(crate) fn set(&self, tap: Rc<dyn Tap>) {
        *self.0.borrow_mut() = tap;
    }
}

impl Tap for TapSlot {
    fn bytes(&self, spawn: u32, direction: Direction, bytes: &[u8]) {
        let tap = Rc::clone(&self.0.borrow());
        tap.bytes(spawn, direction, bytes);
    }

    fn marker(&self, marker: Marker) {
        let tap = Rc::clone(&self.0.borrow());
        tap.marker(marker);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// What a tap heard, in order.
    #[derive(Debug, PartialEq, Eq)]
    enum Heard {
        Bytes(u32, Direction, Vec<u8>),
        Marker(Marker),
    }

    /// A tap that keeps what it hears.
    #[derive(Debug)]
    struct RecordingTap {
        heard: Rc<RefCell<Vec<Heard>>>,
    }

    impl Tap for RecordingTap {
        fn bytes(&self, spawn: u32, direction: Direction, bytes: &[u8]) {
            self.heard
                .borrow_mut()
                .push(Heard::Bytes(spawn, direction, bytes.to_vec()));
        }

        fn marker(&self, marker: Marker) {
            self.heard.borrow_mut().push(Heard::Marker(marker));
        }
    }

    #[test]
    fn the_slot_forwards_bytes_and_markers_to_the_tap_it_holds_now() {
        let slot = TapSlot::new(Rc::new(NoTap));
        // The tap it started with keeps nothing and does not panic.
        slot.bytes(0, Direction::FromWm, b"wmnd");
        slot.marker(Marker::WmSpawned { spawn: 0 });
        let heard = Rc::new(RefCell::new(Vec::new()));
        let tap: Rc<dyn Tap> = Rc::new(RecordingTap {
            heard: Rc::clone(&heard),
        });
        slot.set(tap);
        slot.bytes(1, Direction::FromWm, b"wmnd");
        slot.marker(Marker::WmSpawned { spawn: 1 });
        slot.marker(Marker::DeadlineMiss {
            spawn: 1,
            seq: 7,
            hard: false,
        });
        slot.bytes(1, Direction::ToWm, &[0, 0, 0, 2]);
        assert_eq!(
            *heard.borrow(),
            [
                Heard::Bytes(1, Direction::FromWm, b"wmnd".to_vec()),
                Heard::Marker(Marker::WmSpawned { spawn: 1 }),
                Heard::Marker(Marker::DeadlineMiss {
                    spawn: 1,
                    seq: 7,
                    hard: false,
                }),
                Heard::Bytes(1, Direction::ToWm, vec![0, 0, 0, 2]),
            ]
        );
    }
}
