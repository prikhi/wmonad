//! A test's waits under one deadline: turning an event loop until what
//! the test waits for arrives, and running a wait on a thread of its own.

use std::time::Duration;

use crate::clock::RealDeadline;

/// How long a test's wait lasts before it gives up: the turns of
/// [`until_filled`], or the work [`finished`] runs.
pub const GIVE_UP: Duration = Duration::from_secs(10);

/// Call `turn` until it fills `slot`, and take what it put there. Each
/// call is one turn of the test's event loop.
///
/// # Panics
///
/// When `slot` is still empty after [`GIVE_UP`]. The message names
/// `what` and how many turns were taken.
#[track_caller]
pub fn until_filled<T>(what: &str, slot: &mut Option<T>, turn: impl FnMut(&mut Option<T>)) -> T {
    until_filled_within(GIVE_UP, what, slot, turn)
}

/// [`until_filled`], giving up after `limit`.
///
/// # Panics
///
/// When `slot` is still empty after `limit`. The message names `what`
/// and how many turns were taken.
#[track_caller]
pub fn until_filled_within<T>(
    limit: Duration,
    what: &str,
    slot: &mut Option<T>,
    mut turn: impl FnMut(&mut Option<T>),
) -> T {
    let give_up = RealDeadline::after(limit);
    let mut turns = 0;
    loop {
        if let Some(value) = slot.take() {
            return value;
        }
        assert!(!give_up.passed(), "no {what} after {turns} turns");
        turn(slot);
        turns += 1;
    }
}

/// Run `work` on a thread of its own and take what it returns.
///
/// A wait in `work` that never ends then fails the test at its deadline
/// instead of at the harness's timeout. `so_far` says how far the work
/// got, from what it reported to the test, such as over a channel.
///
/// # Panics
///
/// When `work` has not returned after [`GIVE_UP`], or its thread
/// panicked. The message names `what` and gives `so_far`.
#[track_caller]
pub fn finished<T: Send + 'static>(
    what: &str,
    work: impl FnOnce() -> T + Send + 'static,
    so_far: impl FnOnce() -> String,
) -> T {
    finished_within(GIVE_UP, what, work, so_far)
}

/// [`finished`], giving up after `limit`.
///
/// # Panics
///
/// When `work` has not returned after `limit`, or its thread panicked.
/// The message names `what` and gives `so_far`.
#[track_caller]
pub fn finished_within<T: Send + 'static>(
    limit: Duration,
    what: &str,
    work: impl FnOnce() -> T + Send + 'static,
    so_far: impl FnOnce() -> String,
) -> T {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(work()).unwrap_or_default());
    match finished.recv_timeout(limit) {
        Ok(value) => value,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            panic!(
                "{what} had not finished after {limit:?}; so far: {}",
                so_far()
            )
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            panic!(
                "{what} ended in a panic of its thread; so far: {}",
                so_far()
            )
        }
    }
}
