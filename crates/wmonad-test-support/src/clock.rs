//! A clock that tests move by hand.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use wmonad_comp::clock::Clock;

/// The two times a [`FakeClock`] reads.
#[derive(Clone, Copy, Debug)]
struct Now {
    mono: Duration,
    wall: Timestamp,
}

/// A clock that tests set by hand. Its clones share one time, so a test
/// keeps a clone to move the clock it gave the compositor or the hub.
#[derive(Clone, Debug)]
pub struct FakeClock {
    now: Arc<Mutex<Now>>,
}

impl FakeClock {
    /// A clock at monotonic zero and the wall time `wall`.
    #[must_use]
    pub fn at(wall: Timestamp) -> Self {
        Self {
            now: Arc::new(Mutex::new(Now {
                mono: Duration::ZERO,
                wall,
            })),
        }
    }

    /// Move both times forward by `by`.
    ///
    /// # Panics
    ///
    /// If the wall time leaves jiff's range.
    #[track_caller]
    pub fn advance(&self, by: Duration) {
        let mut now = lock(&self.now);
        now.mono += by;
        now.wall = now
            .wall
            .checked_add(by)
            .expect("the fake wall time stays in range");
    }
}

impl Clock for FakeClock {
    fn mono(&self) -> Duration {
        lock(&self.now).mono
    }

    fn wall(&self) -> Timestamp {
        lock(&self.now).wall
    }
}

/// The mutex's value, even when a panicking holder poisoned it, as tests
/// of panic handling do on purpose.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
