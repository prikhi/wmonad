//! The real compositor binary, headless, ended by a quit request on its
//! control socket. The test reads no log: it waits for the socket where the
//! code puts it, `$XDG_RUNTIME_DIR/wmonad/<display>.sock`, in a runtime
//! directory it owns. The in-process tests of `wmonad-comp` read the log
//! records.

#![expect(
    clippy::expect_used,
    reason = "the socket wait is test code and should fail loudly"
)]

use std::ffi::OsString;
use std::fs::DirBuilder;
use std::io::{BufRead, BufReader, Write};
use std::mem::MaybeUninit;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

/// How long the compositor may take to listen. Far above a normal start,
/// and below the harness's own timeout, so a stall reports itself.
const LISTEN_DEADLINE: Duration = Duration::from_secs(30);

/// A running compositor, killed if the test ends before it exits.
struct Running(Option<Child>);

impl Running {
    /// The exit status, if the compositor has exited.
    fn exited(&mut self) -> Option<ExitStatus> {
        self.0
            .as_mut()
            .and_then(|child| child.try_wait().ok().flatten())
    }

    fn wait(&mut self) -> std::io::Result<ExitStatus> {
        self.0.take().map_or_else(
            || Err(std::io::Error::other("already waited for")),
            |mut child| child.wait(),
        )
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            // The test is already failing, so a failed cleanup adds nothing.
            child.kill().ok();
            child.wait().ok();
        }
    }
}

/// How long one wait on the watch lasts before the test checks that the
/// compositor still runs.
const CHECK_EVERY: Duration = Duration::from_millis(200);

/// Wait until a socket file appears in `dir`, which `watch` watches for
/// created and renamed files, and return its path. Fails at the deadline,
/// naming every
/// file it saw, or as soon as the compositor exits, with its status and
/// what it wrote to `stderr_file`.
fn wait_for_socket(
    watch: &impl rustix::fd::AsFd,
    dir: &Path,
    running: &mut Running,
    stderr_file: &Path,
) -> PathBuf {
    let deadline = Instant::now() + LISTEN_DEADLINE;
    let mut seen: Vec<OsString> = Vec::new();
    let mut buf = [MaybeUninit::uninit(); 4096];
    loop {
        // A socket made before the watch began is found here too.
        if let Some(socket) = std::fs::read_dir(dir)
            .expect("read the control directory")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "sock"))
        {
            return socket;
        }
        if let Some(status) = running.exited() {
            panic!(
                "the compositor exited ({status}) before it listened; its stderr:\n{}",
                std::fs::read_to_string(stderr_file).unwrap_or_default()
            );
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(
            !left.is_zero(),
            "no control socket in {} after {LISTEN_DEADLINE:?}; files created: {seen:?}",
            dir.display()
        );
        let left = left.min(CHECK_EVERY);
        let timeout = Timespec {
            tv_sec: i64::try_from(left.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: i64::from(left.subsec_nanos()),
        };
        let mut fds = [PollFd::new(watch, PollFlags::IN)];
        poll(&mut fds, Some(&timeout)).expect("poll the watch");
        if fds[0].revents().contains(PollFlags::IN) {
            let mut events = inotify::Reader::new(watch, &mut buf);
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

#[test]
fn waits_control_quit_ends_the_session_and_removes_the_socket() {
    let runtime = tempfile::tempdir().expect("runtime dir");
    // The compositor accepts a private directory that exists, so the test
    // can watch it before the compositor starts.
    let dir = runtime.path().join("wmonad");
    DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("control dir");
    let stderr_file = runtime.path().join("compositor.stderr");
    let watch = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).expect("inotify");
    inotify::add_watch(&watch, &dir, WatchFlags::CREATE | WatchFlags::MOVED_TO)
        .expect("watch the control dir");
    let child = Command::new(env!("CARGO_BIN_EXE_wmonad-compositor"))
        .args(["--headless", "1"])
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("WMONAD_LOG", "info")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&stderr_file).expect("stderr file"))
        .spawn()
        .expect("spawn the compositor");
    let mut running = Running(Some(child));

    let path = wait_for_socket(&watch, &dir, &mut running, &stderr_file);
    let mut control = UnixStream::connect(&path).expect("connect");
    control
        .write_all(b"{\"request\":\"quit\"}\n")
        .expect("write");
    let mut reply = String::new();
    BufReader::new(&control)
        .read_line(&mut reply)
        .expect("read the reply");
    assert_eq!(reply.trim(), r#"{"reply":"quit"}"#);

    let status = running.wait().expect("wait for the compositor");
    assert!(status.success(), "{status}");
    assert!(!path.exists(), "the socket is removed on exit");
}
