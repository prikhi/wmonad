//! The compositor's binary, run headless in a runtime folder of its own,
//! and the wait for its control socket.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use rustix::fs::inotify;

use crate::control::WatchedRuntime;
use crate::process::{Running, readable};

/// How long one wait on the watch lasts before the wait checks that the
/// compositor still runs.
const CHECK_EVERY: Duration = Duration::from_millis(200);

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

    /// Wait up to `wait` until a socket file appears in the control folder,
    /// and return its path.
    ///
    /// # Panics
    ///
    /// At the deadline, naming every file it saw, or as soon as the
    /// compositor exits, with its status and its stderr.
    #[track_caller]
    pub fn socket(&mut self, wait: Duration) -> PathBuf {
        let deadline = Instant::now() + wait;
        let mut seen: Vec<OsString> = Vec::new();
        let mut buf = [MaybeUninit::uninit(); 4096];
        loop {
            // A socket made before the watch began is found here too.
            if let Some(socket) = socket_in(&self.folders.dir) {
                return socket;
            }
            if let Some(status) = self.running.exited() {
                panic!(
                    "the compositor exited ({status}) before it listened; its stderr:\n{}",
                    self.stderr()
                );
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "no control socket in {} after {wait:?}; files created: {seen:?}",
                self.folders.dir.display()
            );
            if readable(&self.folders.watch, left.min(CHECK_EVERY)) {
                let mut events = inotify::Reader::new(&self.folders.watch, &mut buf);
                while let Ok(event) = events.next() {
                    seen.extend(
                        event
                            .file_name()
                            .map(|name| OsString::from(name.to_string_lossy().into_owned())),
                    );
                }
            }
        }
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

    /// The compositor's exit status once it exits, waiting up to `wait` for
    /// it; none while it still runs then.
    pub fn exited_within(&mut self, wait: Duration) -> Option<ExitStatus> {
        self.running.exited_within(wait)
    }

    /// Wait for the compositor to exit.
    ///
    /// # Errors
    ///
    /// If the wait fails, or the compositor was already waited for.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.running.wait()
    }

    /// What the compositor wrote to its stderr so far, for a failure's
    /// message.
    #[must_use]
    pub fn stderr(&self) -> String {
        std::fs::read_to_string(&self.stderr_file).unwrap_or_default()
    }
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
