//! A clock that tests move by hand, and the real-time deadline a
//! test's wait takes: [`RealDeadline`], made in `wmonad-comp`'s
//! clock module, the one real-time deadline type.
//!
//! A test whose waits could add up past nextest's limit draws each of
//! them from one [`Budget`].

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use wmonad_comp::clock::Clock;
pub use wmonad_comp::clock::RealDeadline;

/// How long the waits of a test that draws them from a [`Budget`] take
/// in all, counted from [`Budget::start`].
///
/// With a failed wait's exit wait after it, at most [`EXIT_RESERVE`],
/// they end below the 30 s after which nextest ends a `waits_` test
/// (`.config/nextest.toml`). So a stall in a wait that takes its time
/// from the budget fails with the test's own message. A call that blocks
/// with no deadline of its own is not bounded by it.
pub const WAITS_BUDGET: Duration = Duration::from_secs(22);

/// The longest wait for a compositor to exit and say why after a wait
/// that failed ([`Budget::exit`]).
pub const EXIT_RESERVE: Duration = Duration::from_secs(6);

/// One deadline for the waits of a test that take their time from it.
/// Each such wait gets what it asks for, cut to what is left. So those
/// waits end within [`WAITS_BUDGET`] together.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    deadline: RealDeadline,
}

impl Budget {
    /// A budget of [`WAITS_BUDGET`] from now. Make it first in the test.
    #[must_use]
    pub fn start() -> Self {
        Self {
            deadline: RealDeadline::after(WAITS_BUDGET),
        }
    }

    /// `wait`, cut to what is left of the budget.
    #[must_use]
    pub fn up_to(&self, wait: Duration) -> Duration {
        wait.min(self.deadline.left())
    }

    /// An exit wait after a failed wait: `wait`, cut to
    /// [`EXIT_RESERVE`]. It comes once, after the budget's waits.
    #[must_use]
    pub fn exit(wait: Duration) -> Duration {
        wait.min(EXIT_RESERVE)
    }
}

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
