//! Driving an event loop until what a test waits for arrives.

use std::time::{Duration, Instant};

/// How long [`until_filled`] turns a test's event loop before it gives up.
pub const GIVE_UP: Duration = Duration::from_secs(10);

/// Call `turn` until it fills `slot`, and take what it put there. Each
/// call is one turn of the test's event loop.
///
/// # Panics
///
/// When `slot` is still empty after [`GIVE_UP`]; the message names
/// `what` and how many turns were taken.
#[track_caller]
pub fn until_filled<T>(what: &str, slot: &mut Option<T>, turn: impl FnMut(&mut Option<T>)) -> T {
    until_filled_within(GIVE_UP, what, slot, turn)
}

/// [`until_filled`], giving up after `limit`.
///
/// # Panics
///
/// When `slot` is still empty after `limit`; the message names `what`
/// and how many turns were taken.
#[track_caller]
pub fn until_filled_within<T>(
    limit: Duration,
    what: &str,
    slot: &mut Option<T>,
    mut turn: impl FnMut(&mut Option<T>),
) -> T {
    let give_up = Instant::now() + limit;
    let mut turns = 0;
    loop {
        if let Some(value) = slot.take() {
            return value;
        }
        assert!(
            Instant::now() < give_up,
            "{what} did not happen after {turns} turns"
        );
        turn(slot);
        turns += 1;
    }
}
