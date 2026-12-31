//! `wmonad msg errors` on a headless compositor: the diagnostic ring that
//! the WM's diagnostics and the compositor's own fill, newest last, with
//! how many it dropped (ADR 0044).

use jiff::Timestamp;
use serde_json::{Value, json};
use test_assert::{assert_contains, assert_exactly, assert_ok};
use wmonad_comp::diag::{CUT_MARKER, RING_DIAGNOSTICS, TEXT_CAP};
use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Severity};
use wmonad_proto::generated::log::LogLocation as Location;
use wmonad_proto::generated::session::{Command, ManageFinish};
use wmonad_proto::generated::version::MAJOR;

/// The control socket's backlog, past which a client is dropped:
/// `docs/architecture.md` section 13's 1 MiB.
const MAX_BACKLOG: usize = 1024 * 1024;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::Fixture;
use wmonad_test_support::socket::short_temp_dir;
use wmonad_test_support::wm::modes::{ModalWm, Mode};
use wmonad_test_support::wm::{FakeWm, FakeWmProgram, missing_wm, version};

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
    let answer = ManageFinish {
        seq: start.seq,
        commands,
        saved_state: None,
    };
    // The answer is sent from a thread of its own, so an answer larger than
    // the socket holds goes out while the compositor reads it here.
    std::thread::scope(|scope| {
        scope.spawn(move || modal.wm().send_message(&answer));
        let mut control = fixture.connect();
        let settled = control.ask_waiting_here(&mut fixture.headless, r#"{"request":"settled"}"#);
        assert_eq!(settled["reply"], "settled");
    });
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
    // The next step says what the supervisor does, from its policy.
    assert_contains!(
        "the exit diagnostic's next step",
        "until it fails 3 times within 30 s, then stops starting it",
        entry["next"].as_str().unwrap_or_default()
    );
}

/// The one diagnostic listed once the compositor settled.
#[track_caller]
fn only_entry(fixture: &mut Fixture) -> Value {
    let [entry] = assert_exactly!(
        "the diagnostics listed",
        errors(fixture)["diagnostics"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    );
    entry
}

#[test]
fn waits_a_wm_that_exits_before_its_hello_did_not_start_each_of_three_times() {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture
        .headless
        .supervise_wm(FakeWmProgram::exits(1).command());
    // Settled once the supervisor gave up, after the third failure.
    let entry = only_entry(&mut fixture);
    assert_eq!(entry["code"], "WMONAD-0003");
    assert_eq!(entry["severity"], "error");
    assert_eq!(entry["count"], 3);
    assert_contains!(
        "what the start diagnostic says",
        "did not start: the WM closed its socket before its hello came whole.",
        entry["what"].as_str().unwrap_or_default()
    );
}

#[test]
fn waits_a_wm_that_does_not_spawn_did_not_start() {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture.headless.supervise_wm(missing_wm());
    let entry = only_entry(&mut fixture);
    assert_eq!(entry["code"], "WMONAD-0003");
    assert_eq!(entry["count"], 3);
    assert_eq!(
        entry["what"],
        "The WM /nonexistent/wmonad-test-wm did not start: its program could not run: No such file or directory (os error 2)."
    );
}

#[test]
fn waits_a_wm_the_compositor_ends_for_a_bad_frame_is_listed_as_ended_not_exited() {
    let folder = short_temp_dir();
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture.headless.supervise_wm(
        FakeWmProgram::hello_then_garbage(vec![version(MAJOR, 0)], &folder.path().join("log"))
            .command(),
    );
    // Each of the three starts joins, sends a bad frame and is ended; no
    // exit is listed beside it.
    let entry = only_entry(&mut fixture);
    assert_eq!(entry["code"], "WMONAD-0004");
    assert_eq!(entry["count"], 3);
    let what = entry["what"].as_str().unwrap_or_default();
    assert_contains!(
        "what the ended diagnostic says",
        "The compositor stopped the WM, because the WM sent a bad frame",
        what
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
    let what = entry["what"].as_str().unwrap_or_default();
    assert_eq!(
        what,
        format!(
            "The compositor refused the WM: the WM speaks protocol major 99 and this compositor speaks protocol major {MAJOR}, so they share none."
        )
    );
    // One next step, and none that names a command that does not exist yet.
    assert_eq!(
        entry["next"],
        "Log out and log back in, so that the compositor and the WM come from the wmonad installed now."
    );
}

#[test]
fn a_full_ring_of_hostile_texts_at_their_caps_fits_one_reply() {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    let wm = FakeWm::join(&mut fixture.headless);
    // Control characters take six bytes once escaped, the most of any.
    let hostile = |n: usize| format!("{n} {}", "\u{1}".repeat(TEXT_CAP));
    let commands = (0..RING_DIAGNOSTICS.get())
        .map(|n| {
            Command::Diagnostic(Diagnostic {
                code: Code::StepThrew,
                severity: Severity::Warning,
                what: hostile(n),
                next: hostile(n),
                location: Some(Location {
                    file: hostile(n),
                    line: u32::MAX,
                }),
                subject: Some(hostile(n)),
                output: Some(hostile(n)),
            })
        })
        .collect();
    answer_first(&mut fixture, wm, commands);
    let reply = errors(&mut fixture);
    let listed = reply["diagnostics"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        listed.len(),
        RING_DIAGNOSTICS.get(),
        "the diagnostics listed"
    );
    let line = serde_json::to_string(&reply).unwrap_or_default();
    assert!(
        line.len() < MAX_BACKLOG,
        "the reply of {} bytes is under the backlog",
        line.len()
    );
    let what = listed[0]["what"].as_str().unwrap_or_default();
    assert!(what.ends_with(CUT_MARKER), "a cut text ends in the marker");
    assert!(what.starts_with("0 \u{1}"), "a cut text keeps its start");
}
