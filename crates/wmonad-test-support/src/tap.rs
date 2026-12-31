//! A tap that keeps every byte it hears, for tests of the compositor's
//! tap on its WM's traffic.

use std::cell::RefCell;

use wmonad_comp::wm::tap::{Direction, Marker, Tap};

/// Keeps every run of bytes it hears, in order, and each marker.
#[derive(Debug, Default)]
pub struct RecordingTap {
    moved: RefCell<Vec<(u32, Direction, Vec<u8>)>>,
    marks: RefCell<Vec<Marker>>,
}

impl RecordingTap {
    /// Every byte that moved `direction`, in order, for any WM.
    #[must_use]
    pub fn moved(&self, direction: Direction) -> Vec<u8> {
        self.moved
            .borrow()
            .iter()
            .filter(|(_, way, _)| *way == direction)
            .flat_map(|(_, _, bytes)| bytes.iter().copied())
            .collect()
    }

    /// The spawn numbers the runs of bytes came under, in order, one per run.
    #[must_use]
    pub fn spawns(&self) -> Vec<u32> {
        self.moved
            .borrow()
            .iter()
            .map(|(spawn, _, _)| *spawn)
            .collect()
    }

    /// Every marker it was told, in order.
    #[must_use]
    pub fn marks(&self) -> Vec<Marker> {
        self.marks.borrow().clone()
    }
}

impl Tap for RecordingTap {
    fn bytes(&self, spawn: u32, direction: Direction, bytes: &[u8]) {
        self.moved
            .borrow_mut()
            .push((spawn, direction, bytes.to_vec()));
    }

    fn marker(&self, marker: Marker) {
        self.marks.borrow_mut().push(marker);
    }
}
