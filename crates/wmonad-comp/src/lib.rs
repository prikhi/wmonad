//! Compositor policy: transactions, deadlines, the fallback layout and the
//! workarounds for Smithay bugs.
//!
//! The nested and headless backends live here too. Both use only Smithay's
//! safe APIs.

#![forbid(unsafe_code)]

mod apply;
pub mod chords;
mod control;
mod error;
mod handlers;
pub mod headless;
mod held;
mod input;
pub mod log;
pub mod nested;
mod nonblocking;
mod outputs;
mod private_dir;
mod serve;
mod snapshot;
mod state;
pub mod version;
mod windows;
pub mod wm;

pub use control::ControlError;
pub use error::{BackendError, HeadlessError, NestedError, NestedModError};
pub use serve::Wiring;
