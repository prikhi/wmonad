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
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use serde_json::json;
use test_assert::assert_that;
use wmonad_test_support::control::Control;
use wmonad_test_support::fs::make_dir;
use wmonad_test_support::process::{Running, readable};

/// How long the compositor may take to listen, and then to answer. Far
/// above a normal start, and below the harness's own timeout, so a stall
/// reports itself.
const LISTEN_DEADLINE: Duration = Duration::from_secs(30);

/// How long one wait on the watch lasts before the test checks that the
/// compositor still runs.
const CHECK_EVERY: Duration = Duration::from_millis(200);

/// Wait until a socket file appears in `dir`, which `watch` watches for
/// created and renamed files, and return its path. Fails at the deadline,
/// naming every file it saw, or as soon as the compositor exits, with its
/// status and what it wrote to `stderr_file`.
#[track_caller]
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
        if readable(watch, left.min(CHECK_EVERY)) {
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
    make_dir(&dir, 0o700);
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
    let mut running = Running::new(child);

    let path = wait_for_socket(&watch, &dir, &mut running, &stderr_file);
    let mut control = Control::connect(&path);
    let reply = control.ask_waiting(r#"{"request":"quit"}"#, LISTEN_DEADLINE);
    assert_eq!(reply, json!({"reply": "quit"}));

    let status = running.wait().expect("wait for the compositor");
    assert_that!(
        "the compositor's exit status after a quit request",
        "a success",
        &status,
        ExitStatus::success
    );
    assert_that!(
        "the socket's path after the compositor exits",
        "a path that does not exist",
        &path,
        |path| !path.exists()
    );
}
