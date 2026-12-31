//! `wmonad msg dump-trace` on a headless compositor: the trace file it
//! writes, where, and its refusals (`docs/architecture.md`, section 4.6).

use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use rustix::fs::{Mode, OFlags};
use serde_json::Value;
use test_assert::{
    assert_contains, assert_elem, assert_len, assert_matches, assert_ok, assert_one, assert_some,
    hint,
};
use wmonad_proto::frame;
use wmonad_proto::generated::session::{FRAME_CAP, ManageStart};
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::{Control, Fixture};
use wmonad_test_support::fs::{mode, names};
use wmonad_test_support::trace::{self, field, int, text};
use wmonad_test_support::turns::{finished, until_filled};
use wmonad_test_support::wm::{FakeWm, FakeWmProgram, version};

const DUMP: &str = r#"{"request":"dump-trace"}"#;

#[test]
fn waits_a_dump_with_no_wm_joined_writes_a_private_header_alone() {
    let (_state, traces, mut fixture) = traced();
    let mut control = fixture.connect();
    let path = dumped(&mut control, &mut fixture);
    assert_eq!(path.parent(), Some(traces.as_path()));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    let name = assert_some!("the trace's name", name);
    assert_contains!("the trace's name", ".wmtrace", &name);
    assert_eq!(mode(&path), 0o600);
    let items = trace::read(&path);
    let header = assert_one!("the items of an empty ring's trace", &items);
    assert_eq!(field(header, "format"), &int(1));
    assert_eq!(field(header, "source"), &text("recorded"));
    assert_eq!(field(header, "agreed"), &trace::Value::Null);
}

#[test]
fn waits_a_joined_wm_s_first_cycle_and_the_trace_read_the_fixture_s_clock() {
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let (_state, _traces, mut fixture) = traced_on(Fixture::with_clock(clock.clone()));
    let mut wm = FakeWm::join(&mut fixture.headless);
    clock.advance(Duration::from_millis(2500));
    fixture
        .headless
        .dispatch()
        .expect("the dispatch after the WM joined");
    let first: ManageStart = wm.read_message();
    assert_eq!(first.now, 2500, "the first cycle's now");
    let mut control = fixture.connect();
    let items = trace::read(&dumped(&mut control, &mut fixture));
    // A joined fake's socket is already past its hello, so the recorder
    // keeps the first cycle as unframed bytes to the WM; its time is the
    // point, and its bytes decode as the cycle the WM read.
    let to_wm: Vec<&Vec<trace::Value>> = items[1..]
        .iter()
        .filter_map(|item| match item {
            trace::Value::Array(parts) if parts.get(3) == Some(&text("to-wm")) => Some(parts),
            _ => None,
        })
        .collect();
    let parts = assert_one!("the trace's entries to the WM", &to_wm);
    assert_eq!(parts.get(1), Some(&int(2500)), "the trace's entry time");
    let bytes = assert_matches!(
        "the trace's entry bytes",
        parts.get(4),
        Some(trace::Value::Bytes(bytes)) => bytes
    );
    let (frame, _) = assert_some!(
        "the trace's entry as a whole frame",
        assert_ok!(
            "the trace's entry frame",
            frame::take_frame(FRAME_CAP, bytes)
        )
    );
    let recorded: ManageStart = assert_ok!("the trace's entry as a ManageStart", frame.message());
    assert_eq!(
        (recorded.seq, recorded.now),
        (first.seq, first.now),
        "the cycle the trace recorded"
    );
}

#[test]
fn waits_a_dump_holds_the_joined_wms_hello_both_ways() {
    let (_state, _traces, mut fixture) = traced();
    fixture
        .headless
        .supervise_wm(FakeWmProgram::hello(vec![version(1, 0)]).command());
    let mut control = fixture.connect();
    control.wait_joined(&mut fixture.headless);
    let items = trace::read(&dumped(&mut control, &mut fixture));
    assert_eq!(field(&items[0], "agreed"), &text("1.0"));
    let kinds: Vec<(String, String)> = items[1..]
        .iter()
        .filter_map(|item| match item {
            trace::Value::Array(parts) => match (&parts[0], parts.get(3)) {
                (trace::Value::Text(kind), Some(trace::Value::Text(way))) => {
                    Some((kind.clone(), way.clone()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    for (kind, way) in [
        ("magic", "from-wm"),
        ("frame", "from-wm"),
        ("magic", "to-wm"),
        ("frame", "to-wm"),
    ] {
        assert_elem!(
            "the kinds and ways of the entries",
            &(kind.to_owned(), way.to_owned()),
            &kinds
        );
    }
    let firsts: Vec<&trace::Value> = items[1..]
        .iter()
        .filter_map(|item| match item {
            trace::Value::Array(parts) => parts.first(),
            _ => None,
        })
        .collect();
    assert_elem!("the entries' kinds", &&text("spawned"), &firsts);
}

#[test]
fn waits_a_dump_asked_for_while_another_writes_waits_and_writes_its_own() {
    let (_state, traces, mut fixture) = traced();
    let mut first = fixture.connect();
    let mut second = fixture.connect();
    // Both lines are there for the same turn, so the second is read while
    // the first's file is still being written.
    first.send(&format!("{DUMP}\n"));
    second.send(&format!("{DUMP}\n"));
    let replies = replies_of(&mut fixture, &mut [&mut first, &mut second], 2);
    written_apart(&replies, &traces);
}

#[test]
fn waits_dumps_that_wait_take_their_turns_in_the_order_they_came() {
    // The recorder names a dump by the clock it reads, so the first
    // dump's part is known in advance: a FIFO there holds its writer
    // until the test reads, so the second and third dumps always wait
    // behind it, in the order they came.
    let taken: i64 = 1_700_000_000_000;
    let clock = FakeClock::at(assert_ok!(
        "a wall time for the dumps",
        Timestamp::from_millisecond(taken)
    ));
    let (_state, traces, mut fixture) = traced_on(Fixture::with_clock(clock.clone()));
    let part = hold_first_dump(&traces, taken);
    let mut first = fixture.connect();
    let mut second = fixture.connect();
    let mut third = fixture.connect();
    // Each send gets a dispatch of its own, so only one socket is ready
    // in a turn: the order the queue takes is the order the sends came,
    // not the order epoll reports ready sockets in one turn.
    first.send(&format!("{DUMP}\n"));
    fixture
        .headless
        .dispatch()
        .expect("dispatch the compositor");
    // The first writes, held on the FIFO: the second, then the third,
    // wait behind it.
    second.send(&format!("{DUMP}\n"));
    fixture
        .headless
        .dispatch()
        .expect("dispatch the compositor");
    third.send(&format!("{DUMP}\n"));
    fixture
        .headless
        .dispatch()
        .expect("dispatch the compositor");
    // The next dump is named a millisecond later than the first, and
    // each later one later still.
    clock.advance(Duration::from_millis(1));
    release_first_dump(&part);
    let mut got: [Option<Value>; 3] = [None, None, None];
    until_filled("a reply to each dump", &mut None, |done| {
        clock.advance(Duration::from_millis(1));
        fixture
            .headless
            .dispatch()
            .expect("dispatch the compositor");
        for (slot, control) in got.iter_mut().zip([&mut first, &mut second, &mut third]) {
            control.read_ready();
            if let Some(reply) = control.take_replies().pop() {
                *slot = Some(reply);
            }
        }
        if got.iter().all(Option::is_some) {
            *done = Some(());
        }
    });
    let times: Vec<u64> = got.iter().flatten().map(taken_of).collect();
    let mut sorted = times.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        times, sorted,
        "each dump's trace is named after the one before"
    );
}

#[test]
fn waits_a_waiting_dump_whose_client_hangs_up_is_skipped_for_the_next() {
    let (_state, traces, mut fixture) = traced();
    let mut first = fixture.connect();
    let mut gone = fixture.connect();
    let mut last = fixture.connect();
    // All three lines are there for the same turn, and the second's
    // client hangs up before the compositor reads it: its dump writes no
    // trace, and the third's still does.
    for control in [&mut first, &mut gone, &mut last] {
        control.send(&format!("{DUMP}\n"));
    }
    drop(gone);
    let replies = replies_of(&mut fixture, &mut [&mut first, &mut last], 2);
    written_apart(&replies, &traces);
}

#[test]
fn waits_a_request_sent_behind_a_dump_is_answered_after_it() {
    let (_state, _traces, mut fixture) = traced();
    let mut control = fixture.connect();
    control.send(&format!("{DUMP}\n{{\"request\":\"version\"}}\n"));
    let mut replies = Vec::new();
    until_filled("a reply to each request", &mut None, |got| {
        control.exchange(&mut fixture.headless);
        replies.extend(control.take_replies());
        if replies.len() >= 2 {
            *got = Some(());
        }
    });
    let order: Vec<&Value> = replies.iter().map(|reply| &reply["reply"]).collect();
    assert_eq!(order, ["dump-trace", "version"], "{replies:?}");
}

#[test]
fn waits_a_dump_whose_client_hangs_up_still_writes_and_frees_the_next() {
    let (_state, traces, mut fixture) = traced();
    let mut gone = fixture.connect();
    gone.send(&format!("{DUMP}\n"));
    drop(gone);
    let mut control = fixture.connect();
    // The first dump may still be writing: this one waits for it.
    dumped(&mut control, &mut fixture);
    // Both dumps wrote: the one whose client went, and this one.
    assert_len!("the traces written", 2, &names(&traces));
}

#[test]
fn waits_a_dump_whose_folder_cannot_be_made_is_refused_with_what_to_do() {
    let root = assert_ok!("a scratch folder", tempfile::tempdir());
    let blocker = root.path().join("traces");
    assert_ok!(
        "a file in place of the traces folder",
        std::fs::write(&blocker, "")
    );
    let mut fixture = Fixture::new();
    fixture.headless.set_trace_dir(blocker.join("nested"));
    let mut control = fixture.connect();
    let reply = control.ask_waiting_here(&mut fixture.headless, DUMP);
    assert_eq!(reply["error"], "dump-trace");
    let message = assert_some(
        &hint!("the message in the dump-trace refusal").with(&reply),
        reply.get("message").and_then(Value::as_str),
    );
    assert_contains!("the refusal's message", "wmonad msg dump-trace", message);
}

/// Make a FIFO at the part the dump taken at `taken_ms` writes under,
/// and return its path: the dump's writer blocks opening it until the
/// test opens the read end, so the dump still writes when later dumps
/// are asked for.
#[track_caller]
fn hold_first_dump(traces: &Path, taken_ms: i64) -> PathBuf {
    assert_ok!("make the traces folder", std::fs::create_dir_all(traces));
    let part = traces.join(format!(
        "trace-{taken_ms}-{}.wmtrace.part",
        std::process::id()
    ));
    let folder = assert_ok!(
        "open the traces folder",
        rustix::fs::open(traces, OFlags::DIRECTORY, Mode::from_raw_mode(0o600))
    );
    let name = assert_some!("the part's file name", part.file_name());
    assert_ok!(
        "make a FIFO at the first dump's part",
        rustix::fs::mkfifoat(&folder, name, Mode::from_raw_mode(0o600))
    );
    part
}

/// Open the read end of the FIFO at `part` and read the dump's part to
/// end of file, releasing its writer.
#[track_caller]
fn release_first_dump(part: &Path) {
    // Reading the FIFO opens the read end, which releases the writer,
    // and reads to end of file, when the writer closes. A writer that
    // never opens this part would block the read: the test gives up at
    // its own deadline instead.
    let path = part.to_path_buf();
    let read = finished(
        "reading the first dump's part",
        move || std::fs::read(path),
        || format!("no writer had opened and closed {}", part.display()),
    );
    let bytes = assert_ok!("read the first dump's part", read);
    assert!(!bytes.is_empty(), "the first dump wrote bytes");
}

/// The time in the name of the trace a `dump-trace` reply names.
#[track_caller]
fn taken_of(reply: &Value) -> u64 {
    let name = assert_some!(
        "the trace's name",
        path_of(reply).file_name().and_then(|name| name.to_str())
    );
    let digits = assert_some!(
        "the time in the trace's name",
        name.strip_prefix("trace-")
            .and_then(|rest| rest.strip_suffix(".wmtrace"))
    );
    assert_ok!("the trace's time", digits.parse())
}

/// A fixture whose dumps go to a fresh traces folder, which the returned
/// folder keeps alive.
fn traced() -> (tempfile::TempDir, PathBuf, Fixture) {
    traced_on(Fixture::new())
}

/// [`traced`], on `fixture`.
#[track_caller]
fn traced_on(mut fixture: Fixture) -> (tempfile::TempDir, PathBuf, Fixture) {
    let state = assert_ok!("a state folder", tempfile::tempdir());
    let traces = state.path().join("wmonad/traces");
    fixture.headless.set_trace_dir(traces.clone());
    (state, traces, fixture)
}

/// The replies the `controls` read until `count` came, the first of
/// them turning the compositor.
#[track_caller]
fn replies_of(fixture: &mut Fixture, controls: &mut [&mut Control], count: usize) -> Vec<Value> {
    let mut replies = Vec::new();
    until_filled("a reply to each dump", &mut None, |got| {
        for (index, control) in controls.iter_mut().enumerate() {
            if index == 0 {
                control.exchange(&mut fixture.headless);
            } else {
                control.read_ready();
            }
            replies.extend(control.take_replies());
        }
        if replies.len() >= count {
            *got = Some(());
        }
    });
    replies
}

/// Check that `replies` name a file each, all in `traces` and apart, and
/// that the folder holds those files alone.
#[track_caller]
fn written_apart(replies: &[Value], traces: &Path) {
    let mut paths: Vec<&Path> = replies.iter().map(path_of).collect();
    for path in &paths {
        assert_eq!(path.parent(), Some(traces), "{replies:?}");
    }
    paths.sort();
    paths.dedup();
    assert_len!("the files the dumps wrote", replies.len(), &paths);
    assert_len!("the traces written", replies.len(), &names(traces));
}

/// Ask for a dump and return the path its reply names.
#[track_caller]
fn dumped(control: &mut Control, fixture: &mut Fixture) -> PathBuf {
    let reply = control.ask_waiting_here(&mut fixture.headless, DUMP);
    path_of(&reply).to_path_buf()
}

/// The path a `dump-trace` reply names.
#[track_caller]
fn path_of(reply: &Value) -> &Path {
    assert_eq!(reply["reply"], "dump-trace", "{reply}");
    let path = assert_some(
        &hint!("the path in the dump-trace reply").with(reply),
        reply.get("path").and_then(Value::as_str),
    );
    Path::new(path)
}
