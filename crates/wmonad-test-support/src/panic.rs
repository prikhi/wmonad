//! Catching a panic to check where it names itself, for a test that
//! expects one.

use std::any::Any;
use std::panic;
use std::sync::{Arc, Mutex};

/// What [`catching_place`] caught: what its body returned, and the
/// place of its last panic, as its file and line.
#[derive(Debug)]
pub struct Caught<R> {
    /// What the body returned, or the panic it raised.
    pub outcome: Result<R, Box<dyn Any + Send>>,
    /// The place of its last panic, when it panicked.
    pub place: Option<(String, u32)>,
}

/// Run `body`, catching its panic if it panics.
///
/// The previous hook is restored before this returns. A nested call
/// therefore leaves the outer call's hook in place.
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
