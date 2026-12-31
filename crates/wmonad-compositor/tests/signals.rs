//! The real compositor binary ended by a signal, headless or nested.
//! Each test waits for the control socket where the code puts it,
//! `$XDG_RUNTIME_DIR/wmonad/<display>.sock`, in a runtime directory it
//! owns, sends a signal, and checks the exit status and the socket's
//! path. Only the nested session on Xvfb has a session file, which its
//! test reads as typed records. No test reads the stderr of a headless
//! compositor, except for a failure's message.

use std::os::fd::OwnedFd;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::Duration;

use rustix::fs::inotify::WatchFlags;
use rustix::process::Signal;
use tempfile::TempDir;
use test_assert::{assert_err, assert_ok, assert_some, assert_that, hint};
use wmonad_comp::log::{Level, Value};
use wmonad_test_support::binary::Binary;
use wmonad_test_support::control::Control;
use wmonad_test_support::fs::watch_folder;
use wmonad_test_support::log::{field, read_session_log, session_log_file};
use wmonad_test_support::process::status_mask;
use wmonad_test_support::xvfb::Xvfb;

/// How long the compositor may take to listen, and then to exit after a
/// signal. Far above a normal start and exit, and both waits together
/// below the harness's 30 s for a `waits_` test, so a stall reports
/// itself.
const LISTEN_DEADLINE: Duration = Duration::from_secs(10);
const EXIT_DEADLINE: Duration = Duration::from_secs(10);
/// How long the WM may take to write its masks: far above a normal start.
const MASK_DEADLINE: Duration = Duration::from_secs(10);
/// The bits of `SigBlk` and `SigIgn` for SIGHUP, SIGINT and SIGTERM:
/// signal `N` is bit `N - 1`.
const SESSION_SIGNALS: u64 = SIGHUP_BIT | (1 << 1) | (1 << 14);
/// The bit of `SigIgn` for SIGHUP, signal 1.
const SIGHUP_BIT: u64 = 1 << 0;
/// The WM script that writes its `SigBlk` and then its `SigIgn` line
/// to the file named by its first argument.
const WRITE_MASKS: &str =
    "grep SigBlk /proc/self/status > \"$1\"; grep SigIgn /proc/self/status >> \"$1\"";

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
/// This holds under a parent that ignores none of the three, as the
/// test runner does.
#[test]
fn waits_a_wm_starts_with_no_session_signal_blocked_or_ignored() {
    let mut run = MaskingWm::start(None);
    run.compositor.socket(LISTEN_DEADLINE);
    let (blocked, ignored) = run.masks();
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

/// A headless compositor whose WM writes its `SigBlk` and `SigIgn`
/// lines to a file, and the watch on the file's folder.
struct MaskingWm {
    /// The compositor.
    compositor: Binary,
    /// The file the WM writes.
    file: PathBuf,
    /// The watch on the file's folder.
    watch: OwnedFd,
    /// The folder of the file, removed with this.
    _scratch: TempDir,
}

impl MaskingWm {
    /// Start the compositor and its WM. With `trap`, a shell runs it
    /// first and then runs the compositor with `exec`, which keeps an
    /// ignored signal ignored.
    #[track_caller]
    fn start(trap: Option<&str>) -> Self {
        let scratch = assert_ok!("a folder for the WM's masks", tempfile::tempdir());
        let file = scratch.path().join("masks");
        let watch = watch_folder(
            scratch.path(),
            WatchFlags::CREATE | WatchFlags::MODIFY | WatchFlags::CLOSE_WRITE,
        );
        let compositor_args = [
            "--headless",
            "1",
            "--wm",
            "/bin/sh",
            "-c",
            WRITE_MASKS,
            "sh",
        ];
        let program = env!("CARGO_BIN_EXE_wmonad-compositor");
        let shell = trap.map(|trap| format!("{trap}; exec \"$0\" \"$@\""));
        let compositor = Binary::spawn(shell.as_ref().map_or(program, |_| "/bin/sh"), |command| {
            if let Some(script) = &shell {
                command.arg("-c").arg(script).arg(program);
            }
            command.args(compositor_args).arg(&file);
        });
        Self {
            compositor,
            file,
            watch,
            _scratch: scratch,
        }
    }

    /// The WM's `SigBlk` and `SigIgn` masks, once it has written both.
    #[track_caller]
    fn masks(&mut self) -> (u64, u64) {
        let file = &self.file;
        self.compositor
            .wait_on_watch(MASK_DEADLINE, &self.watch, || masks_from(file))
    }
}

/// The `SigBlk` and `SigIgn` masks in `file`, once one read holds
/// both. A restart of the WM truncates the file, so a read with only
/// one line is not enough. What the last read held, when it holds
/// only one, is the wait's deadline message.
fn masks_from(file: &std::path::Path) -> Result<(u64, u64), String> {
    let last = std::fs::read_to_string(file).unwrap_or_default();
    match (status_mask(&last, "SigBlk"), status_mask(&last, "SigIgn")) {
        (Some(blocked), Some(ignored)) => Ok((blocked, ignored)),
        _ => Err(format!("no complete mask file; last seen: {last:?}")),
    }
}

#[test]
fn a_mask_file_needs_both_lines() {
    let dir = assert_ok!("the scratch folder", tempfile::tempdir());
    let file = dir.path().join("masks");
    assert_ok!(
        "the mask file",
        std::fs::write(&file, "SigBlk:\t0000000000000000\n")
    );
    assert_err!("a file with only the blocked mask", masks_from(&file));
    assert_ok!(
        "the mask file",
        std::fs::write(&file, "SigIgn:\t0000000000000000\n")
    );
    assert_err!("a file with only the ignored mask", masks_from(&file));
    assert_ok!(
        "the mask file",
        std::fs::write(
            &file,
            "SigBlk:\t0000000000004003\nSigIgn:\t0000000000000001\n"
        )
    );
    assert_eq!(assert_ok!("both masks", masks_from(&file)), (0x4003, 1));
}

/// A second signal ends the process at once, with 128 plus its number,
/// when the first could not end the session. Here the nested
/// compositor's host is a socket of the test's own that takes the
/// connection and never answers. The compositor listens on its control
/// socket, then hangs in the window's setup, before its event loop ever
/// runs, so the first SIGTERM only arms the second.
#[test]
fn waits_a_second_signal_ends_a_hung_session_at_once() {
    let scratch = assert_ok!("a folder for the silent host", tempfile::tempdir());
    let host = scratch.path().join("silent-host");
    // The kernel takes a connection into the backlog without an
    // accept, and nothing ever reads or writes on it.
    let _listener = assert_ok!("the silent host's socket", UnixListener::bind(&host));
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command
            .arg("--nested")
            .env("WAYLAND_DISPLAY", &host)
            .env_remove("DISPLAY")
            .env("XDG_STATE_HOME", scratch.path().join("state"));
    });

    compositor.socket(LISTEN_DEADLINE);
    // Two SIGTERMs sent at once would merge into one, so the second
    // goes only once the first one's handler has run.
    compositor
        .signal_handled(Signal::TERM, EXIT_DEADLINE)
        .unwrap_or_else(|err| panic!("the first SIGTERM to the compositor: {err}"));
    compositor
        .signal(Signal::TERM)
        .unwrap_or_else(|err| panic!("sending the second SIGTERM to the compositor: {err}"));
    let exited = compositor.exited_within(EXIT_DEADLINE);
    let status = assert_some(
        &hint!("the hung compositor's exit, within the deadline, after SIGTERM twice")
            .with(compositor.stderr()),
        exited,
    );
    assert_that(
        &hint!("the hung compositor's exit status after SIGTERM twice"),
        &hint!("143, which is 128 plus SIGTERM's 15"),
        &status,
        |status| status.code() == Some(143),
    );
}

/// A signal the parent left ignored stays ignored: SIGHUP does not end
/// the session, and the WM starts with SIGHUP still ignored. SIGTERM,
/// which the parent did not ignore, still ends the session cleanly.
#[test]
fn waits_a_sighup_the_parent_ignored_stays_ignored() {
    let mut run = MaskingWm::start(Some("trap '' HUP"));
    let path = run.compositor.socket(LISTEN_DEADLINE);
    let (_, ignored) = run.masks();
    assert_that(
        &hint!("the WM's SigIgn under a parent that ignored SIGHUP"),
        &hint!("the SIGHUP bit, and no SIGINT or SIGTERM bit"),
        &ignored,
        |mask| mask & SESSION_SIGNALS == SIGHUP_BIT,
    );

    run.compositor
        .signal(Signal::HUP)
        .unwrap_or_else(|err| panic!("sending SIGHUP to the compositor: {err}"));
    let mut control = Control::connect(&path);
    let state = control.ask_waiting(r#"{"request":"dump-state"}"#, LISTEN_DEADLINE);
    assert_eq!(
        state["reply"], "dump-state",
        "the reply after an ignored SIGHUP"
    );
    assert_eq!(
        run.compositor.exited_within(Duration::ZERO),
        None,
        "the compositor's exit after an ignored SIGHUP"
    );
    run.compositor
        .signal(Signal::TERM)
        .unwrap_or_else(|err| panic!("sending SIGTERM to the compositor: {err}"));
    check_ended(
        "SIGTERM after an ignored SIGHUP",
        &mut run.compositor,
        &path,
    );
}

/// SIGTERM ends a nested session, in a window on Xvfb, as the quit
/// chord does: it exits 0, and its control socket is gone. Its session
/// file ends with the record that it ends on SIGTERM, and then the
/// teardown's one record, that the control socket was removed.
#[test]
fn waits_on_x11_sigterm_ends_the_nested_session_with_its_record_last() {
    let xvfb = Xvfb::start(LISTEN_DEADLINE);
    let scratch = assert_ok!("a scratch folder", tempfile::tempdir());
    let state = scratch.path().join("state");
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command
            .arg("--nested")
            .env("DISPLAY", xvfb.display())
            .env("XDG_STATE_HOME", &state)
            .env("LIBGL_ALWAYS_SOFTWARE", "1");
    });

    let path = compositor.socket(LISTEN_DEADLINE);
    compositor
        .signal(Signal::TERM)
        .unwrap_or_else(|err| panic!("sending SIGTERM to the compositor: {err}"));
    check_ended("SIGTERM, nested on Xvfb", &mut compositor, &path);
    let records = read_session_log(&session_log_file(&state));
    let tail: Vec<(Level, &str, Option<&Value>)> = records
        .iter()
        .rev()
        .take(2)
        .rev()
        .map(|draft| {
            let value = field(draft, "signal").or_else(|| field(draft, "path"));
            (draft.level, draft.message.as_str(), value)
        })
        .collect();
    let signal = Value::Text("SIGTERM".to_owned());
    let socket = Value::Text(path.display().to_string());
    assert_eq!(
        tail,
        [
            (Level::Info, "ending the session on a signal", Some(&signal)),
            (Level::Info, "control socket removed", Some(&socket)),
        ],
        "the session file's last two records, of {records:?}"
    );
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
    let exited = compositor.exited_within(EXIT_DEADLINE);
    let status = assert_some(
        &hint!("the compositor's exit, within the deadline, after")
            .with(name)
            .with(compositor.stderr()),
        exited,
    );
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
