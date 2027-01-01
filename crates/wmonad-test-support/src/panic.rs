//! Catching a panic to check where it names itself, for a test that
//! expects one.

use std::any::Any;
use std::panic;
use std::sync::{Arc, Mutex};

/// Run `body`, catching its panic if it panics, and return what it
/// returned and the place the panic hook saw, as its file and line.
/// The hook is restored before this returns. nextest runs each test
/// in a process of its own, so the hook is the calling test's alone.
pub fn catching_place<R>(
    body: impl FnOnce() -> R,
) -> (Result<R, Box<dyn Any + Send>>, Option<(String, u32)>) {
    let places: Arc<Mutex<Option<(String, u32)>>> = Arc::default();
    let heard = Arc::clone(&places);
    panic::set_hook(Box::new(move |info| {
        if let Some(at) = info.location() {
            *heard.lock().expect("the places") = Some((at.file().to_owned(), at.line()));
        }
    }));
    let outcome = panic::catch_unwind(panic::AssertUnwindSafe(body));
    let _hook = panic::take_hook();
    let place = places.lock().expect("the places").clone();
    (outcome, place)
}
