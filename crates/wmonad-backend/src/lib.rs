//! DRM/KMS, EGL and libseat setup, and every other call into C libraries.
//!
//! The one crate that may hold `unsafe` code. Every `unsafe` block
//! carries a `// SAFETY:` comment that says why it is sound.
//!
//! It also holds the session's source for SIGINT, SIGTERM and SIGHUP.
//! Handlers, not a mask, wake it. Each of the three ends the session
//! through its teardown when the event loop runs. Only SIGINT arms
//! the forced exit: a first SIGINT arms it, and a second SIGINT ends
//! the process at once, with status 130. SIGTERM and SIGHUP never arm
//! or force it, however many arrive. In a hung start, where the loop
//! never runs, no session signal ends the session through its
//! teardown. Among the three, only a second SIGINT ends a hung start
//! at once. SIGKILL ends it regardless, and a signal with no handler,
//! such as SIGQUIT, ends it by its default action. Under an ignored
//! SIGINT, no session signal ends a hung start at once. The rule is
//! fixed, not a config value (`docs/architecture.md`).
//!
//! A signal that the parent left ignored stays ignored, read from
//! `SigIgn` in `/proc/self/status`. The compositor installs no handler
//! for it, so it stays ignored for every child too. Making the source
//! also clears a block the parent left on the three signals, through
//! nix's safe `sigprocmask`. A handler can then run, and a child starts
//! with none of the three blocked.

use std::fmt;
use std::io::{self, ErrorKind, Read};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use calloop::generic::Generic;
use calloop::{EventSource, Interest, Mode, Poll, PostAction, Readiness, Token, TokenFactory};
use nix::sys::signal::{SigSet, SigmaskHow, Signal, sigprocmask};

/// An event source for the signals that end a session: SIGINT, SIGTERM
/// and SIGHUP. Each event is the signal's name, such as `"SIGTERM"`.
///
/// Each signal has handlers of its own. One of them writes to one end
/// of a socket pair, and the source watches the other end. Each signal
/// only wakes the source. Only SIGINT arms the forced exit: a first
/// SIGINT arms it, and a second SIGINT ends the process at once with
/// status 130, and skips the teardown. SIGTERM and SIGHUP never arm or
/// force it, however many arrive. In a hung start, where the loop never
/// runs, none of the three ends the session through its teardown.
/// Among the three, only a second SIGINT ends a hung start at once.
/// SIGKILL ends it regardless. A signal with no handler, such as
/// SIGQUIT, ends it by its default action. Under an ignored SIGINT, no
/// session signal ends a hung start at once.
///
/// A signal that the parent left ignored gets no handler and no event.
/// It stays ignored for the process and for every child. A child
/// starts with the default disposition for each signal that the
/// compositor handles, because `exec` resets a handler to the default.
/// Making the source clears a block the parent left on the three
/// signals for the calling thread, so a child starts with none of them
/// blocked.
///
/// The handlers stay installed until the process exits. Make the
/// source before any other thread starts, so the handlers are
/// installed early.
#[derive(Debug)]
pub struct SessionSignals {
    /// The signals that the parent did not leave ignored.
    sources: Vec<Watched>,
}

/// The signals that end a session.
const SESSION_SIGNALS: [i32; 3] = [
    signal_hook::consts::SIGHUP,
    signal_hook::consts::SIGINT,
    signal_hook::consts::SIGTERM,
];

/// One session-ending signal: its name and the socket pair's read end.
#[derive(Debug)]
struct Watched {
    name: &'static str,
    source: Generic<UnixStream>,
}

/// Make the source for SIGINT, SIGTERM and SIGHUP, installing
/// handlers for each signal that the parent did not leave ignored. The
/// handlers stay installed until the process exits.
///
/// Each of these signals only wakes the source. Only SIGINT arms the
/// forced exit, and only a second SIGINT ends the process at once with
/// status 130. SIGTERM and SIGHUP never arm or force it. A signal that
/// the parent left ignored gets no handler and stays ignored, so under
/// an ignored SIGINT no session signal ends a hung start at once.
///
/// Making the source clears a block the parent left on these three
/// signals for the calling thread.
///
/// # Errors
///
/// Fails when the ignored signals cannot be read, a socket pair cannot
/// be made, a handler cannot be installed, or the signals cannot be
/// unblocked.
pub fn session_signals() -> Result<SessionSignals, SignalSourceError> {
    let ignored = ignored_signals()?;
    // One flag for SIGINT only, so its first signal arms the forced exit.
    let armed = Arc::new(AtomicBool::new(false));
    let mut sources = Vec::with_capacity(SESSION_SIGNALS.len());
    for signal in SESSION_SIGNALS {
        if !in_mask(ignored, signal) {
            sources.push(watch(signal, &armed)?);
        }
    }
    unblock_session_signals()?;
    Ok(SessionSignals { sources })
}

/// The process's ignored signals, as the `SigIgn` mask of
/// `/proc/self/status`.
///
/// # Errors
///
/// Fails when the file cannot be read or holds no `SigIgn` mask.
fn ignored_signals() -> Result<u64, SignalSourceError> {
    let status = std::fs::read_to_string("/proc/self/status").map_err(SignalSourceError)?;
    sig_ign(&status).ok_or_else(|| {
        SignalSourceError(io::Error::new(
            ErrorKind::InvalidData,
            "/proc/self/status holds no SigIgn mask",
        ))
    })
}

/// The hexadecimal mask of the `SigIgn` line in `status`, the text of
/// `/proc/self/status`. None when the line is missing or its value is
/// not hexadecimal.
fn sig_ign(status: &str) -> Option<u64> {
    status.lines().find_map(|line| {
        let value = line.strip_prefix("SigIgn:")?;
        u64::from_str_radix(value.trim(), 16).ok()
    })
}

/// Whether `mask` holds `signal`: signal `N` is bit `N - 1`.
fn in_mask(mask: u64, signal: i32) -> bool {
    u32::try_from(signal - 1)
        .ok()
        .and_then(|bit| 1_u64.checked_shl(bit))
        .is_some_and(|bit| mask & bit != 0)
}

/// Clear a block the parent left on the calling thread for the
/// session's three signals, so a handler can run for each of them.
///
/// # Errors
///
/// Fails when the calling thread's signal mask cannot be changed.
fn unblock_session_signals() -> Result<(), SignalSourceError> {
    let mut set = SigSet::empty();
    set.add(Signal::SIGHUP);
    set.add(Signal::SIGINT);
    set.add(Signal::SIGTERM);
    sigprocmask(SigmaskHow::SIG_UNBLOCK, Some(&set), None)
        .map_err(|err| SignalSourceError(io::Error::from(err)))?;
    Ok(())
}

/// Why the session's signal source could not be made.
#[derive(Debug)]
pub struct SignalSourceError(io::Error);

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

/// Watch `signal` with handlers, run in this order. For SIGINT, the
/// first handler ends the process with status 130 when `armed` is
/// set, the next handler sets `armed`, and the last writes to the
/// pair's write end, and the read end, nonblocking, becomes a
/// `Generic` source. SIGTERM and SIGHUP get only the last handler,
/// so they only wake the source, however many arrive.
///
/// The handlers' ids are dropped, never unregistered, so the handlers
/// stay installed until the process exits.
///
/// # Errors
///
/// Fails when the socket pair cannot be made, the read end cannot be
/// made nonblocking, or a handler cannot be installed.
fn watch(signal: i32, armed: &Arc<AtomicBool>) -> Result<Watched, SignalSourceError> {
    let (read, write) = UnixStream::pair().map_err(SignalSourceError)?;
    read.set_nonblocking(true).map_err(SignalSourceError)?;
    // signal-hook runs a signal's handlers in the order they were
    // installed. SIGINT's exit goes first, so its first signal finds
    // it unarmed and then arms it. The ids are dropped, not
    // unregistered: the handlers stay.
    if signal == signal_hook::consts::SIGINT {
        let _ = signal_hook::flag::register_conditional_shutdown(
            signal,
            128 + signal,
            Arc::clone(armed),
        )
        .map_err(SignalSourceError)?;
        let _ =
            signal_hook::flag::register(signal, Arc::clone(armed)).map_err(SignalSourceError)?;
    }
    let _ = signal_hook::low_level::pipe::register(signal, write).map_err(SignalSourceError)?;
    Ok(Watched {
        name: name(signal),
        source: Generic::new(read, Interest::READ, Mode::Level),
    })
}

/// Whether `stream` held a byte written by a handler, draining it
/// until a nonblocking read says nothing is left. A readiness with
/// nothing to read ends the drain with no byte, and a read that
/// fails for another reason ends the drain too, so a spurious
/// readiness changes nothing and never ends the loop.
fn held_a_byte(mut stream: &UnixStream) -> bool {
    let mut buf = [0_u8; 32];
    let mut held = false;
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => held = true,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    held
}

impl EventSource for SessionSignals {
    type Event = &'static str;
    type Metadata = ();
    type Ret = ();
    type Error = io::Error;

    fn process_events<C>(
        &mut self,
        readiness: Readiness,
        token: Token,
        mut callback: C,
    ) -> Result<PostAction, Self::Error>
    where
        C: FnMut(Self::Event, &mut Self::Metadata) -> Self::Ret,
    {
        // Only the source whose token this is calls its inner
        // callback, so each watched source is tried in turn.
        for watched in &mut self.sources {
            let name = watched.name;
            watched
                .source
                .process_events(readiness, token, |_, stream| {
                    if held_a_byte(stream) {
                        callback(name, &mut ());
                    }
                    Ok(PostAction::Continue)
                })?;
        }
        Ok(PostAction::Continue)
    }

    fn register(
        &mut self,
        poll: &mut Poll,
        token_factory: &mut TokenFactory,
    ) -> calloop::Result<()> {
        for watched in &mut self.sources {
            watched.source.register(poll, token_factory)?;
        }
        Ok(())
    }

    fn reregister(
        &mut self,
        poll: &mut Poll,
        token_factory: &mut TokenFactory,
    ) -> calloop::Result<()> {
        for watched in &mut self.sources {
            watched.source.reregister(poll, token_factory)?;
        }
        Ok(())
    }

    fn unregister(&mut self, poll: &mut Poll) -> calloop::Result<()> {
        for watched in &mut self.sources {
            watched.source.unregister(poll)?;
        }
        Ok(())
    }
}

/// The name of `signal`, for the session's three signals.
fn name(signal: i32) -> &'static str {
    match signal {
        signal_hook::consts::SIGHUP => "SIGHUP",
        signal_hook::consts::SIGINT => "SIGINT",
        signal_hook::consts::SIGTERM => "SIGTERM",
        _ => unreachable!("only SIGINT, SIGTERM and SIGHUP are listened for"),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::time::Duration;

    use calloop::EventLoop;
    use test_assert::{assert_ok, assert_some, assert_starts_with};

    use super::*;

    #[test]
    fn each_session_signal_has_its_name() {
        assert_eq!(name(signal_hook::consts::SIGHUP), "SIGHUP");
        assert_eq!(name(signal_hook::consts::SIGINT), "SIGINT");
        assert_eq!(name(signal_hook::consts::SIGTERM), "SIGTERM");
    }

    #[test]
    fn held_a_byte_says_whether_a_handler_wrote() {
        let (mut write, read) = assert_ok!("the socket pair", UnixStream::pair());
        assert_ok!(
            "making the read end nonblocking",
            read.set_nonblocking(true)
        );
        assert!(!held_a_byte(&read));
        assert_ok!("writing a handler's byte", write.write_all(b"X"));
        assert!(held_a_byte(&read));
        assert!(!held_a_byte(&read));
    }

    #[test]
    fn held_a_byte_drains_more_than_one_buffer() {
        let (mut write, read) = assert_ok!("the socket pair", UnixStream::pair());
        assert_ok!(
            "making the read end nonblocking",
            read.set_nonblocking(true)
        );
        assert_ok!(
            "writing more than one buffer",
            write.write_all(&[b'X'; 100])
        );
        assert!(held_a_byte(&read));
        assert!(!held_a_byte(&read));
    }

    /// Make the source, raise `signal` once, and check that one
    /// dispatch reports `expected` once.
    #[track_caller]
    fn raised_signal_reports_its_name_once(signal: i32, expected: &'static str) {
        raised_signals_report_their_names(&[(signal, expected)]);
    }

    /// Make the source, raise each signal in `signals` in turn, and
    /// dispatch after each raise, checking that the callback reports
    /// each name in turn. Each sequence is one test, one process
    /// under nextest: a second SIGINT would end the process.
    #[track_caller]
    fn raised_signals_report_their_names(signals: &[(i32, &'static str)]) {
        let mut event_loop = assert_ok!("a new event loop", EventLoop::try_new());
        let mut seen: Vec<&'static str> = Vec::new();
        assert_ok!(
            "inserting the signal source",
            event_loop.handle().insert_source(
                assert_ok!("the signal source", session_signals()),
                |name, (), data: &mut Vec<&'static str>| data.push(name),
            )
        );
        let mut expected: Vec<&'static str> = Vec::new();
        for (signal, name) in signals {
            assert_ok!("raising the signal", signal_hook::low_level::raise(*signal));
            assert_ok!(
                "dispatching the raised signal",
                event_loop.dispatch(Duration::from_secs(1), &mut seen)
            );
            expected.push(name);
            assert_eq!(seen, expected);
        }
    }

    #[test]
    fn waits_sighup_reports_its_name_once() {
        raised_signal_reports_its_name_once(signal_hook::consts::SIGHUP, "SIGHUP");
    }

    #[test]
    fn waits_sigint_reports_its_name_once() {
        raised_signal_reports_its_name_once(signal_hook::consts::SIGINT, "SIGINT");
    }

    #[test]
    fn waits_sigterm_reports_its_name_once() {
        raised_signal_reports_its_name_once(signal_hook::consts::SIGTERM, "SIGTERM");
    }

    #[test]
    fn waits_two_sigterms_report_its_name_each_time() {
        raised_signals_report_their_names(&[
            (signal_hook::consts::SIGTERM, "SIGTERM"),
            (signal_hook::consts::SIGTERM, "SIGTERM"),
        ]);
    }

    #[test]
    fn waits_two_sighups_report_its_name_each_time() {
        raised_signals_report_their_names(&[
            (signal_hook::consts::SIGHUP, "SIGHUP"),
            (signal_hook::consts::SIGHUP, "SIGHUP"),
        ]);
    }

    #[test]
    fn waits_sigint_then_sigterm_report_their_names() {
        raised_signals_report_their_names(&[
            (signal_hook::consts::SIGINT, "SIGINT"),
            (signal_hook::consts::SIGTERM, "SIGTERM"),
        ]);
    }

    #[test]
    fn waits_sigint_then_sighup_report_their_names() {
        raised_signals_report_their_names(&[
            (signal_hook::consts::SIGINT, "SIGINT"),
            (signal_hook::consts::SIGHUP, "SIGHUP"),
        ]);
    }

    #[test]
    fn waits_sigterm_then_sigint_report_their_names() {
        raised_signals_report_their_names(&[
            (signal_hook::consts::SIGTERM, "SIGTERM"),
            (signal_hook::consts::SIGINT, "SIGINT"),
        ]);
    }

    #[test]
    fn waits_sighup_then_sigint_report_their_names() {
        raised_signals_report_their_names(&[
            (signal_hook::consts::SIGHUP, "SIGHUP"),
            (signal_hook::consts::SIGINT, "SIGINT"),
        ]);
    }

    #[test]
    fn sig_ign_reads_the_mask_of_its_line() {
        let status = "Name:\tcomp\nSigBlk:\t0000000000000002\nSigIgn:\t0000000000001001\n";
        assert_eq!(sig_ign(status), Some(0x1001));
    }

    #[test]
    fn sig_ign_is_none_without_a_hexadecimal_line() {
        assert_eq!(sig_ign(""), None);
        assert_eq!(sig_ign("SigBlk:\t0000000000000001\n"), None);
        assert_eq!(sig_ign("SigIgn:\tnot-hex\n"), None);
    }

    #[test]
    fn the_process_status_holds_a_sig_ign_mask() {
        assert_ok!("the process's ignored signals", ignored_signals());
    }

    #[test]
    fn a_mask_holds_signal_n_at_bit_n_minus_one() {
        let mask = 1 << 0 | 1 << 14;
        assert!(in_mask(mask, signal_hook::consts::SIGHUP));
        assert!(!in_mask(mask, signal_hook::consts::SIGINT));
        assert!(in_mask(mask, signal_hook::consts::SIGTERM));
        assert!(!in_mask(u64::MAX, 0));
        assert!(!in_mask(u64::MAX, 65));
        assert!(in_mask(u64::MAX, 64));
    }

    /// One watched source whose write end is dropped, so its read end
    /// reports readiness with nothing to read: a zero-length read.
    #[track_caller]
    fn watched_with_dropped_write(name: &'static str) -> Watched {
        let (read, write) = assert_ok!("the socket pair", UnixStream::pair());
        drop(write);
        Watched {
            name,
            source: Generic::new(read, Interest::READ, Mode::Level),
        }
    }

    #[test]
    fn waits_a_readiness_with_nothing_to_read_reports_no_signal() {
        let mut event_loop = assert_ok!("a new event loop", EventLoop::try_new());
        let mut seen: Vec<&'static str> = Vec::new();
        let sources = vec![
            watched_with_dropped_write("SIGHUP"),
            watched_with_dropped_write("SIGINT"),
            watched_with_dropped_write("SIGTERM"),
        ];
        assert_ok!(
            "inserting the signal source",
            event_loop.handle().insert_source(
                SessionSignals { sources },
                |name, (), data: &mut Vec<&'static str>| data.push(name),
            )
        );
        assert_ok!(
            "dispatching read ends with nothing to read",
            event_loop.dispatch(Duration::from_secs(1), &mut seen)
        );
        assert_eq!(seen, Vec::<&'static str>::new());
    }

    #[test]
    fn making_the_source_unblocks_the_session_signals_on_the_thread() {
        let mut set = SigSet::empty();
        set.add(Signal::SIGHUP);
        set.add(Signal::SIGINT);
        set.add(Signal::SIGTERM);
        set.add(Signal::SIGUSR1);
        assert_ok!(
            "blocking the session signals",
            sigprocmask(SigmaskHow::SIG_BLOCK, Some(&set), None)
        );
        let mask = assert_ok!("reading the thread's mask", SigSet::thread_get_mask());
        assert!(mask.contains(Signal::SIGHUP));
        assert!(mask.contains(Signal::SIGINT));
        assert!(mask.contains(Signal::SIGTERM));
        assert!(mask.contains(Signal::SIGUSR1));
        assert_ok!("the signal source", session_signals());
        let unblocked = assert_ok!("reading the thread's mask again", SigSet::thread_get_mask());
        assert!(!unblocked.contains(Signal::SIGHUP));
        assert!(!unblocked.contains(Signal::SIGINT));
        assert!(!unblocked.contains(Signal::SIGTERM));
        assert!(unblocked.contains(Signal::SIGUSR1));
    }

    #[test]
    fn a_source_error_names_the_signal_source_and_keeps_its_cause() {
        let err = SignalSourceError(io::Error::other("no socket pair"));
        assert_starts_with!(
            "the error's message",
            "the signal source could not be made: ",
            &err.to_string()
        );
        let cause = assert_some!("the error's cause", std::error::Error::source(&err));
        assert_eq!(cause.to_string(), "no socket pair");
    }
}
