//! `wmonad msg errors` on a headless compositor: the diagnostic ring that
//! the WM's diagnostics and the compositor's own fill, newest last, with
//! how many it dropped (ADR 0044).

use jiff::Timestamp;
use serde_json::{Value, json};
use test_assert::{assert_contains, assert_exactly, assert_ok};
use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Location, Severity};
use wmonad_proto::generated::session::{Command, ManageFinish};
use wmonad_proto::generated::version::MAJOR;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::Fixture;
use wmonad_test_support::wm::modes::{ModalWm, Mode};
use wmonad_test_support::wm::{FakeWm, FakeWmProgram, version};

/// The `errors` request.
const ERRORS: &str = r#"{"request":"errors"}"#;

/// A diagnostic a WM sends, about `subject`.
fn from_wm(subject: &str) -> Diagnostic {
    Diagnostic {
        code: Code::StepThrew,
        severity: Severity::Error,
        what: "what failed\n\x1b[2Jcleared".to_owned(),
        next: "Fix the config code that threw, then press mod+q.".to_owned(),
        location: Some(Location {
            file: "Config.hs".to_owned(),
            line: 12,
        }),
        subject: Some(subject.to_owned()),
        output: Some("ghc said so".to_owned()),
    }
}

/// Answer the WM's first cycle with `commands`, and run the compositor
/// until it settled, so the answer applied.
#[track_caller]
fn answer_first(fixture: &mut Fixture, wm: FakeWm, commands: Vec<Command>) {
    let mut modal = ModalWm::new(wm);
    assert_ok!("the dispatch", fixture.headless.dispatch());
    // Read the cycle, and leave its answer to this test.
    let start = modal.serve(Mode::Silent);
    modal.wm().send_message(&ManageFinish {
        seq: start.seq,
        commands,
        saved_state: None,
    });
    let mut control = fixture.connect();
    let settled = control.ask_waiting_here(&mut fixture.headless, r#"{"request":"settled"}"#);
    assert_eq!(settled["reply"], "settled");
}

/// The `errors` reply, once the compositor has settled.
#[track_caller]
fn errors(fixture: &mut Fixture) -> Value {
    let mut control = fixture.connect();
    let settled = control.ask_waiting_here(&mut fixture.headless, r#"{"request":"settled"}"#);
    assert_eq!(settled["reply"], "settled");
    control.ask(&mut fixture.headless, ERRORS)
}

#[test]
fn errors_with_nothing_kept_lists_none_and_no_drop() {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    assert_eq!(
        errors(&mut fixture),
        json!({"reply": "errors", "diagnostics": [], "dropped": 0})
    );
}

#[test]
fn errors_lists_a_wms_diagnostic_whole_with_its_text_as_sent() {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    let wm = FakeWm::join(&mut fixture.headless);
    answer_first(
        &mut fixture,
        wm,
        vec![
            Command::Diagnostic(from_wm("a window's opening")),
            Command::Diagnostic(from_wm("a click on a window")),
            Command::Diagnostic(from_wm("a window's opening")),
        ],
    );
    let reply = errors(&mut fixture);
    // The terminal's escape and the newline stay in the text, as JSON
    // escapes on the wire: the reply is still one line that parses.
    let entry = |subject: &str, count: u64| {
        json!({
            "code": "WMONAD-0000",
            "severity": "error",
            "count": count,
            "what": "what failed\n\x1b[2Jcleared",
            "next": "Fix the config code that threw, then press mod+q.",
            "file": "Config.hs",
            "line": 12,
            "subject": subject,
            "output": "ghc said so",
        })
    };
    assert_eq!(
        reply,
        json!({
            "reply": "errors",
            "diagnostics": [entry("a window's opening", 2), entry("a click on a window", 1)],
            "dropped": 0,
        })
    );
}

#[test]
fn errors_counts_what_a_full_ring_dropped() {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    let wm = FakeWm::join(&mut fixture.headless);
    let commands = (0..257)
        .map(|n| Command::Diagnostic(from_wm(&format!("step {n}"))))
        .collect();
    answer_first(&mut fixture, wm, commands);
    let reply = errors(&mut fixture);
    assert_eq!(reply["dropped"], 1);
    let listed = reply["diagnostics"].as_array().cloned().unwrap_or_default();
    assert_eq!(listed.len(), 256, "the diagnostics listed");
    // Newest last: the oldest went.
    assert_eq!(
        listed.first().map(|entry| entry["subject"].clone()),
        Some(json!("step 1"))
    );
    assert_eq!(
        listed.last().map(|entry| entry["subject"].clone()),
        Some(json!("step 256"))
    );
}

#[test]
fn errors_lists_a_warning_without_the_parts_it_lacks() {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    let wm = FakeWm::join(&mut fixture.headless);
    let bare = Diagnostic {
        severity: Severity::Warning,
        location: None,
        subject: None,
        output: None,
        ..from_wm("")
    };
    answer_first(&mut fixture, wm, vec![Command::Diagnostic(bare)]);
    let [entry] = assert_exactly!(
        "the diagnostics listed",
        errors(&mut fixture)["diagnostics"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    );
    assert_eq!(entry["severity"], "warning");
    let mut keys: Vec<&str> = entry
        .as_object()
        .map_or_default(|fields| fields.keys().map(String::as_str).collect());
    keys.sort_unstable();
    assert_eq!(keys, ["code", "count", "next", "severity", "what"]);
}

#[test]
fn the_ring_outlives_the_wm_that_filled_it() {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    let first = FakeWm::join(&mut fixture.headless);
    answer_first(
        &mut fixture,
        first,
        vec![Command::Diagnostic(from_wm("a window's opening"))],
    );
    // A new WM joins, as after mod+q, and the one before ends.
    let second = FakeWm::join(&mut fixture.headless);
    answer_first(&mut fixture, second, Vec::new());
    let reply = errors(&mut fixture);
    let [entry] = assert_exactly!(
        "the diagnostics listed after the WM changed",
        reply["diagnostics"].as_array().cloned().unwrap_or_default()
    );
    assert_eq!(entry["subject"], "a window's opening");
}

#[test]
fn waits_a_wm_that_exits_once_joined_is_listed_with_each_exit_counted() {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture
        .headless
        .supervise_wm(FakeWmProgram::joins_then_exits(vec![version(MAJOR, 0)], 3).command());
    // Settled once the supervisor gave up on the WM.
    let reply = errors(&mut fixture);
    let [entry] = assert_exactly!(
        "the diagnostics listed after the WM exited",
        reply["diagnostics"].as_array().cloned().unwrap_or_default()
    );
    assert_eq!(entry["code"], "WMONAD-0001");
    assert_eq!(entry["severity"], "error");
    // The fake clock stands still, so the three exits before the
    // supervisor gives up come within 30 s of the first.
    assert_eq!(entry["count"], 3);
    assert_contains!(
        "what the exit diagnostic says",
        "exit status: 3",
        entry["what"].as_str().unwrap_or_default()
    );
}

#[test]
fn waits_a_refused_hello_is_listed_with_the_refusals_reason() {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture
        .headless
        .supervise_wm(FakeWmProgram::hello(vec![version(99, 0)]).command());
    let reply = errors(&mut fixture);
    let [entry] = assert_exactly!(
        "the diagnostics listed after the hello was refused",
        reply["diagnostics"].as_array().cloned().unwrap_or_default()
    );
    assert_eq!(entry["code"], "WMONAD-0002");
    assert_eq!(entry["count"], 1);
    assert_contains!(
        "what the refusal diagnostic says",
        "the WM speaks protocol major 99",
        entry["what"].as_str().unwrap_or_default()
    );
}
