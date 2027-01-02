//! The helpers' own behavior, where the tests that use them would not
//! notice a fault: a deadline that never fires, a clock clone that does not
//! share its time, a key code off by one.

use std::io::{BufRead as _, BufReader, ErrorKind, Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use jiff::Timestamp;
use rustix::buffer::spare_capacity;
use rustix::event::{Timespec, epoll};
use rustix::fs::inotify::WatchFlags;
use serde_json::json;
use tempfile::TempDir;
use test_assert::{
    assert_contains, assert_err, assert_ok, assert_one, assert_same_elements, assert_some,
    assert_that, hint,
};
use wayland_client::protocol::{wl_display, wl_shm};
use wmonad_comp::clock::Clock as _;
use wmonad_comp::headless::Headless;
use wmonad_proto::frame;
use wmonad_proto::generated::log::{Level, LogDirective, LogFilterSet, LogRecord, Threshold};
use wmonad_proto::generated::outputs::{Connected, Rect};
use wmonad_proto::generated::session::{Command, Event, FRAME_CAP, ManageFinish, ManageStart};
use wmonad_proto::generated::windows::SetGeometry;
use wmonad_proto::wire::Framed;
use wmonad_test_support::binary::Binary;
use wmonad_test_support::client::Client;
use wmonad_test_support::clock::{Budget, EXIT_RESERVE, FakeClock, WAITS_BUDGET};
use wmonad_test_support::control::{Control, Fixture, WatchedRuntime};
use wmonad_test_support::fs::{held_fifo, make_dir, make_fifo, mode, watch_folder};
use wmonad_test_support::keys::{A, ENTER, Key, LEFT_CTRL, LEFT_META, LEFT_SHIFT, Q};
use wmonad_test_support::panic::{Caught, assert_place_inside, catching_place};
use wmonad_test_support::process::{
    Running, SignalRead, TEST_TZ, blocked_in, cleared_command, polling, signal_read, status_mask,
    this_thread, timespec,
};
use wmonad_test_support::socket::{
    check_socket_path, connect_at, listen_at, short_temp_dir, socket_path_too_long,
};
use wmonad_test_support::turns::{finished, finished_within, until_filled, until_filled_within};
use wmonad_test_support::wm::FakeWm;
use wmonad_test_support::wm::log::{filter_set, record};
use wmonad_test_support::wm::modes::{ModalWm, Mode, UNKNOWN_WINDOW};
use wmonad_test_support::wm::session::{closed, opened};

/// A control socket in a scratch folder that nothing has connected to yet.
struct Listening {
    /// The scratch folder, kept so that the socket's path stays.
    _dir: TempDir,
    path: PathBuf,
    listener: UnixListener,
}

impl Listening {
    fn start() -> Self {
        let dir = short_temp_dir();
        let path = dir.path().join("control.sock");
        let listener = assert_ok!("the listening socket", listen_at(&path));
        Self {
            _dir: dir,
            path,
            listener,
        }
    }

    /// A peer on its own thread: it takes one client, reads one request
    /// line, writes `answer` and closes. It returns the line it read.
    fn answering(&self, answer: &'static [u8]) -> JoinHandle<String> {
        let listener = assert_ok!("a second handle on the socket", self.listener.try_clone());
        std::thread::spawn(move || {
            let (stream, _) = assert_ok!("the client the peer takes", listener.accept());
            let mut line = String::new();
            assert_ok!(
                "the request the peer reads",
                BufReader::new(&stream).read_line(&mut line)
            );
            assert_ok!("the answer the peer writes", (&stream).write_all(answer));
            line
        })
    }
}

#[test]
fn short_temp_dir_is_directly_under_tmp_and_removed_with_it() {
    let first = short_temp_dir();
    let second = short_temp_dir();
    assert_eq!(first.path().parent(), Some(std::path::Path::new("/tmp")));
    assert_eq!(second.path().parent(), Some(std::path::Path::new("/tmp")));
    assert_ne!(first.path(), second.path());
    assert!(
        first
            .path()
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("wmonad-test-")),
        "the short folder's name: {}",
        first.path().display()
    );
    assert!(first.path().exists(), "the short folder exists");
    let path = first.path().to_owned();
    drop(first);
    assert!(!path.exists(), "the short folder is removed with it");
}

#[test]
fn check_socket_path_accepts_107_bytes_and_refuses_108_with_the_cap() {
    let at_cap = PathBuf::from(format!("/tmp/{}", "a".repeat(102)));
    assert_eq!(at_cap.as_os_str().len(), 107);
    assert_ok!("a path at the cap", check_socket_path(&at_cap));
    assert!(
        !socket_path_too_long(&at_cap),
        "a path at the cap is not too long"
    );
    let past_cap = PathBuf::from(format!("/tmp/{}", "a".repeat(103)));
    assert_eq!(past_cap.as_os_str().len(), 108);
    let err = assert_err!("a path past the cap", check_socket_path(&past_cap));
    assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err}");
    let message = err.to_string();
    assert_contains!("the cap message", &past_cap.display().to_string(), &message);
    assert_contains!("the cap message", "108 bytes", &message);
    assert_contains!("the cap message", "107-byte", &message);
    assert_contains!("the cap message", "sun_path holds 108 bytes", &message);
}

#[test]
fn socket_path_too_long_counts_bytes_not_characters() {
    // `é` is one character and two bytes. 100 `a` plus `é` is 107 bytes
    // and fits. 101 `a` plus `é` is 107 characters and 108 bytes, so it
    // does not fit.
    let fits = PathBuf::from(format!("/tmp/{}é", "a".repeat(100)));
    assert!(!socket_path_too_long(&fits), "107 bytes of path fit");
    let past = PathBuf::from(format!("/tmp/{}é", "a".repeat(101)));
    assert_eq!(past.as_os_str().len(), 108);
    assert!(socket_path_too_long(&past), "108 bytes of path do not fit");
    let err = assert_err!("a past-the-cap path in bytes", check_socket_path(&past));
    assert_contains!(
        "the cap message",
        &past.display().to_string(),
        &err.to_string()
    );
}

#[test]
fn waits_listen_at_and_connect_at_exchange_bytes_under_a_short_folder() {
    // The accept and the read block, so the exchange runs under the
    // test's own deadline, and says which step it reached.
    let step: Arc<Mutex<&'static str>> = Arc::new(Mutex::new("started"));
    let reached = Arc::clone(&step);
    let read = finished(
        "a byte exchange over a socket under a short folder",
        move || {
            let at = |name| *reached.lock().expect("the step") = name;
            let dir = short_temp_dir();
            let path = dir.path().join("wayland-test.sock");
            let listener = assert_ok!("the listening socket", listen_at(&path));
            at("listening");
            let mut stream = assert_ok!("the connection", connect_at(&path));
            at("connected");
            let (mut accepted, _) = assert_ok!("the accepted client", listener.accept());
            at("accepted");
            assert_ok!("the write", stream.write_all(b"hi"));
            at("written");
            let mut read = [0; 2];
            assert_ok!("the read", accepted.read_exact(&mut read));
            read
        },
        || format!("the last step reached: {}", step.lock().expect("the step")),
    );
    assert_eq!(read, *b"hi");
}

#[test]
fn a_fixture_s_and_a_watched_runtime_s_folders_are_directly_under_tmp() {
    // Every spawned or headless compositor's sockets live in one of these.
    let fixture = Fixture::new();
    assert_eq!(
        fixture.runtime.path().parent(),
        Some(std::path::Path::new("/tmp")),
        "the fixture's runtime folder: {}",
        fixture.runtime.path().display()
    );
    let watched = WatchedRuntime::new();
    assert_eq!(
        watched.runtime.path().parent(),
        Some(std::path::Path::new("/tmp")),
        "the watched runtime folder: {}",
        watched.runtime.path().display()
    );
}

#[test]
fn listen_at_and_connect_at_refuse_a_path_past_the_cap_before_the_kernel() {
    let dir = short_temp_dir();
    let path = dir.path().join("a".repeat(120)).with_extension("sock");
    assert!(socket_path_too_long(&path), "the test path is past the cap");
    let listened = assert_err!("listening past the cap", listen_at(&path));
    assert_contains!(
        "the cap message",
        &path.display().to_string(),
        &listened.to_string()
    );
    assert_contains!("the cap message", "107-byte", &listened.to_string());
    assert!(!path.exists(), "no socket file is made past the cap");
    // A connect to a socket that was never bound would fail on the
    // missing file, so the cap message proves the check came first.
    let connected = assert_err!("connecting past the cap", connect_at(&path));
    assert_contains!(
        "the cap message",
        &path.display().to_string(),
        &connected.to_string()
    );
    assert_contains!("the cap message", "107-byte", &connected.to_string());
}

#[test]
fn waits_a_bounded_exit_wait_returns_the_status_of_a_child_that_exits() {
    let child = std::process::Command::new("true").spawn();
    let mut running = Running::new(assert_ok!("start true", child));
    let status = assert_some!(
        "the exit of a child that exits at once",
        running.exited_within(Duration::from_secs(10))
    );
    assert!(status.success(), "{status}");
}

#[test]
fn waits_a_bounded_exit_wait_sees_a_child_exit_during_it() {
    let child = std::process::Command::new("cat")
        .stdin(std::process::Stdio::piped())
        .spawn();
    let mut child = assert_ok!("start cat", child);
    let stdin = child.stdin.take();
    let mut running = Running::new(child);
    let waiter = this_thread();
    let wait_over = Arc::new(AtomicBool::new(false));
    let closer = {
        let wait_over = Arc::clone(&wait_over);
        // Closing the pipe ends cat, and it closes only once the wait has
        // begun, or once a wait that never began has ended.
        std::thread::spawn(move || {
            while !polling(waiter) && !wait_over.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            drop(stdin);
        })
    };
    let exited = running.exited_within(Duration::from_secs(10));
    wait_over.store(true, Ordering::SeqCst);
    assert_ok!("the thread that closes cat's stdin", closer.join());
    let status = assert_some!(
        "the exit of cat, whose stdin closed during the wait",
        exited
    );
    assert!(status.success(), "{status}");
}

/// A `Running` child running `script` under `/bin/sh`, with no stdin
/// and stdout and stderr piped.
#[track_caller]
fn running_sh(script: &str) -> Running {
    let child = std::process::Command::new("/bin/sh")
        .args(["-c", script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    Running::new(assert_ok!("start the child", child))
}

#[test]
fn waits_output_within_returns_what_a_child_that_exits_wrote() {
    let mut running = running_sh(r"printf 'hello-out\n'; printf 'hello-err\n' >&2; exit 3");
    let output = running.output_within(Duration::from_secs(10));
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert_eq!(output.stdout, b"hello-out\n");
    assert_eq!(output.stderr, b"hello-err\n");
}

#[test]
fn waits_a_held_fifo_opens_to_read_at_once_and_its_read_ends_once_dropped() {
    let dir = assert_ok!("a folder for the FIFO", tempfile::tempdir());
    let path = dir.path().join("gate");
    let held = held_fifo(&path);
    // While the test holds it, a read would wait. With no writer held, the
    // read would see the end at once.
    let mut peek = assert_ok!(
        "open the held FIFO to read without waiting",
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(&path)
    );
    let waiting = peek.read(&mut [0; 1]);
    assert_eq!(
        waiting.map_err(|err| err.kind()),
        Err(ErrorKind::WouldBlock),
        "a read while the FIFO is held"
    );
    // A blocking open returns at once while the FIFO is held.
    let mut reader = assert_ok!("open the held FIFO to read", std::fs::File::open(&path));
    drop(held);
    let ended = assert_ok!(
        "the read once the FIFO was dropped",
        reader.read(&mut [0; 1])
    );
    assert_eq!(ended, 0, "the bytes the read after the drop saw");
}

#[test]
fn waits_output_within_ends_a_child_still_running_and_names_what_it_wrote() {
    // The child writes, then opens the FIFO and `exec`s `cat`, which
    // blocks on its stdin until the pipe closes. The test holds the
    // pipe open, so only the deadline ends it. Opening the FIFO for
    // reading waits until the child opens it for writing, after its
    // writes: the deadline starts only once the writes have happened.
    let dir = assert_ok!("a folder for the FIFO", tempfile::tempdir());
    let fifo = dir.path().join("written");
    make_fifo(&fifo, 0o600);
    let child = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            r#"printf 'still-out\n'; printf 'still-err\n' >&2; exec 3> "$1"; exec cat"#,
            "sh",
        ])
        .arg(&fifo)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = assert_ok!("start the child", child);
    let _held_stdin = child.stdin.take();
    // Blocks until the child opens the FIFO, after its writes.
    let _gate = assert_ok!(
        "reading the FIFO the child opens",
        std::fs::File::open(&fifo)
    );
    let mut running = Running::new(child);
    let message = panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        running.output_within(Duration::from_millis(200))
    })));
    assert_contains!(
        "the failure's message",
        "the child did not exit within 200ms",
        &message
    );
    assert_contains!("the failure's message", "still-out", &message);
    assert_contains!("the failure's message", "still-err", &message);
}

#[test]
fn waits_output_within_fails_when_the_child_was_already_waited_for() {
    let mut running = running_sh("exit 0");
    let _output = running.output_within(Duration::from_secs(10));
    let message = panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        running.output_within(Duration::from_secs(10))
    })));
    assert_contains!(
        "the failure's message",
        "the child was already waited for",
        &message
    );
}

#[test]
fn waits_a_bounded_exit_wait_ends_while_a_child_still_runs() {
    // cat with an open stdin pipe runs until the pipe closes, which this
    // test does only after the wait.
    let child = std::process::Command::new("cat")
        .stdin(std::process::Stdio::piped())
        .spawn();
    let mut running = Running::new(assert_ok!("start cat", child));
    assert_eq!(running.exited_within(Duration::from_millis(200)), None);
}

#[test]
fn a_bounded_wait_polls_for_all_of_its_time() {
    let at = |tv_sec, tv_nsec| Timespec { tv_sec, tv_nsec };
    assert_eq!(timespec(Duration::from_millis(200)), at(0, 200_000_000));
    assert_eq!(timespec(Duration::new(3, 7)), at(3, 7));
    assert_eq!(timespec(Duration::MAX), at(i64::MAX, 999_999_999));
}

#[test]
fn waits_a_thread_blocked_outside_a_poll_is_not_polling() {
    let (mut reader, writer) = assert_ok!("a socket pair", UnixStream::pair());
    let (tid_tx, tid_rx) = mpsc::channel();
    let blocked = std::thread::spawn(move || {
        assert_ok!("send the reader's thread", tid_tx.send(this_thread()));
        // Blocks in read until the writer closes.
        let mut byte = [0; 1];
        assert_ok!("the read that ends at the close", reader.read(&mut byte))
    });
    let thread = assert_ok!("the reader's thread", tid_rx.recv());
    let call = until_filled("the reader blocked in a system call", &mut None, |call| {
        *call = blocked_in(thread);
    });
    let polled = polling(thread);
    drop(writer);
    assert_eq!(assert_ok!("the reader", blocked.join()), 0);
    assert!(
        !polled,
        "a thread blocked in system call {call} reads as polling"
    );
}

#[test]
fn a_key_is_its_evdev_code_and_its_xkb_code_eight_above() {
    // The codes of linux/input-event-codes.h.
    let evdev = [LEFT_META, LEFT_SHIFT, LEFT_CTRL, Q, A, ENTER].map(Key::evdev);
    assert_eq!(evdev, [125, 42, 29, 16, 30, 28]);
    assert_eq!((LEFT_META.xkb(), Q.xkb()), (133, 24));
}

#[test]
fn a_wm_record_has_no_fields_event_windows_or_location() {
    assert_eq!(
        record(Level::Warn, "wm.layout", "laid out"),
        LogRecord {
            level: Level::Warn,
            target: "wm.layout".to_owned(),
            message: "laid out".to_owned(),
            fields: Vec::new(),
            event: None,
            windows: Vec::new(),
            location: None,
        }
    );
}

#[test]
fn a_filter_set_keeps_its_directives_in_order() {
    let directive = |target: &str, threshold| LogDirective {
        target: target.to_owned(),
        threshold,
    };
    assert_eq!(
        filter_set(
            3,
            Threshold::Warn,
            &[("wm", Threshold::Trace), ("comp", Threshold::Debug)]
        ),
        LogFilterSet {
            filter_generation: 3,
            default: Threshold::Warn,
            directives: vec![
                directive("wm", Threshold::Trace),
                directive("comp", Threshold::Debug),
            ],
        }
    );
}

#[test]
fn a_fake_clock_moves_both_times_for_all_its_clones() {
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let held = clock.clone();
    clock.advance(Duration::from_secs(2));
    assert_eq!(held.mono(), Duration::from_secs(2));
    assert_eq!(held.wall(), Timestamp::from_second(2).expect("in range"));
}

#[test]
fn a_folder_is_made_with_its_mode() {
    let parent = tempfile::tempdir().expect("scratch folder");
    let private = parent.path().join("private");
    let open = parent.path().join("open");
    make_dir(&private, 0o700);
    make_dir(&open, 0o755);
    assert_eq!((mode(&private), mode(&open)), (0o700, 0o755));
}

#[test]
fn waits_ask_waiting_returns_the_reply_of_another_thread() {
    let socket = Listening::start();
    let server = socket.answering(b"{\"reply\":\"version\"}\n");
    let mut control = Control::connect(&socket.path);
    let reply = control.ask_waiting(r#"{"request":"version"}"#, Duration::from_secs(10));
    assert_eq!(reply, json!({"reply": "version"}));
    assert_eq!(
        server.join().expect("the server ran"),
        "{\"request\":\"version\"}\n"
    );
}

#[test]
fn waits_ask_waiting_fails_at_its_deadline_with_what_arrived() {
    let socket = Listening::start();
    let mut control = Control::connect(&socket.path);
    let (stream, _) = socket.listener.accept().expect("accept");
    std::io::Write::write_all(&mut &stream, b"{\"rep").expect("half a reply");
    let failed = assert_err!(
        "the outcome of asking when half a reply arrives",
        panic::catch_unwind(panic::AssertUnwindSafe(|| {
            control.ask_waiting(r#"{"request":"version"}"#, Duration::from_millis(50))
        }))
    );
    let message = assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    );
    assert_contains!("the failure's message", "no reply to", message);
    assert_contains!("the failure's message", r#"{\"rep"#, message);
}

#[test]
fn waits_ask_waiting_names_what_arrived_before_a_close() {
    let socket = Listening::start();
    let server = socket.answering(b"{\"rep");
    let mut control = Control::connect(&socket.path);
    let failed = assert_err!(
        "the outcome of asking when the peer closes on half a reply",
        panic::catch_unwind(panic::AssertUnwindSafe(|| {
            control.ask_waiting(r#"{"request":"version"}"#, Duration::from_secs(10))
        }))
    );
    server.join().expect("the server ran");
    let message = assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    );
    assert_contains!("the failure's message", "closed: true", message);
    assert_contains!("the failure's message", r#"{\"rep"#, message);
}

/// The text of a caught panic, which `assert_err!` takes as its error.
#[track_caller]
fn panic_text<T: std::fmt::Debug>(outcome: Result<T, Box<dyn std::any::Any + Send>>) -> String {
    let failed = assert_err!("the outcome that panicked", outcome);
    let message = failed
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| failed.downcast_ref::<&str>().map(|text| (*text).to_owned()));
    assert_some!("the panic's message, as a text", message)
}

#[test]
fn waits_binary_ask_waiting_returns_the_reply_of_another_thread() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "exec sleep 60"]);
    });
    let socket = Listening::start();
    let server = socket.answering(b"{\"reply\":\"version\"}\n");
    let mut control = Control::connect(&socket.path);
    let reply = binary.ask_waiting(
        &mut control,
        r#"{"request":"version"}"#,
        Duration::from_secs(10),
        Duration::from_secs(10),
        String::new,
    );
    assert_eq!(reply, json!({"reply": "version"}));
    assert_eq!(
        server.join().expect("the server ran"),
        "{\"request\":\"version\"}\n"
    );
}

#[test]
fn waits_binary_ask_waiting_names_a_still_running_compositor_and_its_stderr() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo still-here >&2; exec sleep 60"]);
    });
    let socket = Listening::start();
    let mut control = Control::connect(&socket.path);
    // Take the client and never answer it.
    let _held = socket.listener.accept().expect("accept");
    let message = panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        binary.ask_waiting(
            &mut control,
            r#"{"request":"version"}"#,
            Duration::from_millis(50),
            Duration::from_millis(200),
            || "the host's stderr:\nHOST".to_owned(),
        )
    })));
    // The wait's own message comes first: which request, and what came.
    assert_contains!(
        "the failure's message",
        r#"no reply to {"request":"version"} after 50ms"#,
        &message
    );
    assert_contains!(
        "the failure's message",
        "the compositor still runs; its stderr:",
        &message
    );
    assert_contains!("the failure's message", "its stderr:", &message);
    assert_contains!("the failure's message", "still-here", &message);
    assert_contains!(
        "the failure's message",
        "the host's stderr:\nHOST",
        &message
    );
}

#[test]
fn waits_binary_ask_waiting_names_a_compositor_that_went_away_and_its_stderr() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo went-away-stderr >&2; exit 3"]);
    });
    let socket = Listening::start();
    let server = socket.answering(b"");
    let mut control = Control::connect(&socket.path);
    let message = panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        binary.ask_waiting(
            &mut control,
            r#"{"request":"version"}"#,
            Duration::from_secs(10),
            Duration::from_secs(10),
            String::new,
        )
    })));
    server.join().expect("the server ran");
    assert_contains!(
        "the failure's message",
        "went away (exit status: 3)",
        &message
    );
    assert_contains!("the failure's message", "went-away-stderr", &message);
}

/// What `assert_exit_with` failed with for a `/bin/sh` child running
/// `script`, waiting `wait` for exit code 7 under
/// "after the script ends".
#[track_caller]
fn assert_exit_with_failure(script: &str, wait: Duration) -> String {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", script]);
    });
    panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        binary.assert_exit_with(
            wait,
            "after the script ends",
            &hint!("exit code 7"),
            |status| status.code() == Some(7),
        );
    })))
}

/// What `binary.assert_clean_exit` failed with when it waited `wait`
/// under `context`.
#[track_caller]
fn assert_clean_exit_failure(binary: &mut Binary, wait: Duration, context: &str) -> String {
    panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        binary.assert_clean_exit(wait, context);
    })))
}

/// A `/bin/sh` child that writes `text` to stderr, makes a ready
/// file in a folder the test owns, then sleeps. The ready file
/// comes after the write, so waiting for it means the stderr is
/// in the file `Binary` keeps, with no pause.
#[track_caller]
fn still_running(text: &str) -> (Binary, TempDir) {
    let scratch = assert_ok!("a folder for the ready file", tempfile::tempdir());
    let ready = scratch.path().join("ready");
    let watch = watch_folder(scratch.path(), WatchFlags::CREATE);
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command
            .args([
                "-c",
                &format!("echo {text} >&2; : > \"$1\"; exec sleep 60"),
                "sh",
            ])
            .arg(&ready);
    });
    binary.wait_on_watch(Duration::from_secs(10), &watch, || {
        if ready.exists() {
            Ok(())
        } else {
            Err("the child made no ready file yet".to_owned())
        }
    });
    (binary, scratch)
}

#[test]
fn waits_binary_assert_exit_with_passes_when_the_child_exits_with_the_checked_status() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo checked-ok >&2; exit 7"]);
    });
    binary.assert_exit_with(
        Duration::from_secs(10),
        "after the script ends",
        &hint!("exit code 7"),
        |status| status.code() == Some(7),
    );
}

#[test]
fn waits_binary_assert_exit_with_names_the_expected_status_context_and_stderr_on_a_wrong_status() {
    let message = assert_exit_with_failure(
        "echo wrong-status-stderr >&2; exit 3",
        Duration::from_secs(10),
    );
    assert_contains!(
        "the failure's message",
        "the compositor's exit status",
        &message
    );
    assert_contains!("the failure's message", "exit code 7", &message);
    assert_contains!("the failure's message", "after the script ends", &message);
    assert_contains!("the failure's message", "wrong-status-stderr", &message);
}

#[test]
fn waits_binary_assert_exit_with_names_the_expected_status_context_and_stderr_at_its_deadline() {
    let (mut binary, _scratch) = still_running("still-running");
    let message = panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        binary.assert_exit_with(
            Duration::from_millis(200),
            "after the script ends",
            &hint!("exit code 7"),
            |status| status.code() == Some(7),
        );
    })));
    assert_contains!(
        "the failure's message",
        "the compositor's exit within the wait",
        &message
    );
    assert_contains!("the failure's message", "exit code 7", &message);
    assert_contains!("the failure's message", "after the script ends", &message);
    assert_contains!("the failure's message", "still-running", &message);
}

#[test]
fn waits_binary_assert_clean_exit_passes_when_the_child_exits_successfully() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo clean-ok >&2; exit 0"]);
    });
    binary.assert_clean_exit(Duration::from_secs(10), "after the script ends");
}

#[test]
fn waits_binary_assert_clean_exit_names_success_context_and_stderr_on_a_wrong_status() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo clean-wrong-stderr >&2; exit 3"]);
    });
    let message = assert_clean_exit_failure(
        &mut binary,
        Duration::from_secs(10),
        "after the script ends",
    );
    assert_contains!(
        "the failure's message",
        "the compositor's exit status",
        &message
    );
    assert_contains!("the failure's message", "success", &message);
    assert_contains!("the failure's message", "after the script ends", &message);
    assert_contains!("the failure's message", "clean-wrong-stderr", &message);
}

#[test]
fn waits_binary_assert_clean_exit_names_success_context_and_stderr_at_its_deadline() {
    let (mut binary, _scratch) = still_running("clean-still-running");
    let message = assert_clean_exit_failure(
        &mut binary,
        Duration::from_millis(200),
        "after the script ends",
    );
    assert_contains!(
        "the failure's message",
        "the compositor's exit within the wait",
        &message
    );
    assert_contains!("the failure's message", "success", &message);
    assert_contains!("the failure's message", "after the script ends", &message);
    assert_contains!("the failure's message", "clean-still-running", &message);
}

/// What `binary.connect_waiting` failed with against a socket that
/// never answers, waiting `wait` for the connect and `exit_wait` for
/// the binary to exit.
#[track_caller]
fn connect_waiting_failure(binary: &mut Binary, wait: Duration, exit_wait: Duration) -> String {
    let dir = short_temp_dir();
    let path = dir.path().join("wayland.sock");
    let _listener = assert_ok!("the listening socket", listen_at(&path));
    panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        binary.connect_waiting(&path, wait, exit_wait, String::new)
    })))
}

#[test]
fn waits_binary_connect_waiting_returns_a_client_of_a_compositor_that_answers() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "exec sleep 60"]);
    });
    let peer = HeadlessPeer::start();
    let client = binary.connect_waiting(
        &peer.path,
        Duration::from_secs(10),
        Duration::from_secs(1),
        String::new,
    );
    let (_, version) = client.seen().global("wl_compositor");
    peer.stop();
    drop(client);
    assert!(version > 0, "the wl_compositor global's version: {version}");
}

/// A headless compositor on a thread of its own that answers the one
/// client its Wayland socket takes, until the test pauses or stops it.
struct HeadlessPeer {
    /// The scratch folder, kept so that the socket's path stays.
    _dir: TempDir,
    /// Its Wayland socket.
    path: PathBuf,
    /// The test's orders to its thread.
    orders: mpsc::Sender<PeerOrder>,
    /// One message from its thread once it has stopped dispatching on
    /// its own.
    paused: mpsc::Receiver<()>,
    server: JoinHandle<()>,
}

/// What the test tells a [`HeadlessPeer`]'s thread.
enum PeerOrder {
    /// Stop dispatching, but keep the client's connection open.
    Pause,
    /// Stop dispatching on its own, answer the client's next round trip
    /// alone, then stop dispatching as [`PeerOrder::Pause`] does.
    AnswerOneRoundTrip,
    /// End the thread, which closes the connection.
    Stop,
}

impl HeadlessPeer {
    fn start() -> Self {
        let dir = short_temp_dir();
        let path = dir.path().join("wayland.sock");
        let listener = assert_ok!("the listening socket", listen_at(&path));
        let (orders, heard) = mpsc::channel();
        let (held, paused) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let mut headless = assert_ok!("a headless compositor", Headless::new(1));
            let (stream, _) = assert_ok!("the client's connection", listener.accept());
            let watched = assert_ok!("the connection's second handle", stream.try_clone());
            let _inserted = assert_ok!("the client taken", headless.insert_client(stream));
            loop {
                match heard.try_recv() {
                    Ok(PeerOrder::Pause) => {
                        held.send(()).unwrap_or_default();
                        // The compositor and the connection stay until the
                        // next order, or until the test drops its sender.
                        let _next = heard.recv();
                        return;
                    }
                    Ok(PeerOrder::AnswerOneRoundTrip) => {
                        held.send(()).unwrap_or_default();
                        if wait_for_a_whole_sync(&watched) {
                            assert_ok!("the compositor's dispatch", headless.dispatch());
                        }
                        let _next = heard.recv();
                        return;
                    }
                    Ok(PeerOrder::Stop) | Err(mpsc::TryRecvError::Disconnected) => return,
                    Err(mpsc::TryRecvError::Empty) => {}
                }
                assert_ok!("the compositor's dispatch", headless.dispatch());
            }
        });
        Self {
            _dir: dir,
            path,
            orders,
            paused,
            server,
        }
    }

    /// Stop dispatching, keeping the client's connection open, and
    /// return once the thread dispatches no more.
    fn pause(&self) {
        assert_ok!("the pause order", self.orders.send(PeerOrder::Pause));
        assert_ok!("the thread's pause", self.paused.recv());
    }

    /// Stop dispatching on its own, and return once the thread answers
    /// only the client's next round trip, then nothing more.
    fn answer_one_round_trip(&self) {
        assert_ok!(
            "the one round trip order",
            self.orders.send(PeerOrder::AnswerOneRoundTrip)
        );
        assert_ok!("the thread's stop", self.paused.recv());
    }

    /// Stop answering, and wait for its thread to end.
    fn stop(self) {
        // A thread that panicked has dropped its end: the join says why.
        self.orders.send(PeerOrder::Stop).unwrap_or_default();
        assert_ok!("the server's thread", self.server.join());
    }
}

/// The object id of `wl_display`, the first object of every Wayland
/// connection.
const DISPLAY_OBJECT: u32 = 1;

/// Wait until the requests that the client behind `stream` has sent,
/// and the compositor has not read yet, hold a whole `wl_display.sync`,
/// reading none of them. A round trip's requests end in its sync, and the
/// client sends nothing more until its answer, so none of the requests
/// then waiting come after it. False when the client hangs up before a
/// whole sync, or when its requests fill the peek's 4096 bytes before one.
#[track_caller]
fn wait_for_a_whole_sync(stream: &UnixStream) -> bool {
    let mut pending = [0_u8; 4096];
    let arrivals = assert_ok!(
        "the epoll instance",
        epoll::create(epoll::CreateFlags::CLOEXEC)
    );
    // Edge-triggered: a wait ends only when new bytes or the hang-up
    // arrive, never for bytes that the last peek saw and that still wait.
    // The first wait ends at once for the bytes that wait already.
    assert_ok!(
        "the watch on the client's requests",
        epoll::add(
            &arrivals,
            stream,
            epoll::EventData::new_u64(0),
            epoll::EventFlags::IN | epoll::EventFlags::RDHUP | epoll::EventFlags::ET,
        )
    );
    let closing = epoll::EventFlags::RDHUP | epoll::EventFlags::HUP | epoll::EventFlags::ERR;
    let mut events = Vec::with_capacity(1);
    loop {
        events.clear();
        assert_ok!(
            "the wait for the client's requests",
            epoll::wait(&arrivals, spare_capacity(&mut events), None)
        );
        // The event is packed, so its flags are copied out, not borrowed.
        let hung_up = events.iter().any(|event| {
            let flags = event.flags;
            flags.intersects(closing)
        });
        // Bytes sent before a hang-up arrive before it, so this peek
        // holds all the bytes that a client which hung up sent.
        let (count, _) = assert_ok!(
            "the peek at the client's requests",
            rustix::net::recv(stream, &mut pending, rustix::net::RecvFlags::PEEK)
        );
        let requests = pending.get(..count).unwrap_or_default();
        if holds_a_whole_sync(requests) {
            return true;
        }
        if hung_up || count == pending.len() {
            return false;
        }
    }
}

/// Whether `requests`, Wayland messages from its first byte on, hold a
/// whole `wl_display.sync`. Each message starts with its object id, then
/// a word of its size in bytes (the high half) and its opcode (the low
/// half), in the machine's byte order.
fn holds_a_whole_sync(requests: &[u8]) -> bool {
    let mut rest = requests;
    while let Some((&[o0, o1, o2, o3, w0, w1, w2, w3], _)) = rest.split_first_chunk::<8>() {
        let object = u32::from_ne_bytes([o0, o1, o2, o3]);
        let word = u32::from_ne_bytes([w0, w1, w2, w3]);
        let Ok(size) = usize::try_from(word >> 16) else {
            return false;
        };
        let Some(after) = rest.get(size..).filter(|_| size >= 8) else {
            return false;
        };
        if object == DISPLAY_OBJECT && word & 0xffff == u32::from(wl_display::REQ_SYNC_OPCODE) {
            return true;
        }
        rest = after;
    }
    false
}

#[test]
fn waits_a_window_open_the_compositor_answers_returns_its_window() {
    let peer = HeadlessPeer::start();
    let mut client = Client::connect_to_waiting(&peer.path, Duration::from_secs(10));
    let _window = client.open_drawn_window((640, 480), Duration::from_secs(10));
    let answered = client.seen().roundtrips;
    drop(client);
    peer.stop();
    assert_that(
        &hint!("the round trips answered by the open's end"),
        &hint!("three: the globals' and the open's two"),
        &answered,
        |count| *count == 3,
    );
}

#[test]
fn waits_a_window_open_answered_only_once_fails_at_its_deadline_naming_its_second_round_trip() {
    let peer = HeadlessPeer::start();
    let mut client = Client::connect_to_waiting(&peer.path, Duration::from_secs(10));
    peer.answer_one_round_trip();
    let message = panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        let _window = client.open_drawn_window((640, 480), Duration::from_secs(2));
    })));
    // The hang-up ends the peer's wait, should the open never have sent
    // its first round trip.
    drop(client);
    peer.stop();
    assert_contains!(
        "the failure's message",
        "the window open's second round trip, for its first buffer, waited to the open's deadline of 2s",
        &message
    );
}

/// Run a [`HeadlessPeer`] told to answer one round trip, whose client
/// sends `requests`, which hold no whole `wl_display.sync`, then hangs up
/// when `hang_up` holds, and return once the peer's thread has ended. The
/// peer's wait for the sync blocks, so this runs under the test's own
/// deadline and says which step it reached.
#[track_caller]
fn peer_waiting_for_a_sync_ends(requests: Vec<u8>, hang_up: bool) {
    let step: Arc<Mutex<&'static str>> = Arc::new(Mutex::new("started"));
    let reached = Arc::clone(&step);
    finished_within(
        Duration::from_secs(5),
        "a peer waiting for a whole sync",
        move || {
            let at = |name| *assert_ok!("the step", reached.lock()) = name;
            let peer = HeadlessPeer::start();
            let mut client = assert_ok!("the client's connection", connect_at(&peer.path));
            at("connected");
            peer.answer_one_round_trip();
            at("the peer waits for a sync");
            assert_ok!("the client's requests", client.write_all(&requests));
            at("the requests sent");
            let held = (!hang_up).then_some(client);
            peer.stop();
            at("the peer stopped");
            drop(held);
        },
        || {
            format!(
                "the last step reached: {}",
                assert_ok!("the step", step.lock())
            )
        },
    );
}

/// One Wayland request of `size` bytes to `wl_display` with `opcode`,
/// its arguments left zero.
fn display_request(opcode: u16, size: u16) -> Vec<u8> {
    let mut request = DISPLAY_OBJECT.to_ne_bytes().to_vec();
    request.extend_from_slice(&((u32::from(size) << 16) | u32::from(opcode)).to_ne_bytes());
    request.resize(usize::from(size), 0);
    request
}

#[test]
fn waits_a_peer_whose_client_hangs_up_in_the_middle_of_a_sync_ends() {
    // The sync's header alone, without its callback's id.
    let mut partial = display_request(wl_display::REQ_SYNC_OPCODE, 12);
    partial.truncate(8);
    peer_waiting_for_a_sync_ends(partial, true);
}

#[test]
fn waits_a_peer_whose_client_fills_its_peek_with_no_sync_ends() {
    // More `wl_display.get_registry` requests than the peek holds.
    let requests = display_request(wl_display::REQ_GET_REGISTRY_OPCODE, 12).repeat(400);
    peer_waiting_for_a_sync_ends(requests, false);
}

#[test]
fn waits_a_bounded_round_trip_handles_what_the_compositor_sent_back() {
    let peer = HeadlessPeer::start();
    let mut client = Client::connect_to_waiting(&peer.path, Duration::from_secs(10));
    let _shm: wl_shm::WlShm = client.bind("wl_shm");
    client.roundtrip_within(Duration::from_secs(10));
    let formats = client.seen().shm_formats.len();
    peer.stop();
    drop(client);
    assert_that(
        &hint!("the shm formats heard by the round trip's end"),
        &hint!("one or more"),
        &formats,
        |count| *count > 0,
    );
}

/// What `binary.with_failure_report` failed with around a bounded round
/// trip of 50 ms to a headless compositor in this thread, which never
/// dispatches, so nothing answers it.
#[track_caller]
fn unanswered_round_trip_failure(binary: &mut Binary) -> String {
    let mut headless = assert_ok!("a headless compositor", Headless::new(1));
    let mut client = Client::connect(&mut headless);
    panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        binary.with_failure_report(
            Duration::from_millis(200),
            || "windows open: 3".to_owned(),
            || {
                client.roundtrip_within(Duration::from_millis(50));
            },
        );
    })))
}

#[test]
fn waits_a_bounded_round_trip_nothing_answers_fails_at_its_deadline_with_the_stderr() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo round-trip-still-here >&2; exec sleep 60"]);
    });
    let message = unanswered_round_trip_failure(&mut binary);
    assert_contains!(
        "the failure's message",
        "the round trip waited 50ms; frames seen: 0",
        &message
    );
    assert_contains!(
        "the failure's message",
        "the compositor still runs; its stderr:",
        &message
    );
    assert_contains!("the failure's message", "round-trip-still-here", &message);
    assert_contains!("the failure's message", "windows open: 3", &message);
}

/// What `binary.with_failure_report` failed with around a window open of
/// 50 ms on a headless compositor that answered the client's first round
/// trip, which brought the globals, and then stopped dispatching, so
/// nothing answers the open's round trips.
#[track_caller]
fn unanswered_window_open_failure(binary: &mut Binary) -> String {
    let peer = HeadlessPeer::start();
    let mut client = Client::connect_to_waiting(&peer.path, Duration::from_secs(10));
    peer.pause();
    let message = panic_text(panic::catch_unwind(panic::AssertUnwindSafe(|| {
        binary.with_failure_report(
            Duration::from_millis(200),
            || "windows open: 0".to_owned(),
            || {
                let _window = client.open_drawn_window((640, 480), Duration::from_millis(50));
            },
        );
    })));
    peer.stop();
    message
}

#[test]
fn waits_a_window_open_nothing_answers_fails_at_its_deadline_naming_its_round_trip() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo window-open-still-here >&2; exec sleep 60"]);
    });
    let message = unanswered_window_open_failure(&mut binary);
    assert_contains!(
        "the failure's message",
        "the window open's first round trip, for its configure, waited to the open's deadline of 50ms; frames seen: 0",
        &message
    );
    assert_contains!(
        "the failure's message",
        "the compositor still runs; its stderr:",
        &message
    );
    assert_contains!("the failure's message", "window-open-still-here", &message);
    assert_contains!("the failure's message", "windows open: 0", &message);
}

/// A headless compositor with a socket pair taken in, and the
/// client's end of the pair.
#[track_caller]
fn socket_client() -> (Headless, UnixStream) {
    let mut headless = assert_ok!("a headless compositor", Headless::new(1));
    let (server, client_end) = assert_ok!("a socket pair", UnixStream::pair());
    assert_ok!("the client taken", headless.insert_client(server));
    (headless, client_end)
}

#[test]
fn waits_a_client_from_a_socket_has_seen_no_frames() {
    let (mut headless, client_end) = socket_client();
    let client = Client::from_socket(client_end, || {
        headless
            .dispatch()
            .map_err(|err| std::io::Error::other(err.to_string()))
    });
    // The sync round trip brought the globals, but no frame was drawn.
    assert!(
        !client.seen().globals.is_empty(),
        "the globals the sync round trip brought: {:?}",
        client.seen().globals
    );
    assert_eq!(client.seen().frames, 0, "frames seen after from_socket");
    assert!(
        client.seen().frame_times.is_empty(),
        "frame times seen after from_socket: {:?}",
        client.seen().frame_times
    );
}

#[test]
fn waits_a_client_from_a_socket_names_its_pump_failure_at_the_test_s_line() {
    let (_headless, client_end) = socket_client();
    let here = line!();
    let Caught { outcome, place } = catching_place(|| {
        Client::from_socket(client_end, || {
            Err::<(), _>(std::io::Error::other("pump failed"))
        })
    });
    let end = line!();
    let message = panic_text(outcome);
    assert_contains!(
        "the pump failure's message",
        "the compositor's dispatch",
        &message
    );
    assert_place_inside(place, file!(), here..end);
}

#[test]
fn waits_a_client_from_a_socket_names_a_flush_failure() {
    let (server, client_end) = UnixStream::pair().expect("a socket pair");
    drop(server);
    let outcome = panic::catch_unwind(panic::AssertUnwindSafe(|| {
        Client::from_socket(client_end, || Ok::<(), std::io::Error>(()))
    }));
    let message = panic_text(outcome);
    assert_contains!("the flush failure's message", "the flush", &message);
}

/// What a nested `catching_place` call recorded, with the lines
/// around its body.
struct InnerCall {
    /// The place of the panic the nested call caught.
    place: Option<(String, u32)>,
    /// The line before the nested call.
    here: u32,
    /// The line after the nested call.
    end: u32,
}

#[test]
fn catching_place_restores_the_outer_hook_for_a_nested_panic() {
    let recorded: Arc<Mutex<Option<InnerCall>>> = Arc::default();
    let heard = Arc::clone(&recorded);
    let here = line!();
    let Caught { outcome, place } = catching_place(move || {
        let inner_here = line!();
        let inner = catching_place(|| panic!("inner"));
        let inner_end = line!();
        *heard.lock().expect("the inner place") = Some(InnerCall {
            place: inner.place,
            here: inner_here,
            end: inner_end,
        });
        panic!("outer");
    });
    let end = line!();
    assert_err!("the nested outer panic", outcome);
    let InnerCall {
        place: inner_place,
        here: inner_here,
        end: inner_end,
    } = assert_some!(
        "the inner place the nested call recorded",
        recorded.lock().expect("the inner place").take()
    );
    assert_place_inside(inner_place, file!(), inner_here..inner_end);
    assert_place_inside(place, file!(), here..end);
}

#[test]
fn assert_place_inside_fails_for_a_none_place_and_names_the_calling_test() {
    let here = line!();
    let Caught { outcome, place } = catching_place(|| {
        assert_place_inside(None, file!(), 0..1);
    });
    let end = line!();
    assert_err!("assert_place_inside with a None place", outcome);
    assert_place_inside(place, file!(), here..end);
    // Positive control: the same range with a place passes.
    assert_place_inside(Some((file!().to_owned(), 0)), file!(), 0..1);
}

#[test]
fn assert_place_inside_fails_for_a_place_in_another_file_and_names_the_calling_test() {
    let here = line!();
    let Caught { outcome, place } = catching_place(|| {
        assert_place_inside(Some(("another.rs".to_owned(), 1)), file!(), 0..2);
    });
    let end = line!();
    assert_err!("assert_place_inside with a place in another file", outcome);
    assert_place_inside(place, file!(), here..end);
    // Positive control: the same line and range in this file passes.
    assert_place_inside(Some((file!().to_owned(), 1)), file!(), 0..2);
}

#[test]
fn assert_place_inside_fails_for_a_line_outside_the_range_and_names_the_calling_test() {
    let below_here = line!();
    let Caught {
        outcome: below_outcome,
        place: below_place,
    } = catching_place(|| {
        assert_place_inside(Some((file!().to_owned(), 1)), file!(), 2..3);
    });
    let below_end = line!();
    assert_err!(
        "assert_place_inside with a line below the range",
        below_outcome
    );
    assert_place_inside(below_place, file!(), below_here..below_end);
    let at_end_here = line!();
    let Caught {
        outcome: at_end_outcome,
        place: at_end_place,
    } = catching_place(|| {
        assert_place_inside(Some((file!().to_owned(), 3)), file!(), 2..3);
    });
    let at_end_end = line!();
    assert_err!(
        "assert_place_inside with a line at the range's end",
        at_end_outcome
    );
    assert_place_inside(at_end_place, file!(), at_end_here..at_end_end);
    assert_place_inside(Some((file!().to_owned(), 2)), file!(), 2..3);
}

#[test]
fn waits_binary_ask_waiting_fails_at_the_test_s_line() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "exec sleep 60"]);
    });
    let socket = Listening::start();
    let mut control = Control::connect(&socket.path);
    let _held = socket.listener.accept().expect("accept");
    let Caught { outcome, place } = catching_place(|| {
        binary.ask_waiting(
            &mut control,
            r#"{"request":"version"}"#,
            Duration::from_millis(50),
            Duration::from_millis(50),
            String::new,
        )
    });
    let _failed = assert_err!("the ask that timed out", outcome);
    // The wait's own panic, caught, names the helper; the report's, the
    // last one, names this file.
    let (file, _line) = assert_some!("the ask failure's place", place);
    assert_eq!(file, file!(), "where the ask failure was");
}

#[test]
fn waits_binary_connect_waiting_names_a_still_running_compositor_and_its_stderr() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo connect-still-here >&2; exec sleep 60"]);
    });
    let message = connect_waiting_failure(
        &mut binary,
        Duration::from_millis(200),
        Duration::from_millis(200),
    );
    assert_contains!(
        "the failure's message",
        "the compositor still runs; its stderr:",
        &message
    );
    assert_contains!(
        "the failure's message",
        "the Wayland connection to",
        &message
    );
    assert_contains!(
        "the failure's message",
        "waited 200ms for the globals",
        &message
    );
    assert_contains!("the failure's message", "connect-still-here", &message);
}

#[test]
fn waits_binary_connect_waiting_names_a_compositor_that_went_away_and_its_stderr() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo connect-went-away >&2; exit 3"]);
    });
    let message = connect_waiting_failure(
        &mut binary,
        Duration::from_millis(200),
        Duration::from_secs(10),
    );
    assert_contains!(
        "the failure's message",
        "went away (exit status: 3)",
        &message
    );
    assert_contains!("the failure's message", "connect-went-away", &message);
}

#[test]
fn a_cleared_command_keeps_only_the_test_time_zone_and_the_kept_variables() {
    // Positive control: the test's own process has a HOME to drop.
    assert_some!("the test's own HOME", std::env::var_os("HOME"));
    let output = assert_ok!(
        "a shell run by a cleared command",
        cleared_command("/bin/sh")
            .args([
                "-c",
                r#"printf '%s|%s|%s' "$TZ" "${HOME-unset}" "${LLVM_PROFILE_FILE-unset}""#,
            ])
            .output()
    );
    let profile = std::env::var("LLVM_PROFILE_FILE").unwrap_or_else(|_| "unset".to_owned());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("{TEST_TZ}|unset|{profile}")
    );
}

#[test]
fn waits_a_binary_that_exits_before_it_listens_fails_with_its_status_and_stderr() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo no-display >&2; exit 3"]);
    });
    let message = socket_failure(&mut binary, Duration::from_secs(10));
    assert_contains!("the failure's message", "exit status: 3", &message);
    assert_contains!("the failure's message", "no-display", &message);
}

#[test]
fn waits_a_binary_logs_at_info_with_no_wayland_display_unless_its_set_up_says() {
    let script = r#"echo "display=${WAYLAND_DISPLAY-unset} log=$WMONAD_LOG" >&2; exit 3"#;
    let mut default = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", script]);
    });
    assert_contains!(
        "the defaults, which drop any display this test has",
        "display=unset log=info",
        &socket_failure(&mut default, Duration::from_secs(10))
    );
    let mut set = Binary::spawn("/bin/sh", |command| {
        command
            .args(["-c", script])
            .env("WAYLAND_DISPLAY", "/run/host-socket")
            .env("WMONAD_LOG", "debug");
    });
    assert_contains!(
        "what the set-up set",
        "display=/run/host-socket log=debug",
        &socket_failure(&mut set, Duration::from_secs(10))
    );
}

#[test]
fn a_budget_cuts_each_wait_to_what_is_left() {
    let budget = Budget::start();
    // Positive control: a short wait is left as it is.
    assert_eq!(budget.up_to(Duration::from_secs(1)), Duration::from_secs(1));
    assert_that(
        &hint!("a minute's wait from a new budget"),
        &hint!("cut to at most the budget, and to most of it"),
        &budget.up_to(Duration::from_secs(60)),
        |wait| *wait <= WAITS_BUDGET && *wait + Duration::from_secs(5) > WAITS_BUDGET,
    );
}

#[test]
fn an_exit_wait_is_cut_to_the_reserve() {
    assert_eq!(Budget::exit(Duration::from_secs(60)), EXIT_RESERVE);
    // Positive control: a short exit wait is left as it is.
    assert_eq!(Budget::exit(Duration::from_secs(1)), Duration::from_secs(1));
}

#[test]
fn a_budget_and_its_exit_wait_end_before_nextest_ends_a_waits_test() {
    let limit = waits_test_limit(&assert_ok!(
        "nextest's config",
        std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../.config/nextest.toml"
        ))
    ));
    assert_that(
        &hint!("the budget and the exit reserve, against the limit")
            .with(format_args!("{limit:?}")),
        &hint!("below the limit, with a second for the test's own work"),
        &(WAITS_BUDGET + EXIT_RESERVE),
        |waits| *waits + Duration::from_secs(1) < limit,
    );
}

/// When nextest ends a `waits_` test, as `config`, the text of
/// `.config/nextest.toml`, sets it: the slow period of the override for
/// `waits_` tests times its `terminate-after`.
#[track_caller]
fn waits_test_limit(config: &str) -> Duration {
    let mut lines = config
        .lines()
        .skip_while(|line| line.trim() != "filter = 'test(/(^|::)waits_/)'");
    let timeout = assert_some!(
        "the waits_ override's slow-timeout line",
        lines.find(|line| line.starts_with("slow-timeout"))
    );
    let number_after = |key: &str| -> u64 {
        let rest = timeout.split(key).nth(1).unwrap_or_default();
        let digits: String = rest
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().unwrap_or_default()
    };
    let period = number_after("period");
    let after = number_after("terminate-after");
    assert_that(
        &hint!("the period and terminate-after of").with(timeout),
        &hint!("both above zero"),
        &(period, after),
        |(period, after)| *period > 0 && *after > 0,
    );
    Duration::from_secs(period * after)
}

#[test]
fn waits_host_connected_returns_once_the_host_holds_a_connection() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "exec sleep 60"]);
    });
    let host = Listening::start();
    let _peer = assert_ok!("a connection to the host", connect_at(&host.path));
    binary.host_connected(&host.listener, Duration::from_secs(10));
}

#[test]
fn waits_host_connected_fails_at_its_deadline_while_the_host_holds_none() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo still-opening >&2; exec sleep 60"]);
    });
    let host = Listening::start();
    let message = host_connected_failure(&mut binary, &host.listener, Duration::from_millis(300));
    assert_contains!(
        "the failure's message",
        "the host holds no connection from the compositor",
        &message
    );
    assert_contains!("the failure's message", "timed out after 300ms", &message);
}

#[test]
fn waits_host_connected_stops_early_when_its_binary_exits() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "echo no-host >&2; exit 3"]);
    });
    let host = Listening::start();
    let message = host_connected_failure(&mut binary, &host.listener, Duration::from_secs(10));
    assert_contains!("the failure's message", "exit status: 3", &message);
    assert_contains!("the failure's message", "no-host", &message);
}

/// What waiting `wait` for a connection to `host` from `binary`, which
/// never makes one, failed with.
#[track_caller]
fn host_connected_failure(binary: &mut Binary, host: &UnixListener, wait: Duration) -> String {
    let failed = assert_err!(
        "the outcome of waiting for a connection that never comes",
        panic::catch_unwind(panic::AssertUnwindSafe(|| binary.host_connected(host, wait)))
    );
    assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    )
    .clone()
}

#[test]
fn waits_binary_sockets_lists_only_the_socket_files_of_its_folders() {
    // A FIFO named as a control socket is, which the socket wait finds,
    // so the test learns the folders; it is no socket.
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args([
            "-c",
            r#": > "$XDG_RUNTIME_DIR/wayland-9.lock" && mkfifo "$XDG_RUNTIME_DIR/wmonad/fifo.sock" && exec sleep 60"#,
        ]);
    });
    let fifo = binary.socket(Duration::from_secs(10));
    assert_eq!(binary.sockets(), Vec::<PathBuf>::new(), "no socket yet");
    let control_dir = assert_some!("the control folder", fifo.parent());
    let runtime = assert_some!("the runtime folder", control_dir.parent());
    let control = control_dir.join("wayland-9.sock");
    let wayland = runtime.join("wayland-9");
    let _control = assert_ok!("the control socket", listen_at(&control));
    let _wayland = assert_ok!("the Wayland socket", listen_at(&wayland));
    assert_same_elements(
        &hint!("both folders' sockets, without the FIFO or the lock file"),
        &[wayland, control],
        &binary.sockets(),
    );
}

/// What waiting `wait` for the socket of `binary`, which never makes one,
/// failed with.
#[track_caller]
fn socket_failure(binary: &mut Binary, wait: Duration) -> String {
    let failed = assert_err!(
        "the outcome of waiting for a socket that never comes",
        panic::catch_unwind(panic::AssertUnwindSafe(|| binary.socket(wait)))
    );
    assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    )
    .clone()
}

#[test]
fn waits_a_binary_ends_with_the_thread_that_started_it() {
    let (hand_over, handed) = mpsc::channel();
    let (finish, finished) = mpsc::channel::<()>();
    let starter = std::thread::spawn(move || {
        // It ignores SIGTERM and never listens.
        let binary = Binary::spawn("/bin/sh", |command| {
            command.args(["-c", "trap '' TERM; exec sleep 60"]);
        });
        hand_over.send(binary).expect("hand the binary over");
        finished.recv().expect("the word to finish");
    });
    let mut binary = handed.recv().expect("the binary");

    // Positive control: while the thread lives, the binary runs.
    let alive = socket_failure(&mut binary, Duration::from_millis(200));
    assert_contains!(
        "the wait while the thread lives",
        "no control socket",
        &alive
    );

    finish.send(()).expect("tell the thread to finish");
    starter.join().expect("the starting thread");
    let ended = socket_failure(&mut binary, Duration::from_secs(10));
    assert_contains!("the wait once the thread is gone", "signal: 9", &ended);
}

#[test]
fn waits_a_binary_signal_ends_its_child_by_that_signal() {
    use std::os::unix::process::ExitStatusExt as _;

    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "exec sleep 60"]);
    });
    assert_ok!(
        "sending SIGTERM to the binary",
        binary.signal(rustix::process::Signal::TERM)
    );
    let status = assert_some!(
        "the exit of the binary after SIGTERM",
        binary.exited_within(Duration::from_secs(10))
    );
    assert_eq!(status.signal(), Some(15), "{status}");
}

/// A scratch folder with a watch on it, and a binary running
/// `script` in it. The folder stays while the watch does.
#[track_caller]
fn watched_binary(script: &str) -> (TempDir, rustix::fd::OwnedFd, Binary) {
    let scratch = assert_ok!("a folder for the watch", tempfile::tempdir());
    let watch = watch_folder(scratch.path(), WatchFlags::CREATE);
    let binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", script]);
    });
    (scratch, watch, binary)
}

/// What a `wait_on_watch` of `binary` that never succeeds, with
/// `detail` as its last word, failed with.
#[track_caller]
fn watch_wait_failure(
    binary: &mut Binary,
    wait: Duration,
    watch: &rustix::fd::OwnedFd,
    detail: &'static str,
) -> String {
    let failed = assert_err!(
        "the outcome of a watch wait that never succeeds",
        panic::catch_unwind(panic::AssertUnwindSafe(|| {
            binary.wait_on_watch(wait, watch, || -> Result<(), String> {
                Err(detail.to_owned())
            });
        }))
    );
    assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    )
    .clone()
}

#[test]
fn waits_a_watch_wait_stops_early_when_its_binary_exits() {
    let (_scratch, watch, mut binary) = watched_binary("echo no-display >&2; exit 3");
    let message = watch_wait_failure(&mut binary, Duration::from_secs(10), &watch, "never ready");
    assert_contains!("the failure's message", "exit status: 3", &message);
    assert_contains!("the failure's message", "no-display", &message);
}

#[test]
fn waits_a_watch_wait_fails_at_its_deadline_with_its_detail_and_stderr() {
    let (_scratch, watch, mut binary) = watched_binary("echo still running >&2; exec sleep 60");
    let message = watch_wait_failure(
        &mut binary,
        Duration::from_millis(200),
        &watch,
        "nothing written",
    );
    assert_contains!(
        "the failure's message",
        "the wait timed out after 200ms",
        &message
    );
    assert_contains!("the failure's message", "nothing written", &message);
    assert_contains!("the failure's message", "still running", &message);
}

#[test]
fn until_filled_takes_what_the_turn_that_filled_the_slot_put() {
    let mut turns = 0;
    let taken = until_filled("third turn", &mut None, |slot| {
        turns += 1;
        if turns == 3 {
            *slot = Some(turns);
        }
    });
    assert_eq!((taken, turns), (3, 3));
}

#[test]
fn until_filled_gives_up_naming_what_it_waited_for_and_its_turns() {
    let failed = assert_err!(
        "the wait for a slot no turn fills",
        panic::catch_unwind(|| {
            until_filled_within(Duration::ZERO, "start", &mut None::<()>, |_| {});
        })
    );
    let message = assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    );
    assert_contains!("the failure's message", "no start after 0 turns", message);
}

#[test]
fn waits_finished_takes_what_the_work_returned() {
    assert_eq!(finished("the sum", || 2 + 2, String::new), 4);
}

#[test]
fn waits_finished_gives_up_naming_the_work_and_how_far_it_got() {
    let (_hold, held) = mpsc::channel::<()>();
    let failed = assert_err!(
        "the wait for work that never returns",
        panic::catch_unwind(move || {
            let _never = finished_within(
                Duration::from_millis(10),
                "the wait",
                move || held.recv(),
                || "one step".to_owned(),
            );
        })
    );
    let message = assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    );
    assert_contains!(
        "the failure's message",
        "the wait had not finished after 10ms; so far: one step",
        message
    );
}

#[test]
fn waits_finished_names_work_whose_thread_panicked() {
    let failed = assert_err!(
        "the wait for work that panics",
        panic::catch_unwind(|| {
            finished(
                "the parse",
                || -> () { panic!("bad input") },
                || "two lines".to_owned(),
            );
        })
    );
    let message = assert_some!(
        "the failure's message, as a text",
        failed.downcast_ref::<String>()
    );
    assert_contains!(
        "the failure's message",
        "the parse ended in a panic of its thread; so far: two lines",
        message
    );
}

/// A fake WM in modes, and the compositor's end of its socket, which never
/// waits to read.
#[track_caller]
fn modal() -> (UnixStream, ModalWm) {
    let (compositor, wm) = FakeWm::pair();
    assert_ok!(
        "the compositor's end made non-blocking",
        compositor.set_nonblocking(true)
    );
    (compositor, ModalWm::new(wm))
}

/// Send `message` from the compositor's end.
#[track_caller]
fn send(compositor: &mut UnixStream, message: &impl Framed) {
    let bytes = assert_ok!("the frame", frame::encode_frame(message));
    assert_ok!("the frame written", compositor.write_all(&bytes));
}

/// Start cycle `seq` with `events`, from the compositor's end.
#[track_caller]
fn start(compositor: &mut UnixStream, seq: u64, events: Vec<Event>) {
    send(
        compositor,
        &ManageStart {
            seq,
            now: 0,
            events,
            saved_state: None,
            pointer: None,
        },
    );
}

/// Every answer the fake has sent so far and the compositor has not read.
#[track_caller]
fn answers(compositor: &mut UnixStream) -> Vec<ManageFinish> {
    let mut bytes = Vec::new();
    let mut buf = [0; 4096];
    loop {
        match compositor.read(&mut buf) {
            Ok(0) => break,
            Ok(read) => bytes.extend_from_slice(&buf[..read]),
            Err(err) if err.kind() == ErrorKind::WouldBlock => break,
            Err(err) => panic!("the compositor's read failed: {err}"),
        }
    }
    let mut finishes = Vec::new();
    let mut rest = bytes.as_slice();
    while let Some((frame, after)) = assert_ok!("a frame", frame::take_frame(FRAME_CAP, rest)) {
        finishes.push(assert_ok!("an answer", frame.message()));
        rest = after;
    }
    assert!(rest.is_empty(), "a part of a frame: {rest:?}");
    finishes
}

fn connected(output: &str, x: i32, width: u32) -> Event {
    Event::OutputConnected(Connected {
        output: output.to_owned(),
        rect: Rect {
            x,
            y: 50,
            width,
            height: 600,
        },
    })
}

/// A command that places `window` in the column from `x`, `width` wide,
/// of the output of [`connected`].
const fn column(window: u64, x: i32, width: u32) -> Command {
    Command::SetGeometry(SetGeometry {
        window,
        rect: Rect {
            x,
            y: 50,
            width,
            height: 600,
        },
    })
}

/// The answer to cycle `seq` that lays out windows 1 and 2 on an output at
/// x 100, 1000 wide.
fn two_columns(seq: u64) -> ManageFinish {
    ManageFinish {
        seq,
        commands: vec![column(1, 100, 500), column(2, 600, 500)],
        saved_state: None,
    }
}

/// A fake that served one cycle on time, of an output at x 100, 1000 wide,
/// and windows 1 and 2, with that cycle's answer read.
#[track_caller]
fn served_two() -> (UnixStream, ModalWm) {
    let (mut compositor, mut wm) = modal();
    start(
        &mut compositor,
        1,
        vec![connected("one", 100, 1000), opened(1), opened(2)],
    );
    wm.serve(Mode::OnTime);
    assert_eq!(answers(&mut compositor), [two_columns(1)]);
    (compositor, wm)
}

#[test]
fn waits_a_modal_wm_on_time_lays_out_the_windows_it_knows_in_columns() {
    let (mut compositor, mut wm) = modal();
    start(
        &mut compositor,
        1,
        vec![
            connected("one", 100, 1000),
            connected("two", 1100, 800),
            opened(1),
            opened(2),
            opened(3),
        ],
    );
    let served = wm.serve(Mode::OnTime);
    assert_eq!(served.seq, 1);
    // The columns share out the width to the last pixel.
    assert_eq!(
        answers(&mut compositor),
        [ManageFinish {
            seq: 1,
            commands: vec![
                column(1, 100, 333),
                column(2, 433, 333),
                column(3, 766, 334)
            ],
            saved_state: None,
        }]
    );

    // A closed window leaves its column, and a change to the first output
    // moves the columns.
    start(
        &mut compositor,
        2,
        vec![closed(2), connected("one", 0, 600)],
    );
    wm.serve(Mode::OnTime);
    assert_eq!(
        answers(&mut compositor),
        [ManageFinish {
            seq: 2,
            commands: vec![column(1, 0, 300), column(3, 300, 300)],
            saved_state: None,
        }]
    );
}

#[test]
fn waits_a_modal_wm_lays_out_nothing_before_it_hears_of_an_output() {
    let (mut compositor, mut wm) = modal();
    start(&mut compositor, 1, vec![opened(1)]);
    wm.serve(Mode::OnTime);
    assert_eq!(
        answers(&mut compositor),
        [ManageFinish {
            seq: 1,
            commands: Vec::new(),
            saved_state: None,
        }]
    );
}

#[test]
fn waits_a_modal_wm_late_answers_only_at_its_release() {
    let (mut compositor, mut wm) = served_two();
    start(&mut compositor, 2, Vec::new());
    wm.serve(Mode::Late);
    assert_eq!(answers(&mut compositor), []);
    wm.release();
    assert_eq!(answers(&mut compositor), [two_columns(2)]);
}

#[test]
fn waits_a_modal_wm_out_of_order_answers_before_the_answers_it_held() {
    let (mut compositor, mut wm) = served_two();
    start(&mut compositor, 2, Vec::new());
    wm.serve(Mode::Late);
    start(&mut compositor, 3, Vec::new());
    wm.serve(Mode::Late);
    start(&mut compositor, 4, Vec::new());
    wm.serve(Mode::OutOfOrder);
    assert_eq!(
        answers(&mut compositor),
        [two_columns(4), two_columns(2), two_columns(3)]
    );
    // Nothing is held any more.
    wm.release();
    assert_eq!(answers(&mut compositor), []);
}

#[test]
fn waits_a_modal_wm_wrong_also_places_a_window_the_compositor_never_opened() {
    let (mut compositor, mut wm) = served_two();
    start(&mut compositor, 2, Vec::new());
    wm.serve(Mode::Wrong);
    let mut wrong = two_columns(2);
    wrong.commands.push(Command::SetGeometry(SetGeometry {
        window: UNKNOWN_WINDOW,
        rect: Rect {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
        },
    }));
    assert_eq!(answers(&mut compositor), [wrong]);
}

#[test]
fn waits_a_modal_wm_silent_never_answers() {
    let (mut compositor, mut wm) = served_two();
    start(&mut compositor, 2, Vec::new());
    wm.serve(Mode::Silent);
    wm.release();
    assert_eq!(answers(&mut compositor), []);
}

#[test]
fn waits_a_modal_wm_reads_past_a_log_filter_to_the_cycle() {
    let (mut compositor, mut wm) = modal();
    send(&mut compositor, &filter_set(1, Threshold::Info, &[]));
    start(&mut compositor, 7, vec![opened(1)]);
    assert_eq!(wm.serve(Mode::OnTime).events, [opened(1)]);
    assert_one(&hint!("the answers"), &answers(&mut compositor));
}

#[test]
fn a_status_mask_reads_the_hexadecimal_after_its_name() {
    let text = "SigBlk:\t0000000000004003\nSigIgn: 0000000000000000\n";
    assert_eq!(status_mask(text, "SigBlk"), Some(0x4003));
    assert_eq!(status_mask(text, "SigIgn"), Some(0));
}

#[test]
fn a_status_mask_is_none_without_a_hexadecimal_line() {
    assert_eq!(status_mask("", "SigBlk"), None);
    assert_eq!(status_mask("SigBlk: not-hex\n", "SigBlk"), None);
    assert_eq!(status_mask("SigIgn: 0000000000000000\n", "SigBlk"), None);
}

/// A `/proc/<pid>/status` text with `state` and the three masks.
fn status_text(state: &str, pending: u64, shared: u64, blocked: u64) -> String {
    format!(
        "Name:\tcomp\nState:\t{state}\nSigPnd:\t{pending:016x}\n\
         ShdPnd:\t{shared:016x}\nSigBlk:\t{blocked:016x}\nSigIgn:\t0000000000001000\n"
    )
}

/// SIGTERM's bit in a mask: signal 15 is bit 14.
const TERM_BIT: u64 = 1 << 14;

#[test]
fn a_signal_read_says_whether_the_signal_is_held_and_the_thread_sleeps() {
    let term = rustix::process::Signal::TERM.as_raw();
    let read = |state, pending, shared, blocked| {
        signal_read(&status_text(state, pending, shared, blocked), term)
    };
    let clear_asleep = SignalRead {
        clear: true,
        asleep: true,
        gone: false,
    };
    assert_eq!(read("S (sleeping)", 0, 0, 0), Some(clear_asleep));
    assert_eq!(
        read("R (running)", 0, 0, 0),
        Some(SignalRead {
            asleep: false,
            ..clear_asleep
        })
    );
    let held = SignalRead {
        clear: false,
        ..clear_asleep
    };
    assert_eq!(read("S (sleeping)", TERM_BIT, 0, 0), Some(held));
    assert_eq!(read("S (sleeping)", 0, TERM_BIT, 0), Some(held));
    assert_eq!(read("S (sleeping)", 0, 0, TERM_BIT), Some(held));
    // Positive control: another signal's bit holds nothing of SIGTERM.
    assert_eq!(
        read("S (sleeping)", 1, 1 << 13, 1 << 15),
        Some(clear_asleep)
    );
    let gone = SignalRead {
        asleep: false,
        gone: true,
        ..clear_asleep
    };
    assert_eq!(read("Z (zombie)", 0, 0, 0), Some(gone));
    assert_eq!(read("X (dead)", 0, 0, 0), Some(gone));
}

#[test]
fn a_signal_read_is_none_without_the_state_or_a_mask() {
    let term = rustix::process::Signal::TERM.as_raw();
    let full = status_text("S (sleeping)", 0, 0, 0);
    for line in ["State", "SigPnd", "ShdPnd", "SigBlk"] {
        let without = full
            .lines()
            .filter(|text| !text.starts_with(line))
            .collect::<Vec<&str>>()
            .join("\n");
        assert_eq!(signal_read(&without, term), None, "without {line}");
    }
    assert_eq!(signal_read(&full, 0), None, "signal 0");
}

#[test]
fn waits_a_handled_signal_returns_once_the_child_has_exited() {
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command.args(["-c", "exec sleep 60"]);
    });
    let exited = assert_ok!(
        "SIGTERM to a child that it ends",
        binary.signal_handled(rustix::process::Signal::TERM, Duration::from_secs(10))
    );
    assert!(exited, "the handled signal's report that the child exited");
    assert_some!(
        "the child's exit after SIGTERM",
        binary.exited_within(Duration::from_secs(10))
    );
}

/// A shell child that runs `script` once it ignores SIGTERM, with the
/// wait for it to ignore SIGTERM done. The scratch folder holds the
/// file that the shell makes then.
#[track_caller]
fn ignoring_term(script: &str) -> (Binary, TempDir) {
    let scratch = assert_ok!("a scratch folder", tempfile::tempdir());
    let file = scratch.path().join("ignoring");
    let watch = watch_folder(scratch.path(), WatchFlags::CREATE);
    let mut binary = Binary::spawn("/bin/sh", |command| {
        command
            .args(["-c", &format!("trap '' TERM; : > \"$1\"; {script}"), "sh"])
            .arg(&file);
    });
    binary.wait_on_watch(Duration::from_secs(10), &watch, || {
        if file.exists() {
            Ok(())
        } else {
            Err("the shell made no file yet".to_owned())
        }
    });
    (binary, scratch)
}

#[test]
fn waits_a_handled_signal_fails_at_its_deadline_while_the_thread_runs() {
    // A busy loop never sleeps, and it ignores SIGTERM.
    let (mut binary, _scratch) = ignoring_term("while :; do :; done");
    let err = assert_err!(
        "SIGTERM to a child whose main thread never sleeps",
        binary.signal_handled(rustix::process::Signal::TERM, Duration::from_millis(200))
    );
    assert_eq!(err.kind(), ErrorKind::TimedOut, "{err}");
}

#[test]
fn waits_a_handled_signal_returns_once_the_thread_sleeps_with_it_clear() {
    // Positive control of the deadline test: the same ignored SIGTERM,
    // but the main thread sleeps.
    let (mut binary, _scratch) = ignoring_term("exec sleep 60");
    let exited = assert_ok!(
        "SIGTERM to a sleeping child that ignores it",
        binary.signal_handled(rustix::process::Signal::TERM, Duration::from_secs(10))
    );
    assert!(
        !exited,
        "the handled signal's report that the child still runs"
    );
    assert_eq!(
        binary.exited_within(Duration::ZERO),
        None,
        "the child's exit after an ignored SIGTERM"
    );
}
