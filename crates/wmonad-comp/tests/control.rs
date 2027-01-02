//! The control socket of a headless compositor, driven by a plain socket
//! client in the same thread: each exchange lets the compositor handle what
//! the client wrote, then reads what it answered.

#![expect(
    clippy::expect_used,
    reason = "the test client's helpers are test code and should fail loudly"
)]

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;

use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use test_assert::{
    assert_contains, assert_elem, assert_exactly, assert_matches, assert_not_elem, assert_ok,
    assert_one, assert_some, assert_that, hint,
};
use tracing::level_filters::LevelFilter;
use wmonad_comp::ControlError;
use wmonad_comp::chords::{BusyPolicy, ReservedAction};
use wmonad_comp::headless::Headless;

use wmonad_comp::log::{
    Caps, Draft, Hub, LIVE_TARGETS, Level, LiveFilter, Process, QueueCaps, Target,
};
use wmonad_proto::generated::log::{Level as WireLevel, LogBatch, LogFilterSet, Threshold};
use wmonad_proto::generated::session::ManageStart;
use wmonad_proto::generated::version::{MAJOR, MINOR};
use wmonad_test_support::clock::{FakeClock, RealDeadline};
use wmonad_test_support::control::{Control, Fixture, ROUNDS, WatchedRuntime, follower_lines};
use wmonad_test_support::fs::{make_dir, mode};
use wmonad_test_support::keys::{LEFT_META, Q, chord};
use wmonad_test_support::socket::{connect_at, short_temp_dir};
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::log::{filter_set, record};
use wmonad_test_support::wm::modes::{ModalWm, Mode};
use wmonad_test_support::wm::{FakeWm, FakeWmProgram, version};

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
    use rustix::fs::inotify::{self, ReadFlags};

    let watched = WatchedRuntime::new();
    let mut headless = Headless::new(1).expect("headless");
    let path = headless
        .listen_control(watched.runtime.path(), OsStr::new("wayland-test"))
        .expect("control socket");
    let mut buf = [std::mem::MaybeUninit::uninit(); 4096];
    let mut events = inotify::Reader::new(&watched.watch, &mut buf);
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
    // The socket arrives by a rename.
    assert_elem!(
        "the events in the socket's folder",
        &("moved", final_name.clone()),
        &seen
    );
    // The socket's own name is never created before it listens.
    assert_not_elem!(
        "the events in the socket's folder",
        &("created", final_name),
        &seen
    );
    // Positive control: it accepts at once.
    connect_at(&path).expect("connect");
}

#[test]
fn control_tightens_a_loose_directory() {
    let runtime = short_temp_dir();
    let dir = runtime.path().join("wmonad");
    make_dir(&dir, 0o755);
    let mut headless = Headless::new(1).expect("headless");
    headless
        .listen_control(runtime.path(), OsStr::new("wayland-test"))
        .expect("control socket");
    assert_eq!(mode(&dir), 0o700);
}

#[test]
fn control_refuses_a_file_in_place_of_its_directory() {
    let runtime = short_temp_dir();
    fs::write(runtime.path().join("wmonad"), "").expect("file");
    let mut headless = Headless::new(1).expect("headless");
    assert_matches!(
        "the listening over a file in place of the folder",
        headless.listen_control(runtime.path(), OsStr::new("wayland-test")),
        Err(ControlError::NotOurs(_))
    );
}

#[test]
fn control_refuses_a_directory_symlink() {
    let runtime = short_temp_dir();
    let elsewhere = tempfile::tempdir().expect("elsewhere");
    std::os::unix::fs::symlink(elsewhere.path(), runtime.path().join("wmonad")).expect("link");
    let mut headless = Headless::new(1).expect("headless");
    assert_matches!(
        "the listening over a link in place of the folder",
        headless.listen_control(runtime.path(), OsStr::new("wayland-test")),
        Err(ControlError::NotOurs(_))
    );
}

#[test]
fn control_needs_an_absolute_runtime_dir_and_a_plain_display_name() {
    let runtime = short_temp_dir();
    let mut headless = Headless::new(1).expect("headless");
    assert_matches!(
        "the listening in a relative runtime folder",
        headless.listen_control(Path::new("run"), OsStr::new("wayland-test")),
        Err(ControlError::NoRuntimeDir)
    );
    for name in ["", "../wayland-0", "a/b", ".hidden"] {
        assert_matches!(
            hint: hint!("the listening for the display named").with(format_args!("{name:?}")),
            headless.listen_control(runtime.path(), OsStr::new(name)),
            Err(ControlError::DisplayName(_))
        );
    }
}

#[test]
fn control_replaces_a_stale_socket_file() {
    let runtime = short_temp_dir();
    let dir = runtime.path().join("wmonad");
    make_dir(&dir, 0o700);
    fs::write(dir.join("wayland-test.sock"), "stale").expect("stale file");
    let mut headless = Headless::new(1).expect("headless");
    let path = headless
        .listen_control(runtime.path(), OsStr::new("wayland-test"))
        .expect("control socket");
    connect_at(&path).expect("the new socket answers");
}

#[test]
fn control_socket_is_removed_with_the_compositor() {
    let fixture = Fixture::new();
    assert_that!(
        "the socket's path while the compositor runs",
        "a path that exists",
        &fixture.path,
        |path| path.exists()
    );
    let Fixture { headless, path, .. } = fixture;
    drop(headless);
    assert_that!(
        "the socket's path after the compositor is gone",
        "a path that does not exist",
        &path,
        |path| !path.exists()
    );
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
    let message = assert_some(
        &hint!("the message, as text, of the refusal").with(&refused),
        refused.get("message").and_then(Value::as_str),
    );
    assert_contains!("the refusal's message", "comp.in.*", message);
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
    assert_eq!(
        reply.get("wm"),
        Some(&Value::Null),
        "the WM part with no WM joined"
    );
}

#[test]
fn control_version_names_the_joined_wm_s_agreed_version_and_build() {
    let mut fixture = Fixture::with_clock(FakeClock::at(jiff::Timestamp::UNIX_EPOCH));
    // Agreed on 1.0, below this build's newest minor, so the reply names
    // the agreed version, not this side's.
    let (mut agreed, _wm) = FakeWm::agreed_at(0, Vec::new());
    agreed.build = Some("wmonad 0.1.0 (abc123)".to_owned());
    fixture.headless.join_wm(agreed);
    let mut control = fixture.connect();
    assert_eq!(
        wm_part(&mut control, &mut fixture.headless),
        Some(json!({"protocol": "1.0", "build": "wmonad 0.1.0 (abc123)"}))
    );
}

#[test]
fn control_version_names_the_wm_that_joined_last() {
    let mut fixture = Fixture::with_clock(FakeClock::at(jiff::Timestamp::UNIX_EPOCH));
    let mut built = |build: &str| {
        let (mut agreed, wm) = FakeWm::agreed(Vec::new());
        agreed.build = Some(build.to_owned());
        fixture.headless.join_wm(agreed);
        wm
    };
    let first = built("first");
    let _second = built("second");
    let mut control = fixture.connect();
    // The first WM's socket closing ends nothing of the second's session.
    first.close();
    for _ in 0..ROUNDS {
        let part = wm_part(&mut control, &mut fixture.headless).unwrap_or_default();
        assert_eq!(part["build"], "second");
    }
}

#[test]
fn control_version_names_a_supervised_wm_after_its_hello() {
    let mut fixture = Fixture::with_clock(FakeClock::at(jiff::Timestamp::UNIX_EPOCH));
    fixture
        .headless
        .supervise_wm(FakeWmProgram::hello(vec![version(1, 0)]).command());
    let mut control = fixture.connect();
    let joined = control.wait_joined(&mut fixture.headless);
    assert_eq!(joined, json!({"protocol": "1.0", "build": null}));
}

#[test]
fn control_version_of_a_wm_whose_hello_named_no_build_has_none() {
    let (mut fixture, _wm) = with_joined_wm();
    let mut control = fixture.connect();
    assert_eq!(
        wm_part(&mut control, &mut fixture.headless),
        Some(json!({"protocol": format!("{MAJOR}.{MINOR}"), "build": null}))
    );
}

#[test]
fn control_version_has_no_wm_part_once_the_wm_s_session_ended() {
    let (mut fixture, wm) = with_joined_wm();
    let mut control = fixture.connect();
    wm.close();
    let ended = until_filled("a version reply with no WM part", &mut None, |got| {
        let part = wm_part(&mut control, &mut fixture.headless);
        if !part.as_ref().is_some_and(Value::is_object) {
            *got = Some(part);
        }
    });
    assert_eq!(ended, Some(Value::Null));
}

#[test]
fn control_dump_state_lists_the_outputs() {
    let mut fixture = Fixture::new();
    fixture.headless.add_output();
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"dump-state"}"#);
    assert_eq!(reply["reply"], "dump-state");
    let outputs = assert_some(
        &hint!("the outputs, as an array, of the reply").with(&reply),
        reply.get("outputs").and_then(Value::as_array),
    );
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
    let [version, unknown] = assert_exactly!(
        "the replies to two requests among blank lines",
        control.take_replies()
    );
    assert_eq!(version["reply"], "version");
    assert_eq!(unknown["error"], "unknown-request");
}

#[test]
fn control_answers_a_last_line_without_a_newline() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    control.send(r#"{"request":"version"}"#);
    control
        .stream()
        .shutdown(Shutdown::Write)
        .expect("shutdown");
    for _ in 0..ROUNDS {
        control.exchange(&mut fixture.headless);
    }
    let reply = assert_one!(
        "the replies to a last line without a newline",
        control.take_replies()
    );
    assert_eq!(reply["reply"], "version");
    assert_that!(
        "the client after its last line was answered",
        "a connection the compositor closed",
        &control,
        Control::closed
    );
}

#[test]
fn control_refuses_a_too_long_line_and_closes() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    control.send(&" ".repeat(64 * 1024));
    for _ in 0..ROUNDS {
        control.exchange(&mut fixture.headless);
    }
    let reply = assert_one!("the replies to a too long line", control.take_replies());
    assert_eq!(reply["error"], "too-long");
    assert_that!(
        "the client that sent a too long line",
        "a connection the compositor closed",
        &control,
        Control::closed
    );
}

#[test]
fn control_keeps_answering_after_mod_q() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    assert_eq!(
        chord(&mut fixture.headless, &[LEFT_META], Q),
        Some(ReservedAction::RestartWm(BusyPolicy::Queue)),
        "the action of mod+q"
    );
    let reply = control.ask(&mut fixture.headless, r#"{"request":"version"}"#);
    assert_eq!(reply["reply"], "version");
}

/// Send `count` version requests, letting the compositor run after each
/// write, and read the replies as they come only when `reading`. Then read
/// what is left. Returns how many replies arrived and whether the
/// compositor closed the connection.
#[track_caller]
fn flood(reading: bool, count: usize) -> (usize, bool) {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    let batch = "{\"request\":\"version\"}\n".repeat(256);
    let mut replies = 0;
    for _ in 0..count / 256 {
        let mut rest = batch.as_bytes();
        while !rest.is_empty() {
            match write_some(control.stream(), rest) {
                Written::Bytes(written) => rest = &rest[written..],
                Written::Full => {}
                Written::Closed => return (replies, true),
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
        if control.closed() {
            break;
        }
    }
    (replies, control.closed())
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

/// How a client that writes without pause and never reads came to stop.
#[derive(Debug, PartialEq, Eq)]
enum Stopped {
    /// The compositor dropped it, so a write failed.
    Dropped,
    /// It wrote until its own deadline: nothing dropped it.
    Deadline,
    /// A write waited past its timeout: the compositor stopped reading and
    /// did not drop it.
    Stuck,
}

/// A client on its own thread writes version requests without pause and
/// never reads its replies. The compositor must still turn its loop, so it
/// sees the client's unread replies pass 1 MiB and drops it, long before
/// the client's own deadline.
#[test]
fn waits_a_client_that_writes_without_pause_cannot_hold_the_loop() {
    let mut fixture = Fixture::new();
    let mut stream = connect_at(&fixture.path).expect("connect");
    stream
        .set_write_timeout(Some(std::time::Duration::from_secs(2)))
        .expect("a write timeout");
    let writer = std::thread::spawn(move || {
        let batch = "{\"request\":\"version\"}\n".repeat(256);
        let deadline = RealDeadline::after(std::time::Duration::from_secs(10));
        while !deadline.passed() {
            match stream.write_all(batch.as_bytes()) {
                Ok(()) => {}
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Stopped::Stuck;
                }
                Err(_) => return Stopped::Dropped,
            }
        }
        Stopped::Deadline
    });
    while !writer.is_finished() {
        fixture.headless.dispatch().expect("dispatch");
    }
    assert_eq!(writer.join().expect("the writer"), Stopped::Dropped);
    // Positive control: the loop still serves another client.
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"version"}"#);
    assert_eq!(reply["reply"], "version");
}

/// Blank lines past the 64 reads of 4096 bytes a dispatch may
/// take, with one request after them, are answered only after the
/// timer resumes its read. The dispatch that first reads answers
/// nothing and puts the rest off. Nothing arrives after that, and
/// the client reads nothing, so the edge-triggered source does not
/// fire again: only the timer reads the rest, and only then does
/// the request after the blanks get its reply.
#[test]
fn waits_a_request_after_the_read_budget_is_answered_only_after_the_timer_reads_the_rest() {
    // 64 reads of 4096 bytes of blank lines, which get no reply,
    // then one version request. The dispatch that reads the 64
    // buffers leaves the request unread, so a reply can come only
    // from a later read of it.
    const BLANKS: usize = 64 * 4096;
    const TOTAL: usize = BLANKS + 22;
    let mut fixture = Fixture::new();
    let mut stream = connect_at(&fixture.path).expect("connect");
    // The send buffer must hold the whole request before the first
    // dispatch that reads. With the default buffer, a dispatch reads
    // what is there, finds the socket empty and puts nothing off, so
    // the timer never runs. The kernel doubles the value set.
    assert_ok!(
        "a send buffer holding the whole request",
        rustix::net::sockopt::set_socket_send_buffer_size(&stream, TOTAL)
    );
    let mut request = "\n".repeat(BLANKS);
    request.push_str("{\"request\":\"version\"}\n");
    assert_eq!(request.len(), TOTAL);
    let (written, done) = std::sync::mpsc::channel();
    let mut writer_stream = stream.try_clone().expect("clone the client's socket");
    std::thread::spawn(move || {
        let result = writer_stream.write_all(request.as_bytes());
        let _unused = written.send(result);
    });
    // The writer stops before any dispatch, so no new data can wake
    // the edge-triggered source after the first dispatch reads.
    match done.recv_timeout(std::time::Duration::from_secs(10)) {
        Ok(Ok(())) => {}
        Ok(Err(err)) => panic!("the writer writing the {TOTAL}-byte request: {err}"),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            panic!("the writer had not written the {TOTAL}-byte request after 10 s")
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            panic!("the writer ended in a panic")
        }
    }
    stream
        .set_nonblocking(true)
        .expect("make the client non-blocking");
    // One dispatch takes the client, the next reads 64 buffers and
    // puts the rest off. The client reads nothing between them, so
    // no writability edge can fire the source again either.
    fixture
        .headless
        .dispatch()
        .expect("dispatch the compositor");
    fixture
        .headless
        .dispatch()
        .expect("dispatch the compositor");
    let mut pending: Vec<u8> = Vec::new();
    let mut replies: Vec<Value> = Vec::new();
    take_arrived(&mut stream, &mut pending, &mut replies);
    assert_eq!(replies.len(), 0, "replies before the timer reads the rest");
    fixture
        .headless
        .dispatch()
        .expect("dispatch the compositor");
    take_arrived(&mut stream, &mut pending, &mut replies);
    let [reply] = assert_exactly!("the replies once the timer reads the rest", replies);
    assert_eq!(reply["reply"], "version");
}

/// Read what arrived on a non-blocking client socket into `pending`,
/// then move every whole reply line from it into `replies`, leaving
/// a partial line in `pending`.
#[track_caller]
fn take_arrived(stream: &mut UnixStream, pending: &mut Vec<u8>, replies: &mut Vec<Value>) {
    let mut buf = [0; 4096];
    loop {
        match io::Read::read(stream, &mut buf) {
            Ok(0) => panic!("the compositor closed the connection"),
            Ok(read) => pending.extend_from_slice(&buf[..read]),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
            Err(err) => panic!("read the reply: {err}"),
        }
    }
    let end = pending
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |end| end + 1);
    let lines: Vec<u8> = pending.drain(..end).collect();
    for line in lines
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        replies.push(serde_json::from_slice(line).expect("a JSON reply"));
    }
}

/// A client's threads write blank lines, which get no reply, until the
/// compositor has finished ten dispatches, then the client sends a version
/// request and reads its reply. No reply ever passes the backlog, so only
/// the read budget lets the compositor finish dispatches while the client
/// writes: without it, one dispatch reads until the writers' deadline. The
/// client stays, and its request is answered.
#[test]
fn waits_a_client_that_writes_blank_lines_without_pause_lets_the_loop_turn() {
    let mut fixture = Fixture::new();
    let stream = connect_at(&fixture.path).expect("connect");
    // A compositor that stops reading fails a write here, not the harness.
    // Four writers share the socket, so one may wait while the others
    // write: the timeout is far above any one dispatch.
    stream
        .set_write_timeout(Some(std::time::Duration::from_secs(10)))
        .expect("a write timeout");
    // The writers stop once the loop has turned, or at the test's own
    // deadline, after which the count below fails.
    let stop = Arc::new(AtomicBool::new(false));
    let deadline = RealDeadline::after(std::time::Duration::from_secs(10));
    // Several writers keep the socket full, so a read never finds it empty.
    let blank_writers: Vec<_> = (0..4)
        .map(|_| {
            let mut writer = stream.try_clone().expect("clone the client's socket");
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let blanks = "\n".repeat(64 * 1024);
                while !stop.load(Ordering::Relaxed) && !deadline.passed() {
                    writer
                        .write_all(blanks.as_bytes())
                        .expect("write blank lines");
                }
            })
        })
        .collect();
    // Dispatches go on after the stop, so a writer blocked on a full
    // socket finishes its write; only those before it count.
    let mut finished = 0;
    while !blank_writers
        .iter()
        .all(std::thread::JoinHandle::is_finished)
    {
        fixture.headless.dispatch().expect("dispatch");
        if !stop.load(Ordering::Relaxed) {
            finished += 1;
            if finished == 10 {
                stop.store(true, Ordering::Relaxed);
            }
        }
    }
    for writer in blank_writers {
        writer.join().expect("a writer");
    }
    // The writers may leave the socket full, so the request goes out
    // between dispatches, as the compositor drains it.
    let mut client = stream;
    client.set_nonblocking(true).expect("non-blocking");
    let mut request: &[u8] = b"{\"request\":\"version\"}\n";
    for _ in 0..ROUNDS * 64 {
        if request.is_empty() {
            break;
        }
        fixture.headless.dispatch().expect("dispatch");
        match client.write(request) {
            Ok(written) => request = &request[written..],
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => panic!("write the request: {err}"),
        }
    }
    assert_that!(
        "what is left of the request",
        "nothing",
        &request.len(),
        |left| *left == 0
    );
    assert_that!(
        "the dispatches finished while the client wrote",
        "at least 10",
        &finished,
        |n| *n >= 10
    );
    let mut reply = Vec::new();
    for _ in 0..ROUNDS * 64 {
        fixture.headless.dispatch().expect("dispatch");
        let mut buf = [0; 4096];
        match io::Read::read(&mut client, &mut buf) {
            Ok(0) => break,
            Ok(read) => reply.extend_from_slice(&buf[..read]),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => panic!("read the reply: {err}"),
        }
        if reply.ends_with(b"\n") {
            break;
        }
    }
    let reply: Value = serde_json::from_slice(&reply).expect("one JSON reply");
    assert_eq!(reply["reply"], "version");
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
    let busy = assert_one!("the replies to the 129th client", extra.take_replies());
    assert_eq!(busy["error"], "busy");
    assert_that!(
        "the 129th client",
        "a connection the compositor closed",
        &extra,
        Control::closed
    );

    // A client that leaves makes room for one more.
    clients.pop();
    fixture.headless.dispatch().expect("dispatch");
    let mut next = fixture.connect();
    let next_reply = next.ask(&mut fixture.headless, r#"{"request":"version"}"#);
    assert_eq!(next_reply["reply"], "version");
}

/// The `wm` part of the reply to a `version` request, if the reply has one.
#[track_caller]
fn wm_part(control: &mut Control, headless: &mut Headless) -> Option<Value> {
    control
        .ask(headless, r#"{"request":"version"}"#)
        .get("wm")
        .cloned()
}

/// A fixture with a fake WM joined, its hello naming no build.
#[track_caller]
fn with_joined_wm() -> (Fixture, FakeWm) {
    let mut fixture = Fixture::with_clock(FakeClock::at(jiff::Timestamp::UNIX_EPOCH));
    let wm = FakeWm::join(&mut fixture.headless);
    (fixture, wm)
}

/// A compositor on its control socket, with a fake WM joined that serves
/// its cycles in modes.
#[track_caller]
fn with_modal_wm() -> (Fixture, ModalWm) {
    let (fixture, wm) = with_joined_wm();
    (fixture, ModalWm::new(wm))
}

/// What a write to the compositor came to.
enum Written {
    /// It took this many bytes.
    Bytes(usize),
    /// Its buffer is full for now.
    Full,
    /// It closed the connection.
    Closed,
}

/// Write what of `bytes` the socket takes now.
#[track_caller]
fn write_some(mut stream: &UnixStream, bytes: &[u8]) -> Written {
    match Write::write(&mut stream, bytes) {
        Ok(written) => Written::Bytes(written),
        Err(err) if err.kind() == io::ErrorKind::WouldBlock => Written::Full,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
            ) =>
        {
            Written::Closed
        }
        Err(err) => panic!("write: {err}"),
    }
}

/// No reply arrives while the compositor runs [`ROUNDS`] times, as before
/// the WM answers.
#[track_caller]
fn assert_no_reply(control: &mut Control, headless: &mut Headless) {
    let replies = replies_after_rounds(control, headless);
    assert_eq!(
        replies,
        Vec::<Value>::new(),
        "replies before the WM answered"
    );
}

/// Let the compositor run [`ROUNDS`] times, reading what arrives, and
/// return the replies.
#[track_caller]
fn replies_after_rounds(control: &mut Control, headless: &mut Headless) -> Vec<Value> {
    for _ in 0..ROUNDS {
        control.exchange(headless);
    }
    control.take_replies()
}

#[test]
fn control_settled_answers_at_once_without_a_wm() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"settled"}"#);
    assert_eq!(reply["reply"], "settled");
}

#[test]
fn control_settled_waits_for_the_wm_to_answer_its_cycle() {
    let (mut fixture, mut wm) = with_modal_wm();
    let mut control = fixture.connect();
    // The request after `settled` waits behind it, so the replies keep
    // the order of the requests.
    control.send("{\"request\":\"settled\"}\n{\"request\":\"version\"}\n");
    assert_no_reply(&mut control, &mut fixture.headless);
    wm.serve(Mode::OnTime);
    let [settled, version] = assert_exactly!(
        "the replies once the WM answered its cycle",
        replies_after_rounds(&mut control, &mut fixture.headless)
    );
    assert_eq!(settled["reply"], "settled");
    assert_eq!(version["reply"], "version");
}

#[test]
fn control_settled_waits_while_a_supervised_wm_starts() {
    let mut fixture = Fixture::new();
    fixture
        .headless
        .supervise_wm(FakeWmProgram::silent().command());
    let mut control = fixture.connect();
    control.send("{\"request\":\"settled\"}\n");
    let replies = replies_after_rounds(&mut control, &mut fixture.headless);
    assert_eq!(replies, Vec::<Value>::new(), "replies while the WM starts");
}

#[test]
fn control_settled_answers_once_the_supervisor_gives_up() {
    let mut fixture = Fixture::new();
    // A WM that exits at once fails each start, and the chain of one ends.
    fixture
        .headless
        .supervise_wm(FakeWmProgram::exits(1).command());
    let mut control = fixture.connect();
    control.send("{\"request\":\"settled\"}\n");
    let reply = until_filled(
        "the settled reply after the supervisor gave up",
        &mut None,
        |got| {
            control.exchange(&mut fixture.headless);
            *got = control.take_replies().into_iter().next();
        },
    );
    assert_eq!(reply["reply"], "settled");
}

#[test]
fn control_settled_answers_a_client_that_hung_up_then_closes() {
    let (mut fixture, mut wm) = with_modal_wm();
    let mut control = fixture.connect();
    control.send("{\"request\":\"settled\"}\n");
    control
        .stream()
        .shutdown(Shutdown::Write)
        .expect("shutdown");
    assert_no_reply(&mut control, &mut fixture.headless);
    assert_that!(
        "the client whose reply waits",
        "a connection still open",
        &control,
        |control| !control.closed()
    );
    wm.serve(Mode::OnTime);
    let reply = assert_one!(
        "the replies once the WM answered",
        replies_after_rounds(&mut control, &mut fixture.headless)
    );
    assert_eq!(reply["reply"], "settled");
    assert_that!(
        "the client that hung up, once answered",
        "a connection the compositor closed",
        &control,
        Control::closed
    );
}

#[test]
fn control_settled_frees_the_slot_of_a_client_that_closed_while_it_waited() {
    let (mut fixture, _wm) = with_modal_wm();
    // More waiting clients than the socket serves at once (128), each
    // gone for good before the WM answers.
    for _ in 0..130 {
        let control = fixture.connect_sending("{\"request\":\"settled\"}\n");
        drop(control);
        fixture
            .headless
            .dispatch()
            .expect("dispatch the compositor");
    }
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"version"}"#);
    assert_eq!(reply["reply"], "version");
}

#[test]
fn control_settled_drops_a_client_that_sends_too_much_behind_it() {
    let (mut fixture, _wm) = with_modal_wm();
    let control = fixture.connect();
    let stream = control.stream();
    Write::write_all(&mut &*stream, b"{\"request\":\"settled\"}\n").expect("write");
    let chunk = "{\"request\":\"version\"}\n".repeat(1024);
    // Twice the 1 MiB a waiting client may send, unless the compositor
    // closes first. A close with input unread resets the connection.
    let mut sent = 0;
    let mut dropped = false;
    while sent < 2 * 1024 * 1024 && !dropped {
        match write_some(stream, chunk.as_bytes()) {
            Written::Bytes(written) => sent += written,
            Written::Full => {}
            Written::Closed => dropped = true,
        }
        fixture
            .headless
            .dispatch()
            .expect("dispatch the compositor");
    }
    let mut buf = [0; 4096];
    let read = io::Read::read(&mut &*stream, &mut buf).map_err(|err| err.kind());
    assert_matches!(
        "the read on the client that sent too much behind a waiting reply",
        read,
        Ok(0) | Err(io::ErrorKind::ConnectionReset)
    );
}

#[test]
fn control_settled_holds_a_last_line_without_a_newline_until_it_settles() {
    let (mut fixture, mut wm) = with_modal_wm();
    let mut control = fixture.connect();
    control.send("{\"request\":\"settled\"}\n{\"request\":\"version\"}");
    control
        .stream()
        .shutdown(Shutdown::Write)
        .expect("shutdown");
    assert_no_reply(&mut control, &mut fixture.headless);
    wm.serve(Mode::OnTime);
    let [settled, version] = assert_exactly!(
        "the replies once the WM answered",
        replies_after_rounds(&mut control, &mut fixture.headless)
    );
    assert_eq!(settled["reply"], "settled");
    assert_eq!(version["reply"], "version");
    assert_that!(
        "the client that hung up, once answered",
        "a connection the compositor closed",
        &control,
        Control::closed
    );
}

/// A fixture whose compositor keeps a log ring, with the records `messages`.
fn with_log(messages: &[&str]) -> (Fixture, Arc<Hub>) {
    let clock = FakeClock::at(jiff::Timestamp::UNIX_EPOCH);
    let mut fixture = Fixture::with_clock(clock.clone());
    let hub = Hub::new(clock);
    for message in messages {
        log(&hub, message);
    }
    fixture.headless.set_log_hub(Arc::clone(&hub));
    (fixture, hub)
}

/// Add a record with the message `message` to `hub`.
#[track_caller]
fn log(hub: &Hub, message: &str) {
    let target = assert_some!("the test's target", Target::new("comp.test").ok());
    hub.record(
        Process::Comp,
        Draft::new(Level::Info, target, message.to_owned()),
    );
}

#[test]
fn waits_control_log_sends_the_ring_and_closes() {
    let (mut fixture, _hub) = with_log(&["a", "b"]);
    let mut control = fixture.connect_sending("{\"request\":\"log\"}\n");
    let said = follower_lines(&mut control, &mut fixture.headless, |_, closed| closed);
    assert_eq!(said, ["a", "b"]);
}

#[test]
fn waits_control_log_with_a_filter_sends_only_what_it_lets_through() {
    let (mut fixture, hub) = with_log(&["a"]);
    hub.record(
        Process::Wm,
        Draft::new(
            Level::Info,
            assert_ok!("the layout's target", Target::new("wm.layout")),
            "laid out".to_owned(),
        ),
    );
    let mut control =
        fixture.connect_sending("{\"request\":\"log\",\"filter\":\"wm.layout=info\"}\n");
    let said = follower_lines(&mut control, &mut fixture.headless, |_, closed| closed);
    assert_eq!(said, ["laid out"]);
}

#[test]
fn waits_control_log_follow_sends_the_ring_then_each_new_record() {
    let (mut fixture, hub) = with_log(&["a"]);
    let mut control = fixture.connect_sending("{\"request\":\"log\",\"follow\":true}\n");
    let ring = follower_lines(&mut control, &mut fixture.headless, |said, _| {
        said.last().is_some_and(|last| last == "log:caught-up")
    });
    assert_eq!(ring, ["a", "log:caught-up"]);
    log(&hub, "b");
    let live = follower_lines(&mut control, &mut fixture.headless, |said, _| {
        !said.is_empty()
    });
    assert_eq!(live, ["b"]);
}

/// A compositor whose hub keeps to the live filter `session`, with ring
/// and sink queues of `caps`, and a fake WM joined to it that has read its
/// first filter and its first cycle.
#[track_caller]
fn following_fixture(session: &str, caps: Caps) -> (Fixture, Arc<Hub>, LiveFilter, FakeWm) {
    let clock = FakeClock::at(jiff::Timestamp::UNIX_EPOCH);
    let mut fixture = Fixture::with_clock(clock.clone());
    let live = LiveFilter::new(assert_ok!("the session's directives", session.parse()));
    let hub = Hub::filtered(clock, caps, live.clone());
    fixture.headless.set_log_filter(live.clone());
    fixture.headless.set_log_hub(Arc::clone(&hub));
    let mut wm = FakeWm::join(&mut fixture.headless);
    assert_ok!("the dispatch", fixture.headless.dispatch());
    let _filter: LogFilterSet = wm.read_message();
    let _first: ManageStart = wm.read_message();
    (fixture, hub, live, wm)
}

/// Run the compositor until the WM has something to read, and read it.
#[track_caller]
fn next_filter(fixture: &mut Fixture, wm: &mut FakeWm) -> LogFilterSet {
    until_filled("the WM's next filter", &mut None, |sent| {
        assert_ok!("the dispatch", fixture.headless.dispatch());
        if wm.has_input() {
            *sent = Some(());
        }
    });
    wm.read_message()
}

/// The request of a follower with its own filter, `wm.layout=trace`.
const RAISED: &str = "{\"request\":\"log\",\"follow\":true,\"filter\":\"wm.layout=trace\"}\n";

/// Connect a follower with the filter of [`RAISED`], and run the
/// compositor until it has caught up and the WM has read the raised
/// filter, which it returns.
#[track_caller]
fn raised_follower(fixture: &mut Fixture, wm: &mut FakeWm) -> (Control, LogFilterSet) {
    let mut control = fixture.connect_sending(RAISED);
    follower_lines(&mut control, &mut fixture.headless, |said, _| {
        said.last().is_some_and(|last| last == "log:caught-up")
    });
    let raised = next_filter(fixture, wm);
    (control, raised)
}

/// The messages of the records the hub's ring holds, oldest first.
fn ring_messages(hub: &Hub) -> Vec<String> {
    hub.ring()
        .iter()
        .map(|record| record.draft().message.clone())
        .collect()
}

#[test]
fn waits_a_followers_filter_reaches_the_wm_as_it_comes_and_goes() {
    let (mut fixture, hub, live, mut wm) = following_fixture("info,wm=debug", Caps::default());
    let (mut control, raised) = raised_follower(&mut fixture, &mut wm);
    assert_eq!(
        raised,
        filter_set(
            2,
            Threshold::Info,
            &[("wm", Threshold::Debug), ("wm.layout", Threshold::Trace)]
        )
    );
    wm.send_message(&LogBatch {
        records: vec![
            record(WireLevel::Trace, "wm.layout", "raised"),
            record(WireLevel::Debug, "wm", "kept"),
            // Neither the session nor the follower takes it.
            record(WireLevel::Trace, "wm", "made under an old filter"),
            record(WireLevel::Info, "wm.layout", "last"),
        ],
        dropped: 0,
        filter_generation: 2,
    });
    // The follower's filter narrows what it gets: the session's `kept`
    // is no `wm.layout` record.
    let live_lines = follower_lines(&mut control, &mut fixture.headless, |said, _| {
        said.last().is_some_and(|last| last == "last")
    });
    assert_eq!(live_lines, ["raised", "last"]);
    assert_not_elem!(
        "the ring's messages",
        &"raised".to_owned(),
        &ring_messages(&hub)
    );
    assert_elem!(
        "the ring's messages",
        &"kept".to_owned(),
        &ring_messages(&hub)
    );
    // The client hangs up without the follower writing again.
    drop(control);
    assert_eq!(
        next_filter(&mut fixture, &mut wm),
        filter_set(3, Threshold::Info, &[("wm", Threshold::Debug)])
    );
    assert_eq!(live.effective(), live.current());
    // A batch the WM made under the raised filter, read only now, is still
    // judged by the session's.
    wm.send_message(&LogBatch {
        records: vec![
            record(WireLevel::Trace, "wm.layout", "raised late"),
            record(WireLevel::Debug, "wm", "kept late"),
        ],
        dropped: 0,
        filter_generation: 2,
    });
    assert_ok!("the dispatch", fixture.headless.dispatch());
    let ring = ring_messages(&hub);
    assert_elem!("the ring's messages", &"kept late".to_owned(), &ring);
    assert_not_elem!("the ring's messages", &"raised late".to_owned(), &ring);
}

/// A client that shuts down only its writing, as `socat` does at the end
/// of its input, still reads: its follower and its filter stay until it
/// closes.
#[test]
fn waits_a_follower_whose_client_only_stops_writing_stays() {
    let (mut fixture, hub, _live, mut wm) = following_fixture("info", Caps::default());
    let (mut control, _raised) = raised_follower(&mut fixture, &mut wm);
    assert_ok!(
        "the client's shutdown of its writing",
        control.stream().shutdown(Shutdown::Write)
    );
    for _ in 0..ROUNDS {
        assert_ok!("the dispatch", fixture.headless.dispatch());
    }
    assert!(
        !wm.has_input(),
        "the WM got a new filter after the client only stopped writing"
    );
    hub.record(
        Process::Wm,
        Draft::new(
            Level::Info,
            assert_ok!("the layout's target", Target::new("wm.layout")),
            "after the shutdown".to_owned(),
        ),
    );
    let said = follower_lines(&mut control, &mut fixture.headless, |said, _| {
        !said.is_empty()
    });
    assert_eq!(said, ["after the shutdown"]);
    drop(control);
    assert_eq!(
        next_filter(&mut fixture, &mut wm),
        filter_set(3, Threshold::Info, &[])
    );
}

/// A follower that ends on its own, here as the hub closes, closes its
/// client's connection, and its filter goes with it.
#[test]
fn waits_a_follower_that_ends_on_its_own_lets_its_client_and_filter_go() {
    let (mut fixture, hub, live, mut wm) = following_fixture("info", Caps::default());
    let (mut control, _raised) = raised_follower(&mut fixture, &mut wm);
    hub.close(std::time::Duration::from_secs(10));
    follower_lines(&mut control, &mut fixture.headless, |_, closed| closed);
    assert_eq!(
        next_filter(&mut fixture, &mut wm),
        filter_set(3, Threshold::Info, &[])
    );
    assert_eq!(live.effective(), live.current());
}

/// The compositor's warnings about a WM's batch are kept as they were
/// before followers had filters: whatever the session's filter.
#[test]
fn waits_the_warnings_about_a_wm_batch_are_kept_under_any_filter() {
    let (mut fixture, hub, _live, mut wm) = following_fixture("off", Caps::default());
    wm.send_message(&LogBatch {
        records: Vec::new(),
        dropped: 3,
        filter_generation: 1,
    });
    assert_ok!("the dispatch", fixture.headless.dispatch());
    assert_eq!(
        ring_messages(&hub),
        [
            "the WM dropped log records: its queue was full, or a record was too big to send even cut"
        ]
    );
}

#[test]
fn waits_a_follower_with_no_filter_sends_the_wm_no_filter() {
    let (mut fixture, _hub, _live, wm) = following_fixture("info,wm=debug", Caps::default());
    let mut control = fixture.connect_sending("{\"request\":\"log\",\"follow\":true}\n");
    follower_lines(&mut control, &mut fixture.headless, |said, _| {
        said.last().is_some_and(|last| last == "log:caught-up")
    });
    drop(control);
    for _ in 0..ROUNDS {
        assert_ok!("the dispatch", fixture.headless.dispatch());
    }
    assert!(
        !wm.has_input(),
        "a follower with no filter sent the WM a filter"
    );
}

#[test]
fn waits_a_followers_filter_past_the_most_targets_is_refused() {
    let (mut fixture, _hub, live, _wm) = following_fixture("info", Caps::default());
    let many: Vec<String> = (0..=LIVE_TARGETS)
        .map(|n| format!("wm.t{n}=trace"))
        .collect();
    let request = json!({"request": "log", "follow": true, "filter": many.join(",")});
    let mut control = fixture.connect_sending(&format!("{{\"request\":\"version\"}}\n{request}\n"));
    let said = follower_lines(&mut control, &mut fixture.headless, |said, _| {
        said.len() >= 2
    });
    // The reply queued before the refusal stays before it.
    assert_eq!(said, ["reply:version", "error:directive"]);
    assert_eq!(live.effective(), live.current());
}

/// A follower whose client stops reading holds back only itself: the
/// compositor goes on taking the WM's records and answering requests while
/// the follower's socket is full, and the follower hears how many records
/// it lost once its client reads again.
#[test]
fn waits_a_stuck_follower_slows_neither_the_compositor_nor_the_wm() {
    const BATCHES: usize = 40;
    // The ring holds 4 records, so the follower's queue holds 8.
    let caps = Caps {
        ring_records: 4,
        ring_bytes: 1 << 20,
        queue: QueueCaps {
            records: 4,
            bytes: 1 << 20,
        },
    };
    let (mut fixture, hub, _live, mut wm) = following_fixture("info", caps);
    let mut stuck = fixture.connect_sending(RAISED);
    let _raised = next_filter(&mut fixture, &mut wm);
    let mut other = fixture.connect();
    let long = "x".repeat(1000);
    for batch in 0..BATCHES {
        let mut records = vec![record(WireLevel::Trace, "wm.layout", &long); 12];
        records.push(record(
            WireLevel::Info,
            "wm.layout",
            &format!("kept {batch}"),
        ));
        wm.send_message(&LogBatch {
            records,
            dropped: 0,
            filter_generation: 2,
        });
        assert_ok!("the dispatch", fixture.headless.dispatch());
        // The compositor took the batch, and answers another client.
        assert_elem!(
            "the ring's messages",
            &format!("kept {batch}"),
            &ring_messages(&hub)
        );
        let reply = other.ask(&mut fixture.headless, r#"{"request":"version"}"#);
        assert_eq!(reply["reply"], "version", "{batch}");
    }
    let said = follower_lines(&mut stuck, &mut fixture.headless, |said, _| {
        said.last()
            .is_some_and(|last| *last == format!("kept {}", BATCHES - 1))
    });
    // The follower's queue dropped its oldest records while its socket was
    // full, and it says so before the records it kept.
    assert_that!(
        "the stuck follower's lines once it reads",
        "a drop notice before the last record",
        &said,
        |said| {
            said.iter()
                .position(|line| line == "log:dropped")
                .is_some_and(|at| at + 1 < said.len())
        }
    );
}

#[test]
fn waits_control_log_writes_the_replies_queued_before_it_first() {
    let (mut fixture, _hub) = with_log(&["a"]);
    let mut control = fixture.connect_sending(
        "{\"request\":\"version\"}\n{\"request\":\"log\"}\n{\"request\":\"quit\"}\n",
    );
    let said = follower_lines(&mut control, &mut fixture.headless, |_, closed| closed);
    // The line after the log request gets no reply: the connection is the
    // follower's now.
    assert_eq!(said, ["reply:version", "a"]);
}

#[test]
fn control_log_without_a_log_ring_is_refused() {
    let mut fixture = Fixture::new();
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"log"}"#);
    assert_eq!(reply["error"], "no-log");
}
