//! Catching a panic to check where it names itself, for a test that
//! expects one.

use std::any::Any;
use std::ops::Range;
use std::panic;
use std::sync::{Arc, Mutex};

use test_assert::{assert_some, assert_that, hint};

/// What [`catching_place`] caught: what its body returned, and the
/// place of its last panic, as its file and line.
#[derive(Debug)]
pub struct Caught<R> {
    /// What the body returned, or the panic it raised.
    pub outcome: Result<R, Box<dyn Any + Send>>,
    /// The place of the last panic raised while the body ran, whether
    /// the body caught that panic itself or not.
    pub place: Option<(String, u32)>,
}

/// Assert that `place` names `file` on a line inside `lines`.
///
/// A failure names the line of the test that called this, not this file.
///
/// # Panics
///
/// When `place` is `None`, names a file other than `file`, or names a
/// line outside `lines`.
#[track_caller]
pub fn assert_place_inside(place: Option<(String, u32)>, file: &str, lines: Range<u32>) {
    let (actual_file, line) = assert_some(&hint!("the caught panic's place"), place);
    assert_eq!(actual_file, file, "where the caught panic was");
    assert_that(
        &hint!("the caught panic's line"),
        &hint!("a line inside the test"),
        &line,
        |line| lines.contains(line),
    );
}

/// Run `body`, catching its panic if it panics.
///
/// It swaps the process-wide panic hook for the time of `body`. Use it
/// only with one test per process, as nextest runs them. The previous
/// hook is restored before this returns. A nested call therefore
/// leaves the outer call's hook in place.
///
/// # Panics
///
/// When the lock on the recorded place is poisoned.
pub fn catching_place<R>(body: impl FnOnce() -> R) -> Caught<R> {
    let places: Arc<Mutex<Option<(String, u32)>>> = Arc::default();
    let heard = Arc::clone(&places);
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if let Some(at) = info.location() {
            *heard.lock().expect("the places") = Some((at.file().to_owned(), at.line()));
        }
    }));
    let outcome = panic::catch_unwind(panic::AssertUnwindSafe(body));
    panic::set_hook(previous);
    let place = places.lock().expect("the places").clone();
    Caught { outcome, place }
}
