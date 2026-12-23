//! A tap that keeps every byte it hears, for tests of the compositor's
//! tap on its WM's traffic.

use std::cell::RefCell;

use wmonad_comp::wm::tap::{Direction, Tap};

/// Keeps every run of bytes it hears, in order.
#[derive(Debug, Default)]
pub struct RecordingTap(RefCell<Vec<(Direction, Vec<u8>)>>);

impl RecordingTap {
    /// Every byte that moved `direction`, in order.
    #[must_use]
    pub fn moved(&self, direction: Direction) -> Vec<u8> {
        self.0
            .borrow()
            .iter()
            .filter(|(way, _)| *way == direction)
            .flat_map(|(_, bytes)| bytes.iter().copied())
            .collect()
    }
}

impl Tap for RecordingTap {
    fn bytes(&self, direction: Direction, bytes: &[u8]) {
        self.0.borrow_mut().push((direction, bytes.to_vec()));
    }
}
