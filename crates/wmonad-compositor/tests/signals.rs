//! The real compositor binary ended by a signal, headless or nested.
//! Each test waits for the control socket where the code puts it,
//! `$XDG_RUNTIME_DIR/wmonad/<display>.sock`, in a runtime directory it
//! owns, sends a signal, and checks the exit status and the socket's
//! path. A nested start held on a host that never answers makes no
//! socket, so its tests wait for its connection to the host instead.
//! Only the nested session on Xvfb has a session file, which its test
//! reads as typed records. No test reads the stderr of a headless
//! compositor, except for a failure's message.

use std::os::fd::OwnedFd;
use std::os::unix::net::UnixListener;
use std::os::unix::process::ExitStatusExt as _;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::Duration;

use rustix::fs::inotify::WatchFlags;
use rustix::process::Signal;
use tempfile::TempDir;
use test_assert::{assert_err, assert_ok, assert_same_elements, assert_some, assert_that, hint};
use wmonad_comp::log::{Draft, Level, Value};
use wmonad_test_support::binary::{Binary, START_DEADLINE, wayland_socket};
use wmonad_test_support::clock::Budget;
use wmonad_test_support::control::Control;
use wmonad_test_support::fs::watch_folder;
use wmonad_test_support::log::{field, read_session_log, session_log_file};
use wmonad_test_support::process::status_mask;
use wmonad_test_support::socket::{listen_at, short_temp_dir};
use wmonad_test_support::xvfb::{Xvfb, is_clipboard_error};

/// How long each wait of a test may take: a reply, the WM's masks, a
/// handler or an exit. Each takes well under a second. A test waits at
/// most four times, 24 s in all. That is below the 30 s after which
/// nextest ends a `waits_` test (`.config/nextest.toml`: a slow period of
/// 10 s, ended after 3), so a stall reports its own reason. A test whose
/// start can take seconds ([`START_DEADLINE`]), such as a headless start
/// or the nested session's on Xvfb, cuts each of its waits to what is left
/// of its [`Budget`] instead, so its waits end below the 30 s too.
const WAIT: Duration = Duration::from_secs(6);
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
    let budget = Budget::start();
    let mut run = MaskingWm::start(None);
    run.compositor.socket(budget.up_to(START_DEADLINE));
    let (blocked, ignored) = run.masks(budget.up_to(WAIT));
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
    fn masks(&mut self, wait: Duration) -> (u64, u64) {
        let file = &self.file;
        self.compositor
            .wait_on_watch(wait, &self.watch, || masks_from(file))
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

/// A hung compositor: its nested host is a socket of the test's own
/// that takes the connection and never answers. The compositor hangs
/// in the window's setup, before it makes its sockets and before its
/// event loop ever runs, so a signal only runs its handler and never
/// reaches the teardown. [`Binary::host_connected`] on the host waits
/// until it hangs there.
#[track_caller]
fn hung_compositor() -> (Binary, TempDir, UnixListener) {
    let scratch = short_temp_dir();
    let host = scratch.path().join("silent-host");
    // The kernel takes a connection into the backlog without an
    // accept, and nothing ever reads or writes on it.
    let listener = assert_ok!("the silent host's socket", listen_at(&host));
    let compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command
            .arg("--nested")
            .env("WAYLAND_DISPLAY", &host)
            .env_remove("DISPLAY")
            .env("XDG_STATE_HOME", scratch.path().join("state"));
    });
    (compositor, scratch, listener)
}

/// A nested start held in its window's setup has made neither of its
/// sockets: they appear only once the event loop that answers them
/// runs, so a client that sees one is never left waiting on the
/// window (#694). The positive control is the running nested session's
/// test below, which sees both.
#[test]
fn waits_a_held_nested_start_has_no_socket_yet() {
    let (mut compositor, _scratch, host) = hung_compositor();
    compositor.host_connected(&host, WAIT);
    assert_eq!(
        compositor.sockets(),
        Vec::<PathBuf>::new(),
        "the sockets of a nested start held at its host"
    );
}

/// Two SIGINTs end a hung session at once with status 130: the
/// first arms the forced exit, and the second takes it.
#[test]
fn waits_two_sigints_end_a_hung_session_with_130() {
    let (mut compositor, _scratch, host) = hung_compositor();
    compositor.host_connected(&host, WAIT);
    let exited = compositor
        .signal_handled(Signal::INT, WAIT)
        .unwrap_or_else(|err| panic!("the first SIGINT to the hung compositor: {err}"));
    assert!(!exited, "the hung compositor exited after the first SIGINT");
    compositor
        .signal(Signal::INT)
        .unwrap_or_else(|err| panic!("sending the second SIGINT to the hung compositor: {err}"));
    let status = assert_some(
        &hint!("the hung compositor's exit, within the deadline, after two SIGINTs")
            .with(compositor.stderr()),
        compositor.exited_within(WAIT),
    );
    assert_that(
        &hint!("the hung compositor's exit status after two SIGINTs"),
        &hint!("130, which is 128 plus SIGINT's 2"),
        &status,
        |status| status.code() == Some(130),
    );
}

/// A SIGINT after a SIGTERM leaves a hung session running: SIGTERM
/// does not arm the forced exit, so the SIGINT only arms it. Only
/// SIGKILL ends it here.
#[test]
fn waits_sigterm_then_sigint_leaves_a_hung_session_running() {
    let (mut compositor, _scratch, host) = hung_compositor();
    compositor.host_connected(&host, WAIT);
    let term_exited = compositor
        .signal_handled(Signal::TERM, WAIT)
        .unwrap_or_else(|err| panic!("the SIGTERM to the hung compositor: {err}"));
    assert!(!term_exited, "the hung compositor exited after SIGTERM");
    let int_exited = compositor
        .signal_handled(Signal::INT, WAIT)
        .unwrap_or_else(|err| panic!("the SIGINT to the hung compositor: {err}"));
    assert!(
        !int_exited,
        "the hung compositor exited after SIGINT following SIGTERM"
    );
    kill_a_hung_compositor(&mut compositor);
}

/// Two SIGTERMs leave a hung session running: SIGTERM never forces
/// the exit, so only SIGKILL ends it here.
#[test]
fn waits_two_sigterms_leave_a_hung_session_running() {
    two_signals_leave_a_hung_session_running("SIGTERM", Signal::TERM);
}

/// Two SIGHUPs leave a hung session running: SIGHUP never forces
/// the exit, so only SIGKILL ends it here.
#[test]
fn waits_two_sighups_leave_a_hung_session_running() {
    two_signals_leave_a_hung_session_running("SIGHUP", Signal::HUP);
}

/// Send `signal` twice to a hung compositor, waiting until each
/// handler has run, and check it still runs. Then end it with
/// SIGKILL, which needs no handler.
#[track_caller]
fn two_signals_leave_a_hung_session_running(name: &str, signal: Signal) {
    let (mut compositor, _scratch, host) = hung_compositor();
    compositor.host_connected(&host, WAIT);
    for _ in 0..2 {
        let exited = compositor
            .signal_handled(signal, WAIT)
            .unwrap_or_else(|err| panic!("the {name} to the hung compositor: {err}"));
        assert!(!exited, "the hung compositor exited after {name}");
    }
    kill_a_hung_compositor(&mut compositor);
}

/// End a hung compositor with SIGKILL, which needs no handler, and
/// check it died of signal 9.
#[track_caller]
fn kill_a_hung_compositor(compositor: &mut Binary) {
    compositor
        .signal(Signal::KILL)
        .unwrap_or_else(|err| panic!("sending SIGKILL to the hung compositor: {err}"));
    let status = assert_some(
        &hint!("the hung compositor's exit, within the deadline, after SIGKILL")
            .with(compositor.stderr()),
        compositor.exited_within(WAIT),
    );
    assert_that(
        &hint!("the hung compositor's exit after SIGKILL"),
        &hint!("death by signal 9"),
        &status,
        |status| status.signal() == Some(9),
    );
}

/// A signal the parent left ignored stays ignored: SIGHUP does not end
/// the session, and the WM starts with SIGHUP still ignored. SIGTERM,
/// which the parent did not ignore, still ends the session cleanly.
#[test]
fn waits_a_sighup_the_parent_ignored_stays_ignored() {
    let budget = Budget::start();
    let mut run = MaskingWm::start(Some("trap '' HUP"));
    let path = run.compositor.socket(budget.up_to(START_DEADLINE));
    let (_, ignored) = run.masks(budget.up_to(WAIT));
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
    let state = run.compositor.ask_waiting(
        &mut control,
        r#"{"request":"dump-state"}"#,
        budget.up_to(WAIT),
        Budget::exit(WAIT),
        String::new,
    );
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
        budget.up_to(WAIT),
    );
}

/// SIGTERM ends a running nested session, in a window on Xvfb, as the
/// quit chord does: it exits 0, and its control socket is gone. The
/// sockets appear only once the window is open and the event loop that
/// answers them runs, so the test waits out the start on the control
/// socket, and its first request is answered at once.
///
/// The session file then ends with the record that the session ends on
/// SIGTERM, and last the teardown's record that the control socket was
/// removed. Between them come only winit's clipboard errors, from the
/// loop's last turn: Xvfb owns no selection.
#[test]
fn waits_on_x11_sigterm_ends_a_running_nested_session_with_its_records_last() {
    let budget = Budget::start();
    let xvfb = Xvfb::start(budget.up_to(WAIT));
    let scratch = assert_ok!("a scratch folder", tempfile::tempdir());
    let state = scratch.path().join("state");
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command
            .arg("--nested")
            .env("DISPLAY", xvfb.display())
            .env("XDG_STATE_HOME", &state)
            .env("LIBGL_ALWAYS_SOFTWARE", "1");
    });

    let path = compositor.socket(budget.up_to(START_DEADLINE));
    assert_same_elements(
        &hint!("a running nested session's Wayland and control sockets"),
        &[wayland_socket(&path), path.clone()],
        &compositor.sockets(),
    );
    let mut control = Control::connect(&path);
    let reply = compositor.ask_waiting(
        &mut control,
        r#"{"request":"dump-state"}"#,
        budget.up_to(WAIT),
        Budget::exit(WAIT),
        String::new,
    );
    assert_eq!(reply["reply"], "dump-state", "the running session's reply");
    compositor
        .signal(Signal::TERM)
        .unwrap_or_else(|err| panic!("sending SIGTERM to the compositor: {err}"));
    check_ended(
        "SIGTERM, nested on Xvfb",
        &mut compositor,
        &path,
        budget.up_to(WAIT),
    );

    let records = read_session_log(&session_log_file(&state));
    let ending = "ending the session on a signal";
    assert_eq!(
        records
            .iter()
            .filter(|draft| draft.message == ending)
            .count(),
        1,
        "the records that the session ends on a signal, of {records:?}"
    );
    let from = assert_some!(
        "the record that the session ends on a signal",
        records.iter().position(|draft| draft.message == ending)
    );
    let tail = &records[from..];
    let signal = Value::Text("SIGTERM".to_owned());
    let socket = Value::Text(path.display().to_string());
    assert_eq!(
        (summary(&tail[0]), tail.last().map(summary)),
        (
            (Level::Info, ending, Some(&signal)),
            Some((Level::Info, "control socket removed", Some(&socket)))
        ),
        "the first and the last record from the signal on, of {tail:?}"
    );
    let between: Vec<_> = tail[1..tail.len() - 1]
        .iter()
        .filter(|draft| !is_clipboard_error(draft))
        .map(summary)
        .collect();
    assert_eq!(
        between,
        Vec::new(),
        "the records between the signal's and the socket's, but winit's clipboard errors"
    );
}

/// The level, the message and the `signal` or `path` field of `draft`.
fn summary(draft: &Draft) -> (Level, &str, Option<&Value>) {
    let value = field(draft, "signal").or_else(|| field(draft, "path"));
    (draft.level, draft.message.as_str(), value)
}

/// Start the headless compositor, send `signal` to it, and check it
/// exits cleanly with its socket removed.
#[track_caller]
fn signal_ends_the_session(name: &str, signal: Signal) {
    let budget = Budget::start();
    let (mut compositor, path) = Binary::headless(env!("CARGO_BIN_EXE_wmonad-compositor"), &budget);
    compositor
        .signal(signal)
        .unwrap_or_else(|err| panic!("sending {name} to the compositor: {err}"));
    check_ended(name, &mut compositor, &path, budget.up_to(WAIT));
}

/// Check that `compositor`, ended by `name`, exits cleanly within
/// `wait` and leaves no socket at `path`.
#[track_caller]
fn check_ended(name: &str, compositor: &mut Binary, path: &std::path::Path, wait: Duration) {
    let exited = compositor.exited_within(wait);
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
