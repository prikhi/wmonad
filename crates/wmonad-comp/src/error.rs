//! The ways starting or running a backend can fail.

use thiserror::Error;

use crate::chords::ModError;
use crate::control::ControlError;

/// Why a part that every backend has could not start or stopped with an
/// error.
#[derive(Debug, Error)]
pub enum BackendError {
    /// The event loop could not be created or run.
    #[error("the event loop failed: {0}")]
    EventLoop(#[source] smithay::reexports::calloop::Error),
    /// The seat's keyboard could not load its keymap.
    #[error("the keyboard could not load its keymap: {0}")]
    Keyboard(#[source] smithay::input::keyboard::Error),
    /// The control socket could not start.
    #[error(transparent)]
    Control(ControlError),
}

/// Why `WMONAD_NESTED_MOD` names no mod for the nested window.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NestedModError {
    /// Its value is no list of modifier names.
    #[error("WMONAD_NESTED_MOD is '{value}': {reason}")]
    Invalid {
        /// The variable's value.
        value: String,
        /// What is wrong with it.
        reason: ModError,
    },
    /// Its value is not UTF-8 text.
    #[error(
        "WMONAD_NESTED_MOD is not UTF-8 text: use super, alt or ctrl, joined by +, such as super+alt"
    )]
    NotText,
}

/// Why the nested backend could not start or stopped with an error.
#[derive(Debug, Error)]
pub enum NestedError {
    /// A part that every backend has failed.
    #[error(transparent)]
    Backend(#[from] BackendError),
    /// The Wayland display or its socket could not be set up.
    #[error("the Wayland display could not start: {0}")]
    Wayland(#[source] std::io::Error),
    /// The window on the host session could not be opened.
    #[error("the nested window could not open: {0}")]
    Window(#[source] smithay::backend::winit::Error),
}

/// Why the headless backend could not start, accept a client or run.
#[derive(Debug, Error)]
pub enum HeadlessError {
    /// A part that every backend has failed.
    #[error(transparent)]
    Backend(#[from] BackendError),
    /// The Wayland display, its socket or a client connection failed.
    #[error("the Wayland display failed: {0}")]
    Wayland(#[source] std::io::Error),
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn each_backend_words_its_own_display_failure() {
        let cause = || io::Error::other("no space left");
        assert_eq!(
            NestedError::Wayland(cause()).to_string(),
            "the Wayland display could not start: no space left"
        );
        assert_eq!(
            HeadlessError::Wayland(cause()).to_string(),
            "the Wayland display failed: no space left"
        );
    }

    #[test]
    fn a_shared_failure_reads_the_same_from_either_backend() {
        let keymap = || BackendError::Keyboard(smithay::input::keyboard::Error::BadKeymap);
        assert_eq!(
            NestedError::from(keymap()).to_string(),
            HeadlessError::from(keymap()).to_string()
        );
        assert_eq!(
            NestedError::from(keymap()).to_string(),
            keymap().to_string()
        );
    }

    #[test]
    fn an_error_that_wraps_a_cause_reports_it() {
        let cause = || io::Error::other("no space left");
        let reported = |err: &dyn std::error::Error| err.source().map(ToString::to_string);
        assert_eq!(
            reported(&NestedError::Wayland(cause())),
            Some("no space left".to_owned())
        );
        assert_eq!(
            reported(&HeadlessError::Wayland(cause())),
            Some("no space left".to_owned())
        );
        assert_eq!(
            reported(&ControlError::Socket(PathBuf::from("/run/x.sock"), cause())),
            Some("no space left".to_owned())
        );
        assert_eq!(
            reported(&ControlError::Directory(PathBuf::from("/run"), cause())),
            Some("no space left".to_owned())
        );
        // A wrapped control error passes its own cause on, and its message.
        assert_eq!(
            reported(&HeadlessError::from(BackendError::Control(
                ControlError::Socket(PathBuf::from("/s"), cause())
            ))),
            Some("no space left".to_owned())
        );
        // A wrapped control error is the cause itself, as its message is.
        let control = NestedError::from(BackendError::Control(ControlError::Socket(
            PathBuf::from("/s"),
            cause(),
        )));
        assert_eq!(
            control.to_string(),
            "the control socket /s failed: no space left"
        );
        // Positive control: an error with no cause reports none.
        assert_eq!(reported(&ControlError::NoRuntimeDir), None);
    }
}
