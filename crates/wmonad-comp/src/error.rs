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
    /// The signal source could not be inserted in the event loop.
    #[error("the signal source could not be inserted: {0}")]
    SignalSource(#[source] smithay::reexports::calloop::Error),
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
    /// The window on the host session could not be opened. Its message
    /// names the errors under smithay's too, such as winit's own, which
    /// smithay's message can leave out.
    #[error("the nested window could not open: {}", window_causes(.0))]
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

/// [`with_causes`] of smithay's winit error. Its `Surface` variant holds
/// its cause without naming it as the source (smithay's
/// `src/backend/winit/mod.rs`), so that cause is named here.
fn window_causes(err: &smithay::backend::winit::Error) -> String {
    match err {
        smithay::backend::winit::Error::Surface(cause) => {
            format!("{err}: {}", with_causes(cause.as_ref()))
        }
        _ => with_causes(err),
    }
}

/// `err`'s message, then that of each error under it, after a `: `. A
/// cause whose message the text already shows adds nothing, since many
/// errors show their cause in their own message.
fn with_causes(err: &dyn std::error::Error) -> String {
    let mut text = err.to_string();
    let mut cause = err.source();
    while let Some(under) = cause {
        let message = under.to_string();
        if !shows(&text, &message) {
            text.push_str(": ");
            text.push_str(&message);
        }
        cause = under.source();
    }
    text
}

/// Whether `text` ends with the whole of `message`: after a mark or a
/// space, not as the tail of a longer word or number.
fn shows(text: &str, message: &str) -> bool {
    text.strip_suffix(message)
        .is_some_and(|before| !before.ends_with(char::is_alphanumeric))
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use test_assert::assert_starts_with;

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
    fn a_signal_source_failure_names_the_signal_source() {
        assert_starts_with!(
            "the insert failure's message",
            "the signal source could not be inserted: ",
            &BackendError::SignalSource(smithay::reexports::calloop::Error::InvalidToken)
                .to_string()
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
    fn the_nested_window_s_failure_names_each_cause_once() {
        use smithay::backend::egl::{self, EGLError};
        use smithay::backend::winit::Error;
        use smithay::reexports::winit::error::{EventLoopError, OsError};

        // smithay's message names only itself; winit's error is under it.
        let event_loop =
            NestedError::Window(Error::EventLoopCreation(EventLoopError::ExitFailure(3)));
        assert_eq!(
            event_loop.to_string(),
            "the nested window could not open: Failed to initialize an event loop: Exit Failure: 3"
        );
        // winit's OS error shows the error under it itself.
        let os = NestedError::Window(Error::EventLoopCreation(EventLoopError::Os(OsError::new(
            7,
            "x.rs",
            io::Error::other("no libXfixes"),
        ))));
        assert_eq!(
            os.to_string(),
            "the nested window could not open: Failed to initialize an event loop: os error at x.rs:7: no libXfixes"
        );
        // The surface's cause, which smithay keeps but does not name.
        let surface_cause =
            NestedError::Window(Error::Surface(Box::new(io::Error::other("no buffer"))));
        assert_eq!(
            surface_cause.to_string(),
            "the nested window could not open: Failed to create a surface for the window: no buffer"
        );
        // A message that already shows its cause does not repeat it, and
        // one that does not gets it after a colon.
        let surface = EGLError::BadSurface.to_string();
        let shown = NestedError::Window(Error::Egl(egl::Error::InitFailed(EGLError::BadSurface)));
        assert_eq!(
            shown.to_string(),
            format!(
                "the nested window could not open: EGL error: Failed to initialize EGL. Err: {surface}"
            )
        );
        let hidden =
            NestedError::Window(Error::Egl(egl::Error::ConfigFailed(EGLError::BadSurface)));
        assert_eq!(
            hidden.to_string(),
            format!(
                "the nested window could not open: EGL error: Failed to configure the EGL context: {surface}"
            )
        );
    }

    #[test]
    fn a_cause_counts_as_shown_only_as_a_whole() {
        assert!(shows("Err: 3", "3"));
        assert!(shows("3", "3"));
        // The tail of a longer number is no cause shown.
        assert!(!shows("exit 13", "3"));
        assert!(!shows("Err: 3", "4"));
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
        // The signal source's insert failure keeps calloop's error as its cause.
        assert_eq!(
            reported(&BackendError::SignalSource(
                smithay::reexports::calloop::Error::InvalidToken
            )),
            Some(smithay::reexports::calloop::Error::InvalidToken.to_string())
        );
        // Positive control: an error with no cause reports none.
        assert_eq!(reported(&ControlError::NoRuntimeDir), None);
    }
}
