//! The compositor's one swappable time source.
//!
//! A [`Clock`] gives monotonic time with [`Clock::mono`] and wall time
//! with [`Clock::wall`]. The log hub, the recorder, the WM link, the
//! supervisor and the clock timer read the one clock. A test that moves
//! a fake clock moves them together.

use std::sync::Arc;
use std::time::{Duration, Instant};

use jiff::Timestamp;

/// Where the compositor reads the time.
pub trait Clock: Send + Sync + 'static {
    /// Monotonic time since the clock started.
    fn mono(&self) -> Duration;
    /// The wall time now.
    fn wall(&self) -> Timestamp;
}

/// The real clocks.
#[derive(Clone, Copy, Debug)]
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    /// A clock whose monotonic time starts now.
    #[must_use]
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn mono(&self) -> Duration {
        self.start.elapsed()
    }

    fn wall(&self) -> Timestamp {
        Timestamp::now()
    }
}

impl Clock for Arc<dyn Clock> {
    fn mono(&self) -> Duration {
        (**self).mono()
    }

    fn wall(&self) -> Timestamp {
        (**self).wall()
    }
}

/// A clock tests move by hand, shared through clones. Unit tests in
/// this crate use it instead of a second copy of test-support's.
#[cfg(test)]
pub(crate) mod fake {
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use jiff::Timestamp;

    use super::Clock;

    /// A clock tests move by hand, sharing one time through clones.
    #[derive(Clone, Debug, Default)]
    pub(crate) struct FakeClock(Arc<Mutex<Duration>>);

    impl FakeClock {
        /// Move the clock forward by `by`.
        pub(crate) fn advance(&self, by: Duration) {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) += by;
        }
    }

    impl Clock for FakeClock {
        fn mono(&self) -> Duration {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner)
        }

        fn wall(&self) -> Timestamp {
            Timestamp::UNIX_EPOCH
        }
    }
}
