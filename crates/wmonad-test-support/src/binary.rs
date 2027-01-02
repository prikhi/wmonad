//! The compositor's binary, run headless in a runtime folder of its own,
//! and the waits on inotify watches for files that appear.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::unix::fs::FileTypeExt as _;
use std::os::unix::io::AsFd;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::time::Duration;

use crate::clock::{Budget, RealDeadline};

use rustix::fs::inotify;

use serde_json::Value;
use test_assert::{Hint, assert_exactly, assert_exit, assert_ok, assert_some, assert_that, hint};

use crate::client::Client;
use crate::control::{Control, WatchedRuntime};
use crate::process::{Running, cleared_command, readable, stdout_text};

/// How long one wait on the watch lasts before the wait checks that the
/// compositor still runs.
const CHECK_EVERY: Duration = Duration::from_millis(200);

/// How long a test waits for a compositor binary's control socket to
/// appear after its start: the start's own deadline, in place of a
/// test's step wait.
///
/// The socket appears only once the event loop that answers it runs, so
/// the wait takes the whole start, headless or nested. A headless start
/// takes well under a second. A nested compositor's start takes
/// several seconds when its window and Mesa's software renderer start on
/// a busy machine (7.8 s in one CI run, #694). A test cuts it to what is
/// left of its [`Budget`](crate::clock::Budget), with its other waits, so
/// a start that never ends fails with the compositor's stderr before
/// nextest ends the test.
pub const START_DEADLINE: Duration = Duration::from_secs(20);

/// A compositor binary that runs with a fresh runtime folder, its log at
/// `info` and its stderr in a file.
///
/// It runs under `setpriv --pdeathsig KILL`, as a fake WM does, so the
/// kernel kills it when the thread that started it ends, even when the
/// test is killed, and with it any fake WM it started
/// ([`FakeWmProgram::command_under_child`](crate::wm::FakeWmProgram::command_under_child)).
/// Start it from the test's own thread.
#[derive(Debug)]
pub struct Binary {
    /// The compositor, killed if the test ends before it exits.
    running: Running,
    /// The runtime folder and its watched control folder, removed with
    /// this.
    folders: WatchedRuntime,
    /// The file the compositor's stderr goes to.
    stderr_file: PathBuf,
}

impl Binary {
    /// Run `program`, the compositor binary, with the arguments and the
    /// environment that `set_up` adds to its command, and no stdin or
    /// stdout. Its log is at `info` and it has no `WAYLAND_DISPLAY`,
    /// unless `set_up` sets them, as for a host's socket; its runtime
    /// folder is always its own.
    ///
    /// # Panics
    ///
    /// If the runtime folder, the watch or the compositor cannot start.
    #[must_use]
    #[track_caller]
    pub fn spawn(program: impl AsRef<OsStr>, set_up: impl FnOnce(&mut Command)) -> Self {
        let folders = WatchedRuntime::new();
        let stderr_file = folders.runtime.path().join("compositor.stderr");
        let mut command = Command::new("setpriv");
        command
            .args(["--pdeathsig", "KILL", "--"])
            .arg(program)
            .env("WMONAD_LOG", "info")
            .env_remove("WAYLAND_DISPLAY");
        set_up(&mut command);
        let child = command
            .env("XDG_RUNTIME_DIR", folders.runtime.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(File::create(&stderr_file).expect("make the stderr file"))
            .spawn()
            .expect("spawn the compositor");
        Self {
            running: Running::new(child),
            folders,
            stderr_file,
        }
    }

    /// Run `program`, the compositor binary, with one headless output, as
    /// [`spawn`](Self::spawn) does, and wait for its control socket up to
    /// [`START_DEADLINE`], cut to what is left of `budget`. Returns the
    /// compositor and the socket's path.
    ///
    /// # Panics
    ///
    /// As [`spawn`](Self::spawn) and [`socket`](Self::socket) do.
    #[must_use]
    #[track_caller]
    pub fn headless(program: impl AsRef<OsStr>, budget: &Budget) -> (Self, PathBuf) {
        let mut compositor = Self::spawn(program, |command| {
            command.args(["--headless", "1"]);
        });
        let socket = compositor.socket(budget.up_to(START_DEADLINE));
        (compositor, socket)
    }

    /// Wait up to `wait` until a socket file appears in the control folder,
    /// and return its path.
    ///
    /// # Panics
    ///
    /// At the deadline, naming the files in the control folder and its
    /// stderr, or as soon as the compositor exits, with its status and
    /// its stderr.
    #[track_caller]
    pub fn socket(&mut self, wait: Duration) -> PathBuf {
        let dir = self.folders.dir.clone();
        // A socket made before the watch began is found here too.
        wait_for_watch(
            wait,
            &self.folders.watch,
            &mut self.running,
            &self.stderr_file,
            || {
                socket_in(&dir).ok_or_else(|| {
                    format!(
                        "no control socket in {}; files present: {:?}",
                        dir.display(),
                        file_names(&dir)
                    )
                })
            },
        )
    }

    /// Wait up to `wait` until `host`, the listening socket that this
    /// compositor was told is its host display, holds a connection: the
    /// compositor has started to open its window there. A test's host
    /// that never accepts holds the compositor in its window's setup.
    ///
    /// # Panics
    ///
    /// At the deadline, with the compositor's stderr, or as soon as the
    /// compositor exits, with its status and its stderr.
    #[track_caller]
    pub fn host_connected(&mut self, host: &UnixListener, wait: Duration) {
        wait_until(
            wait,
            &mut self.running,
            &self.stderr_file,
            || {
                if readable(host, Duration::ZERO) {
                    Ok(())
                } else {
                    Err("the host holds no connection from the compositor".to_owned())
                }
            },
            |left| {
                readable(host, left.min(CHECK_EVERY));
            },
        );
    }

    /// The socket files in the compositor's runtime folder and in its
    /// control folder, in no order: its Wayland socket and its control
    /// socket, once it made them.
    ///
    /// # Panics
    ///
    /// If either folder cannot be read.
    #[must_use]
    #[track_caller]
    pub fn sockets(&self) -> Vec<PathBuf> {
        [self.folders.runtime.path(), self.folders.dir.as_path()]
            .into_iter()
            .flat_map(|dir| std::fs::read_dir(dir).expect("read a folder of the compositor's"))
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_socket()))
            .map(|entry| entry.path())
            .collect()
    }

    /// Wait up to `wait` for `check` to succeed, polling `watch`
    /// between checks and draining its events. `check` says what a
    /// not-yet-success leaves, for the deadline's message.
    ///
    /// # Panics
    ///
    /// As soon as the compositor exits, with its status and its
    /// stderr. At the deadline, with what `check` last left and its
    /// stderr.
    #[track_caller]
    pub fn wait_on_watch<T>(
        &mut self,
        wait: Duration,
        watch: &impl AsFd,
        check: impl FnMut() -> Result<T, String>,
    ) -> T {
        wait_for_watch(wait, watch, &mut self.running, &self.stderr_file, check)
    }

    /// Send `signal` to the compositor.
    ///
    /// # Errors
    ///
    /// If the compositor was already waited for, or sending the signal
    /// fails.
    pub fn signal(&mut self, signal: rustix::process::Signal) -> io::Result<()> {
        self.running.signal(signal)
    }

    /// Send `signal` to the compositor, and wait up to `wait` as
    /// [`Running::signal_handled`] does, which holds only while the
    /// compositor's main thread sleeps outside its event loop, as in a
    /// hung start. The result is true when it has exited, false when
    /// the handler returned.
    ///
    /// # Errors
    ///
    /// If sending the signal fails, or the deadline passes.
    pub fn signal_handled(
        &mut self,
        signal: rustix::process::Signal,
        wait: Duration,
    ) -> io::Result<bool> {
        self.running.signal_handled(signal, wait)
    }

    /// The compositor's exit status once it exits, waiting up to `wait` for
    /// it; none while it still runs then.
    pub fn exited_within(&mut self, wait: Duration) -> Option<ExitStatus> {
        self.running.exited_within(wait)
    }

    /// Wait up to `wait` for the compositor to exit, and check its
    /// status with `check`. `context` adds words such as "after two
    /// SIGINTs" to each failure's message. `expected` is the caller's
    /// words for the status `check` takes.
    ///
    /// # Panics
    ///
    /// At the deadline, or when the status fails `check`, with
    /// `context`, `expected` and the compositor's stderr.
    #[track_caller]
    pub fn assert_exit_with(
        &mut self,
        wait: Duration,
        context: &str,
        expected: &Hint,
        check: impl FnOnce(&ExitStatus) -> bool,
    ) {
        let exited = self.exited_within(wait);
        let status = assert_some(
            &hint!("the compositor's exit within the wait")
                .with(context)
                .with(expected)
                .with(self.stderr()),
            exited,
        );
        assert_that(
            &hint!("the compositor's exit status")
                .with(context)
                .with(self.stderr()),
            expected,
            &status,
            check,
        );
    }

    /// Wait up to `wait` for the compositor to exit, and check that it
    /// exits successfully. `context` adds words such as "after quit" to
    /// each failure's message.
    ///
    /// # Panics
    ///
    /// At the deadline, or when it exits other than successfully, with
    /// `context` and its stderr.
    #[track_caller]
    pub fn assert_clean_exit(&mut self, wait: Duration, context: &str) {
        self.assert_exit_with(wait, context, &hint!("success"), ExitStatus::success);
    }

    /// Wait for the compositor to exit.
    ///
    /// # Errors
    ///
    /// If the wait fails, or the compositor was already waited for.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.running.wait()
    }

    /// Send `line` on `control` to this compositor and return its reply,
    /// waiting up to `wait` for it.
    ///
    /// # Panics
    ///
    /// At the deadline, or when the compositor closes the connection,
    /// with the compositor's state and its stderr, after waiting up to
    /// `exit_wait` for it to exit and say why. `extra` adds what the
    /// caller knows after its stderr, such as a host's stderr; an empty
    /// string adds nothing.
    #[track_caller]
    pub fn ask_waiting(
        &mut self,
        control: &mut Control,
        line: &str,
        wait: Duration,
        exit_wait: Duration,
        extra: impl FnOnce() -> String,
    ) -> Value {
        self.with_failure_report(exit_wait, extra, || control.ask_waiting(line, wait))
    }

    /// A Wayland client of this compositor whose socket is at `path`,
    /// once it has seen the globals, waiting up to `wait` for the first
    /// roundtrip.
    ///
    /// # Panics
    ///
    /// At the deadline, or when the connection fails, with the
    /// compositor's state and its stderr, after waiting up to `exit_wait`
    /// for it to exit and say why. `extra` adds what the caller knows
    /// after its stderr; an empty string adds nothing.
    #[must_use]
    #[track_caller]
    pub fn connect_waiting(
        &mut self,
        path: &Path,
        wait: Duration,
        exit_wait: Duration,
        extra: impl FnOnce() -> String,
    ) -> Client {
        self.with_failure_report(exit_wait, extra, || Client::connect_to_waiting(path, wait))
    }

    /// Run `wmonad msg` with `args` against this compositor, and return
    /// the one JSON line it prints on stdout.
    ///
    /// The client runs with the environment it reads: `PATH`, as the
    /// test's, holding the front door, an absolute `XDG_RUNTIME_DIR` of
    /// this compositor's runtime folder, and `WAYLAND_DISPLAY` naming
    /// `socket`'s display, so it finds this compositor's control socket.
    /// The run is ended after `wait`; the client itself gives up after
    /// five seconds.
    ///
    /// # Panics
    ///
    /// At the deadline, when `wmonad` cannot start, exits other than 0,
    /// prints anything but one line, or prints a line that is not JSON,
    /// with this compositor's state and its stderr.
    #[must_use]
    #[track_caller]
    pub fn msg(&mut self, socket: &Path, args: &[&str], wait: Duration) -> Value {
        let (runtime, display) = self.msg_target(socket);
        self.with_failure_report(Duration::ZERO, String::new, || {
            msg_reply(&runtime, &display, args, wait)
        })
    }

    /// Run `wmonad msg` with `args` against this compositor, and return
    /// what it wrote: its exit status, its stdout and its stderr.
    ///
    /// Unlike [`Self::msg`], it judges nothing about the exit code, so
    /// a call the compositor refuses comes back as its exit 1 and the
    /// refusal it printed, for the caller to check.
    ///
    /// # Panics
    ///
    /// At the deadline, or when `wmonad` cannot start, with this
    /// compositor's state and its stderr.
    #[must_use]
    #[track_caller]
    pub fn msg_output(&mut self, socket: &Path, args: &[&str], wait: Duration) -> Output {
        let (runtime, display) = self.msg_target(socket);
        self.with_failure_report(Duration::ZERO, String::new, || {
            run_msg(&runtime, &display, args, wait)
        })
    }

    /// The runtime folder and the display `wmonad msg` reads for
    /// `socket`.
    ///
    /// # Panics
    ///
    /// When `socket` has no display name.
    #[track_caller]
    fn msg_target(&self, socket: &Path) -> (PathBuf, String) {
        let display = socket
            .file_stem()
            .and_then(OsStr::to_str)
            .expect("the control socket's display")
            .to_owned();
        (self.folders.runtime.path().to_owned(), display)
    }

    /// Run `work`, a wait on this compositor with a deadline of its own,
    /// such as [`Client::roundtrip_within`], and return what it returns.
    ///
    /// # Panics
    ///
    /// When `work` panics: with its message, then this compositor's
    /// state and its stderr, after waiting up to `exit_wait` for it to
    /// exit and say why, then `extra`, such as how far the test got; an
    /// empty string adds nothing.
    #[track_caller]
    pub fn with_failure_report<T>(
        &mut self,
        exit_wait: Duration,
        extra: impl FnOnce() -> String,
        work: impl FnOnce() -> T,
    ) -> T {
        // A match, not a closure: the panic names the test's line.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
            Ok(value) => value,
            Err(payload) => {
                let report = self.failure_report(exit_wait, extra);
                panic!("{}\n{report}", panic_message(payload.as_ref()))
            }
        }
    }

    /// The report for a wait that failed: whether this compositor still
    /// runs or went away, with its stderr, after waiting up to
    /// `exit_wait` for it to exit and say why, plus `extra`.
    fn failure_report(&mut self, exit_wait: Duration, extra: impl FnOnce() -> String) -> String {
        let how = self.exited_within(exit_wait).map_or_else(
            || "still runs".to_owned(),
            |status| format!("went away ({status})"),
        );
        let mut report = format!("the compositor {how}; its stderr:\n{}", self.stderr());
        let extra = extra();
        if !extra.is_empty() {
            report.push('\n');
            report.push_str(&extra);
        }
        report
    }

    /// What the compositor wrote to its stderr so far, for a failure's
    /// message.
    #[must_use]
    pub fn stderr(&self) -> String {
        stderr_text(&self.stderr_file)
    }
}

/// Run `wmonad msg` with `args` in `runtime`, naming `display`, and
/// return what it wrote, judging nothing about its exit code.
///
/// # Panics
///
/// At the deadline, or when `wmonad` cannot start. As [`Binary::msg`],
/// without the compositor's state and stderr.
#[track_caller]
fn run_msg(runtime: &Path, display: &str, args: &[&str], wait: Duration) -> Output {
    let mut command = cleared_command("wmonad");
    command
        .args(args)
        .env("XDG_RUNTIME_DIR", runtime)
        .env("WAYLAND_DISPLAY", display);
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run wmonad msg");
    Running::new(child).output_within(wait)
}

/// Run `wmonad msg` with `args` in `runtime`, naming `display`, and
/// return the one JSON line it prints on stdout.
///
/// # Panics
///
/// As [`Binary::msg`], without the compositor's state and stderr.
#[track_caller]
fn msg_reply(runtime: &Path, display: &str, args: &[&str], wait: Duration) -> Value {
    let output = run_msg(runtime, display, args, wait);
    let hint = hint!("the output of `wmonad msg`").with(args.join(" "));
    assert_exit(&hint, 0, &output);
    let stdout = stdout_text(&output);
    let [line] = assert_exactly(&hint, stdout.lines());
    assert_ok(&hint, serde_json::from_str::<Value>(line))
}

/// The wait behind [`Binary::socket`] and [`Binary::wait_on_watch`]:
/// [`wait_until`], with a wait on `watch` that drains its events.
#[track_caller]
fn wait_for_watch<T>(
    wait: Duration,
    watch: &impl AsFd,
    running: &mut Running,
    stderr_file: &Path,
    check: impl FnMut() -> Result<T, String>,
) -> T {
    let mut buf = [MaybeUninit::uninit(); 4096];
    wait_until(wait, running, stderr_file, check, |left| {
        if readable(watch, left.min(CHECK_EVERY)) {
            let mut events = inotify::Reader::new(watch, &mut buf);
            while let Ok(_event) = events.next() {}
        }
    })
}

/// Wait up to `wait` for `check` to succeed: `check` first, then the
/// compositor's exit, then the deadline, then `block`, given the time
/// left, which waits for a change that `check` may see. A check that
/// succeeds wins over an exit seen at the same time.
#[track_caller]
fn wait_until<T>(
    wait: Duration,
    running: &mut Running,
    stderr_file: &Path,
    mut check: impl FnMut() -> Result<T, String>,
    mut block: impl FnMut(Duration),
) -> T {
    let deadline = RealDeadline::after(wait);
    let mut last_detail;
    loop {
        match check() {
            Ok(value) => return value,
            Err(detail) => last_detail = detail,
        }
        if let Some(status) = running.exited() {
            panic!(
                "the compositor exited ({status}) before the wait finished; its stderr:\n{}",
                stderr_text(stderr_file)
            );
        }
        let left = deadline.left();
        assert!(
            !left.is_zero(),
            "the wait timed out after {wait:?}: {last_detail}; its stderr:\n{}",
            stderr_text(stderr_file)
        );
        block(left);
    }
}

/// The file names in `dir`, for a wait's deadline message.
fn file_names(dir: &Path) -> Vec<OsString> {
    std::fs::read_dir(dir).map_or_default(|entries| {
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .collect()
    })
}

/// What was written to the stderr file, or nothing yet.
fn stderr_text(stderr_file: &Path) -> String {
    std::fs::read_to_string(stderr_file).unwrap_or_default()
}

/// The Wayland socket of the compositor whose control socket is
/// `control`, as [`Binary::socket`] returns it: in the runtime folder,
/// named as the control socket is without its extension.
///
/// # Panics
///
/// When `control` is not in a folder of a runtime folder, as the
/// compositor's control socket always is.
#[must_use]
#[track_caller]
pub fn wayland_socket(control: &Path) -> PathBuf {
    let runtime = control.parent().and_then(Path::parent);
    match runtime.zip(control.file_stem()) {
        Some((runtime, name)) => runtime.join(name),
        None => panic!(
            "the control socket {} has no runtime folder",
            control.display()
        ),
    }
}

/// The first socket file in `dir`.
#[track_caller]
fn socket_in(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .expect("read the control folder")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "sock"))
}

/// The message a panic carried: its text, or a note that it carried none.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
        })
        .unwrap_or_else(|| "the wait panicked with no message".to_owned())
}
