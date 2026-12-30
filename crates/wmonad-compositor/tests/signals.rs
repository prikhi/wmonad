//! The real compositor binary, headless, ended by a signal. The test
//! reads no log: it waits for the socket where the code puts it,
//! `$XDG_RUNTIME_DIR/wmonad/<display>.sock`, in a runtime directory it
//! owns, sends a signal, and checks the exit status and the socket's
//! path.

use std::mem::MaybeUninit;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::process::Signal;
use test_assert::{assert_that, hint};
use wmonad_test_support::binary::Binary;
use wmonad_test_support::process::readable;

/// How long the compositor may take to listen, and then to exit after a
/// signal. Far above a normal start and exit, and both waits together
/// below the harness's 30 s for a `waits_` test, so a stall reports
/// itself.
const LISTEN_DEADLINE: Duration = Duration::from_secs(10);
const EXIT_DEADLINE: Duration = Duration::from_secs(10);
/// How long the WM may take to write its masks: far above a normal start.
const MASK_DEADLINE: Duration = Duration::from_secs(10);
/// How long one wait on the mask file's watch lasts before the wait
/// checks the deadline again.
const CHECK_EVERY: Duration = Duration::from_millis(200);
/// The bits of `SigBlk` and `SigIgn` for SIGHUP, SIGINT and SIGTERM:
/// signal `N` is bit `N - 1`.
const SESSION_SIGNALS: u64 = (1 << 0) | (1 << 1) | (1 << 14);

#[test]
fn waits_sigint_ends_the_session_and_removes_the_socket() {
    signal_ends_the_session("SIGINT", Signal::INT);
}

#[test]
fn waits_sigterm_ends_the_session_and_removes_the_socket() {
    signal_ends_the_session("SIGTERM", Signal::TERM);
}

#[test]
fn waits_sighup_ends_the_session_and_removes_the_socket() {
    signal_ends_the_session("SIGHUP", Signal::HUP);
}

/// A WM the compositor starts inherits no mask for the signals that
/// end a session: neither `SigBlk` nor `SigIgn` holds SIGHUP, SIGINT
/// or SIGTERM, so the WM and its children keep the default action.
#[test]
fn waits_a_wm_starts_with_no_session_signal_blocked_or_ignored() {
    let scratch = tempfile::tempdir().expect("a folder for the WM's masks");
    let file = scratch.path().join("masks");
    let watch = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)
        .expect("watch the masks folder");
    inotify::add_watch(
        &watch,
        scratch.path(),
        WatchFlags::CREATE | WatchFlags::MODIFY | WatchFlags::CLOSE_WRITE,
    )
    .expect("watch the masks folder");
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command
            .args([
                "--headless",
                "1",
                "--wm",
                "/bin/sh",
                "-c",
                "grep SigBlk /proc/self/status > \"$1\"; grep SigIgn /proc/self/status >> \"$1\"",
                "sh",
            ])
            .arg(&file);
    });
    compositor.socket(LISTEN_DEADLINE);
    let (blocked, ignored) = masks(&compositor, &watch, &file);
    assert_that(
        &hint!("the WM's SigBlk"),
        &hint!("no SIGHUP, SIGINT or SIGTERM bit"),
        &blocked,
        |mask| mask & SESSION_SIGNALS == 0,
    );
    assert_that(
        &hint!("the WM's SigIgn"),
        &hint!("no SIGHUP, SIGINT or SIGTERM bit"),
        &ignored,
        |mask| mask & SESSION_SIGNALS == 0,
    );
}

/// The `SigBlk` and `SigIgn` masks in `file`, once one read holds
/// both. A restart of the WM truncates the file, so a read with only
/// one line is not enough.
///
/// # Panics
///
/// At the deadline, with the last read and the compositor's stderr.
#[track_caller]
fn masks(
    compositor: &Binary,
    watch: &impl std::os::unix::io::AsFd,
    file: &std::path::Path,
) -> (u64, u64) {
    let deadline = Instant::now() + MASK_DEADLINE;
    loop {
        let last = std::fs::read_to_string(file).unwrap_or_default();
        if let (Some(blocked), Some(ignored)) = (mask_of(&last, "SigBlk"), mask_of(&last, "SigIgn"))
        {
            return (blocked, ignored);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(
            !left.is_zero(),
            "no complete mask file after {MASK_DEADLINE:?}; last seen: {last:?}; \
             its stderr:\n{}",
            compositor.stderr()
        );
        if readable(watch, left.min(CHECK_EVERY)) {
            let mut buf = [MaybeUninit::uninit(); 4096];
            let mut events = inotify::Reader::new(watch, &mut buf);
            while let Ok(_event) = events.next() {}
        }
    }
}

/// The mask after `prefix`, in `text`: none when the line is missing
/// or its value is not hexadecimal.
fn mask_of(text: &str, prefix: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        u64::from_str_radix(line.strip_prefix(prefix)?.strip_prefix(':')?.trim(), 16).ok()
    })
}

#[test]
fn a_mask_reads_the_hexadecimal_after_its_prefix() {
    let text = "SigBlk:\t0000000000004003\nSigIgn: 0000000000000000\n";
    assert_eq!(mask_of(text, "SigBlk"), Some(0x4003));
    assert_eq!(mask_of(text, "SigIgn"), Some(0));
}

#[test]
fn a_mask_is_none_without_a_hexadecimal_line() {
    assert_eq!(mask_of("", "SigBlk"), None);
    assert_eq!(mask_of("SigBlk: not-hex\n", "SigBlk"), None);
    assert_eq!(mask_of("SigIgn: 0000000000000000\n", "SigBlk"), None);
}

/// A second signal right after the first still ends the session
/// cleanly: the loop stops on the first, and the second changes
/// nothing.
#[test]
fn waits_two_signals_end_the_session_and_remove_the_socket() {
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command.args(["--headless", "1"]);
    });

    let path = compositor.socket(LISTEN_DEADLINE);
    compositor
        .signal(Signal::TERM)
        .unwrap_or_else(|err| panic!("sending SIGTERM to the compositor: {err}"));
    // A refusal here only means the first signal already ended the
    // process, which is what the checks below prove.
    drop(compositor.signal(Signal::TERM));
    check_ended("SIGTERM twice", &mut compositor, &path);
}

/// Start the headless compositor, send `signal` to it, and check it
/// exits cleanly with its socket removed.
#[track_caller]
fn signal_ends_the_session(name: &str, signal: Signal) {
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command.args(["--headless", "1"]);
    });

    let path = compositor.socket(LISTEN_DEADLINE);
    compositor
        .signal(signal)
        .unwrap_or_else(|err| panic!("sending {name} to the compositor: {err}"));
    check_ended(name, &mut compositor, &path);
}

/// Check that `compositor`, ended by `name`, exits cleanly within the
/// exit deadline and leaves no socket at `path`.
#[track_caller]
fn check_ended(name: &str, compositor: &mut Binary, path: &std::path::Path) {
    let Some(status) = compositor.exited_within(EXIT_DEADLINE) else {
        panic!(
            "{name}: the compositor had not exited after {EXIT_DEADLINE:?}; its stderr:\n{}",
            compositor.stderr()
        );
    };
    assert_that(
        &hint!("the compositor's exit status after").with(name),
        &hint!("a success"),
        &status,
        ExitStatus::success,
    );
    assert_that(
        &hint!("the socket's path after").with(name),
        &hint!("a path that does not exist"),
        &path,
        |path| !path.exists(),
    );
}
