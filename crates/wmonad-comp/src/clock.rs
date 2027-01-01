//! The compositor's one swappable time source.
//!
//! A [`Clock`] gives monotonic time with [`Clock::mono`] and wall time
//! with [`Clock::wall`]. The log hub, the recorder, the WM link, the
//! supervisor and the clock timer read the one clock. A test that moves
//! a fake clock moves them together.
//!
//! A wait that only real time can end takes a [`RealDeadline`] made
//! here instead: a fake clock never ends such a wait, so the deadline
//! is not a `Clock` method. This file is the only production code
//! that reads the system's time directly, apart from xtask's one
//! budget timer (`crates/xtask/src/checks/budget.rs`), which does
//! not depend on this crate, and, until #56, Smithay's
//! `InputTime::now` in `headless.rs`, `nested.rs` and
//! `protocols/seat.rs` and Smithay's `Clock::now` in
//! `protocols/presentation.rs`, which read `CLOCK_MONOTONIC`.
//! [`RealDeadline`] is its one real-time deadline type.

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
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: the one real read of the system's time, in clock.rs"
    )]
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
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: the one real read of monotonic time, in clock.rs"
    )]
    fn mono(&self) -> Duration {
        self.start.elapsed()
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "real time: the one real read of wall time, in clock.rs"
    )]
    fn wall(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// A real-time deadline for a wait that only real time can end.
///
/// The log hub's and sinks' waits, the benchmarks' flood pacing and
/// a test's deadline take one. It is made from real time here, so a
/// fake clock never ends the wait it bounds. A caller asks what is
/// [`left`](Self::left) and whether it has [`passed`](Self::passed).
#[derive(Clone, Copy, Debug)]
pub struct RealDeadline {
    at: Instant,
}

impl RealDeadline {
    /// A deadline `after` real time now.
    #[must_use]
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: the one real read that makes a deadline, in clock.rs"
    )]
    pub fn after(after: Duration) -> Self {
        Self {
            at: Instant::now() + after,
        }
    }

    /// What is left until the deadline, saturating at zero once it
    /// passed.
    #[must_use]
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: the one real read that measures a deadline, in clock.rs"
    )]
    pub fn left(&self) -> Duration {
        self.at.saturating_duration_since(Instant::now())
    }

    /// Whether the deadline passed.
    #[must_use]
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: the one real read that tests a deadline, in clock.rs"
    )]
    pub fn passed(&self) -> bool {
        Instant::now() >= self.at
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deadline_of_zero_has_nothing_left_and_has_passed() {
        let deadline = RealDeadline::after(Duration::ZERO);
        assert_eq!(deadline.left(), Duration::ZERO);
        assert!(deadline.passed());
    }

    #[test]
    fn a_deadline_of_an_hour_has_not_passed_and_has_at_most_an_hour_left() {
        let deadline = RealDeadline::after(Duration::from_secs(3600));
        assert!(!deadline.passed());
        assert!(deadline.left() <= Duration::from_secs(3600));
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
