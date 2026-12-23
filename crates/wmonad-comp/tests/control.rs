//! The control socket of a headless compositor, driven by a plain socket
//! client in the same thread: each exchange lets the compositor handle what
//! the client wrote, then reads what it answered.

#![expect(
    clippy::expect_used,
    reason = "the test client's helpers are test code and should fail loudly"
)]

use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tempfile::TempDir;
use tracing::level_filters::LevelFilter;
use wmonad_comp::ControlError;
use wmonad_comp::headless::Headless;
use wmonad_comp::log::LiveFilter;

/// xkb keycodes: the evdev code plus 8.
const LEFT_META: u32 = 133;
const KEY_Q: u32 = 24;

/// How many compositor dispatches a reply may take to arrive.
const ROUNDS: usize = 8;

/// A headless compositor with its control socket in a fresh runtime
/// directory.
struct Fixture {
    headless: Headless,
    path: PathBuf,
    runtime: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let runtime = tempfile::tempdir().expect("runtime dir");
        let mut headless = Headless::new(1).expect("headless");
        let path = headless
            .listen_control(runtime.path(), OsStr::new("wayland-test"))
            .expect("control socket");
        Self {
            headless,
            path,
            runtime,
        }
    }

    fn connect(&mut self) -> Control {
        self.connect_sending("")
    }

    /// Connect and write `text` before the compositor accepts, as a
    /// one-shot client like `wmonad msg` does.
    fn connect_sending(&mut self, text: &str) -> Control {
        let mut stream = UnixStream::connect(&self.path).expect("connect");
        stream.write_all(text.as_bytes()).expect("write");
        stream.set_nonblocking(true).expect("non-blocking");
        self.headless.dispatch().expect("dispatch");
        Control {
            stream,
            input: Vec::new(),
            closed: false,
        }
    }
}

/// A control client.
struct Control {
    stream: UnixStream,
    input: Vec<u8>,
    /// The compositor closed the connection.
    closed: bool,
}

impl Control {
    fn send(&mut self, text: &str) {
        self.stream.write_all(text.as_bytes()).expect("write");
    }

    /// Let the compositor run, then read whatever arrived.
    fn exchange(&mut self, headless: &mut Headless) {
        headless.dispatch().expect("dispatch");
        let mut buf = [0; 4096];
        loop {
            match self.stream.read(&mut buf) {
                Ok(0) => {
                    self.closed = true;
                    return;
                }
                Ok(read) => self.input.extend_from_slice(&buf[..read]),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return,
                Err(err) => panic!("read: {err}"),
            }
        }
    }

    /// The whole reply lines received so far, decoded.
    fn take_replies(&mut self) -> Vec<Value> {
        let end = self
            .input
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |end| end + 1);
        let lines: Vec<u8> = self.input.drain(..end).collect();
        lines
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).expect("a reply is JSON"))
            .collect()
    }

    /// Send `line` and return the one reply to it.
    fn ask(&mut self, headless: &mut Headless, line: &str) -> Value {
        self.send(line);
        self.send("\n");
        for _ in 0..ROUNDS {
            self.exchange(headless);
            if self.input.contains(&b'\n') {
                break;
            }
        }
        let mut replies = self.take_replies();
        assert_eq!(replies.len(), 1, "one reply to {line}: {replies:?}");
        replies.remove(0)
    }
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).expect("metadata").permissions().mode() & 0o777
}

#[test]
fn control_socket_is_private_and_named_for_its_display() {
    let fixture = Fixture::new();
    let dir = fixture.runtime.path().join("wmonad");
    assert_eq!(fixture.path, dir.join("wayland-test.sock"));
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&fixture.path), 0o600);
}

/// A client that sees the socket's path can connect: the path appears
/// only by a rename, once the socket listens, and never as a file that
/// `bind` made before `listen`.
#[test]
fn control_socket_appears_only_once_it_listens() {
    use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};

    let runtime = tempfile::tempdir().expect("runtime dir");
    let dir = runtime.path().join("wmonad");
    DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("control dir");
    let watch = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).expect("inotify");
    inotify::add_watch(&watch, &dir, WatchFlags::CREATE | WatchFlags::MOVED_TO).expect("watch");
    let mut headless = Headless::new(1).expect("headless");
    let path = headless
        .listen_control(runtime.path(), OsStr::new("wayland-test"))
        .expect("control socket");
    let mut buf = [std::mem::MaybeUninit::uninit(); 4096];
    let mut events = inotify::Reader::new(&watch, &mut buf);
    let mut seen = Vec::new();
    while let Ok(event) = events.next() {
        let name = event
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let how = if event.events().contains(ReadFlags::MOVED_TO) {
            "moved"
        } else {
            "created"
        };
        seen.push((how, name));
    }
    let final_name = path
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(
        seen.contains(&("moved", final_name.clone())),
        "the socket arrives by a rename: {seen:?}"
    );
    assert!(
        !seen.contains(&("created", final_name)),
        "the socket's own name is never created before it listens: {seen:?}"
    );
    // Positive control: it accepts at once.
    UnixStream::connect(&path).expect("connect");
}

#[test]
fn control_tightens_a_loose_directory() {
    let runtime = tempfile::tempdir().expect("runtime dir");
    let dir = runtime.path().join("wmonad");
    DirBuilder::new().mode(0o755).create(&dir).expect("dir");
    let mut headless = Headless::new(1).expect("headless");
    headless
        .listen_control(runtime.path(), OsStr::new("wayland-test"))
        .expect("control socket");
    assert_eq!(mode(&dir), 0o700);
}

#[test]
fn control_refuses_a_file_in_place_of_its_directory() {
    let runtime = tempfile::tempdir().expect("runtime dir");
    fs::write(runtime.path().join("wmonad"), "").expect("file");
    let mut headless = Headless::new(1).expect("headless");
    let result = headless.listen_control(runtime.path(), OsStr::new("wayland-test"));
    assert!(
        matches!(result, Err(ControlError::NotOurs(_))),
        "{result:?}"
    );
}

#[test]
fn control_refuses_a_directory_symlink() {
    let runtime = tempfile::tempdir().expect("runtime dir");
    let elsewhere = tempfile::tempdir().expect("elsewhere");
    std::os::unix::fs::symlink(elsewhere.path(), runtime.path().join("wmonad")).expect("link");
    let mut headless = Headless::new(1).expect("headless");
    let result = headless.listen_control(runtime.path(), OsStr::new("wayland-test"));
    assert!(
        matches!(result, Err(ControlError::NotOurs(_))),
        "{result:?}"
    );
}

#[test]
fn control_needs_an_absolute_runtime_dir_and_a_plain_display_name() {
    let runtime = tempfile::tempdir().expect("runtime dir");
    let mut headless = Headless::new(1).expect("headless");
    let relative = headless.listen_control(Path::new("run"), OsStr::new("wayland-test"));
    assert!(
        matches!(relative, Err(ControlError::NoRuntimeDir)),
        "{relative:?}"
    );
    for name in ["", "../wayland-0", "a/b", ".hidden"] {
        let result = headless.listen_control(runtime.path(), OsStr::new(name));
        assert!(
            matches!(result, Err(ControlError::DisplayName(_))),
            "{name}: {result:?}"
        );
    }
}

#[test]
fn control_replaces_a_stale_socket_file() {
    let runtime = tempfile::tempdir().expect("runtime dir");
    let dir = runtime.path().join("wmonad");
    DirBuilder::new().mode(0o700).create(&dir).expect("dir");
    fs::write(dir.join("wayland-test.sock"), "stale").expect("stale file");
    let mut headless = Headless::new(1).expect("headless");
    let path = headless
        .listen_control(runtime.path(), OsStr::new("wayland-test"))
        .expect("control socket");
    UnixStream::connect(path).expect("the new socket answers");
}

#[test]
fn control_socket_is_removed_with_the_compositor() {
    let fixture = Fixture::new();
    assert!(fixture.path.exists());
    let Fixture { headless, path, .. } = fixture;
    drop(headless);
    assert!(!path.exists());
}

#[test]
fn control_log_level_shows_sets_and_resets_the_live_filter() {
    let mut fixture = Fixture::new();
    let filter = LiveFilter::new("warn,comp.input=debug".parse().expect("directives"));
    fixture.headless.set_log_filter(filter.clone());
    let mut control = fixture.connect();
    let mut ask = |line: &str| control.ask(&mut fixture.headless, line);
    let directives = |reply: &Value| reply["directives"].as_str().map(str::to_owned);
    let shown = ask(r#"{"request":"log-level"}"#);
    assert_eq!(shown["reply"], "log-level");
    assert_eq!(directives(&shown).as_deref(), Some("warn,comp.input=debug"));
    let set = ask(r#"{"request":"log-level","set":"comp.output=trace,error"}"#);
    assert_eq!(
        directives(&set).as_deref(),
        Some("error,comp.input=debug,comp.output=trace")
    );
    // The change reached the filter the process logs through.
    assert_eq!(
        filter.current().level_for("comp.output.mode"),
        LevelFilter::TRACE
    );
    let reset = ask(r#"{"request":"log-level","reset":true}"#);
    assert_eq!(directives(&reset).as_deref(), Some("warn,comp.input=debug"));
    assert_eq!(filter.current().to_string(), "warn,comp.input=debug");
}

#[test]
fn control_log_level_refuses_a_regex_and_keeps_the_filter() {
    let mut fixture = Fixture::new();
    let filter = LiveFilter::new("info".parse().expect("directives"));
    fixture.headless.set_log_filter(filter.clone());
    let mut control = fixture.connect();
    let refused = control.ask(
        &mut fixture.headless,
        r#"{"request":"log-level","set":"comp.in.*=debug"}"#,
    );
    assert_eq!(refused["error"], "directive");
    assert!(
        refused["message"]
            .as_str()
            .is_some_and(|m| m.contains("comp.in.*")),
        "{refused}"
    );
    assert_eq!(filter.current().to_string(), "info");
}

#[test]
fn control_log_level_says_when_there_is_no_live_filter() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"log-level"}"#);
    assert_eq!(reply["error"], "no-log-filter");
}

#[test]
fn control_version_names_the_compositor_version() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"version"}"#);
    assert_eq!(reply["reply"], "version");
    assert_eq!(reply["compositor"], env!("CARGO_PKG_VERSION"));
}

#[test]
fn control_dump_state_lists_the_outputs() {
    let mut fixture = Fixture::new();
    fixture.headless.add_output();
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"dump-state"}"#);
    assert_eq!(reply["reply"], "dump-state");
    let outputs = reply["outputs"].as_array().expect("outputs");
    let names: Vec<&str> = outputs.iter().filter_map(|o| o["name"].as_str()).collect();
    assert_eq!(names, ["headless-1", "headless-2"]);
    assert_eq!(outputs[1]["geometry"]["x"], 1920);
    assert_eq!(outputs[1]["geometry"]["width"], 1920);
    assert_eq!(reply["windows"], Value::Array(Vec::new()));
}

#[test]
fn control_quit_is_acknowledged() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"quit"}"#);
    assert_eq!(reply["reply"], "quit");
}

#[test]
fn control_answers_a_malformed_line_and_keeps_the_connection() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, "{not json");
    assert_eq!(reply["error"], "malformed");
    let after = control.ask(&mut fixture.headless, r#"{"request":"version"}"#);
    assert_eq!(after["reply"], "version");
}

#[test]
fn control_names_an_unknown_request() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"exec"}"#);
    assert_eq!(reply["error"], "unknown-request");
    assert_eq!(reply["request"], "exec");
}

#[test]
fn control_answers_lines_in_order_and_skips_blank_ones() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    control.send("{\"request\":\"version\"}\r\n\n   \n{\"request\":\"exec\"}\n");
    control.exchange(&mut fixture.headless);
    let replies = control.take_replies();
    assert_eq!(replies.len(), 2, "{replies:?}");
    assert_eq!(replies[0]["reply"], "version");
    assert_eq!(replies[1]["error"], "unknown-request");
}

#[test]
fn control_answers_a_last_line_without_a_newline() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    control.send(r#"{"request":"version"}"#);
    control.stream.shutdown(Shutdown::Write).expect("shutdown");
    for _ in 0..ROUNDS {
        control.exchange(&mut fixture.headless);
    }
    let replies = control.take_replies();
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["reply"], "version");
    assert!(control.closed);
}

#[test]
fn control_refuses_a_too_long_line_and_closes() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    control.send(&" ".repeat(64 * 1024));
    for _ in 0..ROUNDS {
        control.exchange(&mut fixture.headless);
    }
    let replies = control.take_replies();
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["error"], "too-long");
    assert!(control.closed, "the connection is closed");
}

#[test]
fn control_keeps_answering_after_mod_q() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    fixture.headless.key(LEFT_META, true);
    assert!(fixture.headless.key(KEY_Q, true).is_some());
    fixture.headless.key(KEY_Q, false);
    fixture.headless.key(LEFT_META, false);
    let reply = control.ask(&mut fixture.headless, r#"{"request":"version"}"#);
    assert_eq!(reply["reply"], "version");
}

/// Send `count` version requests, letting the compositor run after each
/// write, and read the replies as they come only when `reading`. Then read
/// what is left. Returns how many replies arrived and whether the
/// compositor closed the connection.
fn flood(reading: bool, count: usize) -> (usize, bool) {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    let batch = "{\"request\":\"version\"}\n".repeat(256);
    let mut replies = 0;
    for _ in 0..count / 256 {
        let mut rest = batch.as_bytes();
        while !rest.is_empty() {
            match control.stream.write(rest) {
                Ok(written) => rest = &rest[written..],
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                    ) =>
                {
                    return (replies, true);
                }
                Err(err) => panic!("write: {err}"),
            }
            fixture.headless.dispatch().expect("dispatch");
            if reading {
                control.exchange(&mut fixture.headless);
                replies += control.take_replies().len();
            }
        }
    }
    for _ in 0..ROUNDS {
        control.exchange(&mut fixture.headless);
        replies += control.take_replies().len();
        if control.closed {
            break;
        }
    }
    (replies, control.closed)
}

#[test]
fn control_drops_a_client_that_stops_reading() {
    // Positive control: a client that reads gets every reply and stays.
    let (replies, closed) = flood(true, 8 * 1024);
    assert_eq!(replies, 8 * 1024);
    assert!(!closed, "a reading client stays connected");

    // Over 1 MiB of replies with nobody reading.
    let (_, dropped) = flood(false, 64 * 1024);
    assert!(dropped, "a client that stops reading is dropped");
}

#[test]
fn control_serves_128_clients_and_tells_the_next_one_it_is_busy() {
    let mut fixture = Fixture::new();
    let mut clients: Vec<Control> = (0..128).map(|_| fixture.connect()).collect();
    // Positive control: the 128th client is served.
    let last = clients.last_mut().expect("a client");
    let reply = last.ask(&mut fixture.headless, r#"{"request":"version"}"#);
    assert_eq!(reply["reply"], "version");

    let mut extra = fixture.connect_sending("{\"request\":\"version\"}\n");
    extra.exchange(&mut fixture.headless);
    let replies = extra.take_replies();
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["error"], "busy");
    assert!(extra.closed, "the 129th client is closed");

    // A client that leaves makes room for one more.
    clients.pop();
    fixture.headless.dispatch().expect("dispatch");
    let mut next = fixture.connect();
    let next_reply = next.ask(&mut fixture.headless, r#"{"request":"version"}"#);
    assert_eq!(next_reply["reply"], "version");
}
