//! `wmonad msg dump-trace` on a headless compositor: the trace file it
//! writes, where, and its refusals (`docs/architecture.md`, section 4.6).

use std::path::{Path, PathBuf};

use serde_json::Value;
use test_assert::{
    assert_contains, assert_elem, assert_len, assert_ok, assert_one, assert_some, hint,
};
use wmonad_test_support::control::{Control, Fixture};
use wmonad_test_support::fs::{mode, names};
use wmonad_test_support::trace::{self, field, int, text};
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::{FakeWmProgram, version};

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
fn waits_a_dump_asked_for_while_another_writes_is_refused() {
    let (_state, _traces, mut fixture) = traced();
    let mut first = fixture.connect();
    let mut second = fixture.connect();
    // Both lines are there for the same turn, so the second is read while
    // the first's file is still being written.
    first.send(&format!("{DUMP}\n"));
    second.send(&format!("{DUMP}\n"));
    let mut replies = Vec::new();
    until_filled("a reply to each dump", &mut None, |got| {
        first.exchange(&mut fixture.headless);
        second.read_ready();
        replies.extend(first.take_replies());
        replies.extend(second.take_replies());
        if replies.len() >= 2 {
            *got = Some(());
        }
    });
    let refused = assert_one!(
        "the refused dump",
        replies.iter().filter(|reply| reply.get("error").is_some())
    );
    assert_eq!(refused["error"], "dump-trace");
    let message = assert_some!("the refusal's message", refused["message"].as_str());
    assert_contains!("the refusal's message", "another dump", message);
    let written = assert_one!(
        "the dump that was written",
        replies.iter().filter(|reply| reply.get("reply").is_some())
    );
    path_of(written);
    // The positive control: once the first has replied, a dump is written.
    dumped(&mut second, &mut fixture);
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
    // The first dump may still be writing: ask until one is written.
    until_filled("a dump once the first one is written", &mut None, |got| {
        let reply = control.ask_waiting_here(&mut fixture.headless, DUMP);
        if reply.get("reply").is_some() {
            *got = Some(path_of(&reply).to_path_buf());
        }
    });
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

/// A fixture whose dumps go to a fresh traces folder, which the returned
/// folder keeps alive.
fn traced() -> (tempfile::TempDir, PathBuf, Fixture) {
    let state = assert_ok!("a state folder", tempfile::tempdir());
    let traces = state.path().join("wmonad/traces");
    let mut fixture = Fixture::new();
    fixture.headless.set_trace_dir(traces.clone());
    (state, traces, fixture)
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
