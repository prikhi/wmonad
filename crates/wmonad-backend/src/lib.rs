//! DRM/KMS, EGL and libseat setup, and every other call into C libraries.
//!
//! The one crate that may hold `unsafe` code. Every `unsafe` block
//! carries a `// SAFETY:` comment that says why it is sound.

use std::fmt;

use calloop::signals::{Signal, Signals};
use calloop::{EventSource, Poll, PostAction, Readiness, Token, TokenFactory};

/// An event source for the signals that end a session: SIGINT, SIGTERM
/// and SIGHUP. Each event is the signal's name, such as `"SIGTERM"`.
///
/// Make it before any other thread starts. Calloop blocks the signals
/// only on the thread that makes the source, so a thread started before
/// it would keep the default action. Dropping the source unmasks the
/// signals again.
#[derive(Debug)]
pub struct SessionSignals {
    inner: Signals,
}

/// Make the source for SIGINT, SIGTERM and SIGHUP, blocking those
/// signals on the calling thread.
///
/// # Errors
///
/// Fails when the signal mask or the signal file descriptor cannot be
/// set up.
pub fn session_signals() -> Result<SessionSignals, SignalSourceError> {
    Signals::new(&[Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP])
        .map(|inner| SessionSignals { inner })
        .map_err(SignalSourceError)
}

/// Why the session's signal source could not be made.
#[derive(Debug)]
pub struct SignalSourceError(calloop::Error);

impl fmt::Display for SignalSourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the signal source could not be made: {}", self.0)
    }
}

impl std::error::Error for SignalSourceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

impl EventSource for SessionSignals {
    type Event = &'static str;
    type Metadata = ();
    type Ret = ();
    type Error = calloop::signals::SignalError;

    fn process_events<C>(
        &mut self,
        readiness: Readiness,
        token: Token,
        mut callback: C,
    ) -> Result<PostAction, Self::Error>
    where
        C: FnMut(Self::Event, &mut Self::Metadata) -> Self::Ret,
    {
        self.inner.process_events(readiness, token, |event, ()| {
            callback(name(event.signal()), &mut ());
        })
    }

    fn register(
        &mut self,
        poll: &mut Poll,
        token_factory: &mut TokenFactory,
    ) -> calloop::Result<()> {
        self.inner.register(poll, token_factory)
    }

    fn reregister(
        &mut self,
        poll: &mut Poll,
        token_factory: &mut TokenFactory,
    ) -> calloop::Result<()> {
        self.inner.reregister(poll, token_factory)
    }

    fn unregister(&mut self, poll: &mut Poll) -> calloop::Result<()> {
        self.inner.unregister(poll)
    }
}

/// The name of `signal`, for the session's three signals.
fn name(signal: Signal) -> &'static str {
    match signal {
        Signal::SIGHUP => "SIGHUP",
        Signal::SIGINT => "SIGINT",
        Signal::SIGTERM => "SIGTERM",
        _ => unreachable!("only SIGINT, SIGTERM and SIGHUP are listened for"),
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_some, assert_starts_with};

    use super::*;

    #[test]
    fn each_session_signal_has_its_name() {
        assert_eq!(name(Signal::SIGHUP), "SIGHUP");
        assert_eq!(name(Signal::SIGINT), "SIGINT");
        assert_eq!(name(Signal::SIGTERM), "SIGTERM");
    }

    #[test]
    fn a_source_error_names_the_signal_source_and_keeps_its_cause() {
        let err = SignalSourceError(calloop::Error::InvalidToken);
        assert_starts_with!(
            "the error's message",
            "the signal source could not be made: ",
            &err.to_string()
        );
        let cause = assert_some!("the error's cause", std::error::Error::source(&err));
        assert_eq!(cause.to_string(), calloop::Error::InvalidToken.to_string());
    }
}
