//! `wmonad msg errors` on a headless compositor: the diagnostic ring that
//! the WM's diagnostics and the compositor's own fill, newest last, with
//! how many it dropped (ADR 0044).

use jiff::Timestamp;
use serde_json::{Value, json};
use std::io::Write as _;
use std::time::Duration;

use test_assert::{
    assert_contains, assert_ends_with, assert_exactly, assert_not_contains, assert_ok, assert_some,
    assert_starts_with, assert_that,
};
use wmonad_comp::diag::{CUT_MARKER, RING_DIAGNOSTICS, TEXT_CAP, shown_path};
use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Severity};
use wmonad_proto::generated::log::LogFilterSet;
use wmonad_proto::generated::log::LogLocation as Location;
use wmonad_proto::generated::session::{Command, ManageFinish, ManageStart};
use wmonad_proto::generated::version::{MAJOR, MINOR};
use wmonad_proto::wire::{Framed as _, Message as _};
use wmonad_test_support::turns::until_filled;

/// The control socket's backlog, past which a client is dropped:
/// `docs/architecture.md` section 13's 1 MiB.
const MAX_BACKLOG: usize = 1024 * 1024;
use smithay::input::keyboard::Keysym;
use wmonad_comp::chords::{BusyPolicy, Chord, Mods, ReservedAction, ReservedChords};
use wmonad_comp::wm::supervisor::WmCommand;
use wmonad_test_support::build::{FakeBuild, Gate, StartBuild};
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::{Control, ERRORS, Fixture, ROUNDS};
use wmonad_test_support::fs::held_fifo;
use wmonad_test_support::keys::{ENTER, Key, LEFT_ALT, LEFT_META, Q, chord};
use wmonad_test_support::log::{capturing, text, with_message};
use wmonad_test_support::socket::short_temp_dir;
use wmonad_test_support::wm::modes::{ModalWm, Mode};
use wmonad_test_support::wm::{FakeAnswer, FakeWm, FakeWmProgram, WM_ROLE, missing_wm, version};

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

/// The command that carries `diagnostic`, as a WM sends it.
fn command(diagnostic: Diagnostic) -> Command {
    Command::Diagnostic(Box::new(diagnostic))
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
            command(from_wm("a window's opening")),
            command(from_wm("a click on a window")),
            command(from_wm("a window's opening")),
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
        .map(|n| command(from_wm(&format!("step {n}"))))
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
    answer_first(&mut fixture, wm, vec![command(bare)]);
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
        vec![command(from_wm("a window's opening"))],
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
    // The next step says what the supervisor does, from its policy, and
    // names the default session's restart chord.
    assert_contains!(
        "the exit diagnostic's next step",
        "until it fails 3 times within 30 s, then stops starting it",
        entry["next"].as_str().unwrap_or_default()
    );
    assert_ends_with!(
        "the exit diagnostic's next step",
        "fix the cause, then press super+q.",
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

/// What the one diagnostic says once the supervisor gave up on `wm`, which
/// the compositor stopped at each of its three starts: WMONAD-0004 three
/// times, with no exit listed beside it.
#[track_caller]
fn stopped_three_times(wm: WmCommand) -> String {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture.headless.supervise_wm(wm);
    let entry = only_entry(&mut fixture);
    assert_eq!(entry["code"], "WMONAD-0004");
    assert_eq!(entry["count"], 3);
    entry["what"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn waits_a_wm_the_compositor_ends_for_a_bad_frame_is_listed_as_ended_not_exited() {
    let folder = short_temp_dir();
    let what = stopped_three_times(
        FakeWmProgram::hello_then_garbage(vec![version(MAJOR, 0)], &folder.path().join("log"))
            .command(),
    );
    assert_eq!(
        what.as_str(),
        "The compositor stopped the WM, because the WM sent a message the compositor could not read."
    );
}

/// The `version` request.
const VERSION: &str = r#"{"request":"version"}"#;

/// The diagnostic of a supervised WM that joins, then runs `rest`, which
/// closes its connection and keeps it alive (it may wait on `$fifo`, a
/// FIFO no one writes), raised once the compositor's
/// grace for its exit passed on a fake clock. Nothing is raised while the
/// grace runs. With `killed`, the WM outlives SIGTERM too, and the kill's
/// grace is moved past. Either way the WM ends: the supervisor starts the
/// next one, which only starts once the first was reaped.
#[track_caller]
fn stopped_after_the_grace(rest: &str, killed: bool) -> Value {
    let folder = short_temp_dir();
    let starts = folder.path().join("starts");
    // A WM that waits reads a FIFO no one writes: a wait with no child
    // process, which would outlive the test.
    let script = format!(
        "echo started >>'{}'; fifo='{}'; mkfifo \"$fifo\" 2>/dev/null; {rest}",
        starts.display(),
        folder.path().join("hold").display()
    );
    let (mut fixture, clock, mut control) = joined_then(&script);
    until_no_wm(&mut control, &mut fixture, "the WM's connection to end");
    assert_eq!(
        control.ask(&mut fixture.headless, ERRORS)["diagnostics"],
        json!([]),
        "the diagnostics while the grace runs"
    );
    // Past the compositor's 500 ms grace for the WM's exit.
    clock.advance(Duration::from_millis(600));
    let entry = first_listed(&mut control, &mut fixture);
    if killed {
        // Past the 500 ms grace from SIGTERM to SIGKILL.
        clock.advance(Duration::from_millis(600));
    }
    starts_listed(&mut control, &mut fixture, &starts, 2);
    entry
}

/// A WM supervised on a clock that stands still until the test moves it,
/// which joins, then runs `rest`, a shell script.
#[track_caller]
fn supervised_then(rest: &str) -> (Fixture, FakeClock) {
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let mut fixture = Fixture::with_clock(clock.clone());
    fixture
        .headless
        .supervise_wm(FakeWmProgram::joins_then(vec![version(MAJOR, 0)], rest).command());
    (fixture, clock)
}

/// [`supervised_then`], with a control client once the WM joined.
#[track_caller]
fn joined_then(rest: &str) -> (Fixture, FakeClock, Control) {
    let (mut fixture, clock) = supervised_then(rest);
    let mut control = fixture.connect();
    control.wait_joined(&mut fixture.headless);
    (fixture, clock, control)
}

/// Ask `version` until no WM is joined: the joined WM's connection
/// ended. `what` names the end the test waits for.
#[track_caller]
fn until_no_wm(control: &mut Control, fixture: &mut Fixture, what: &str) {
    until_filled(what, &mut None, |ended| {
        let reply = control.ask(&mut fixture.headless, VERSION);
        if reply["wm"].is_null() {
            *ended = Some(());
        }
    });
}

/// The first diagnostic listed, once one is.
#[track_caller]
fn first_listed(control: &mut Control, fixture: &mut Fixture) -> Value {
    until_filled("a diagnostic listed", &mut None, |got| {
        let reply = control.ask(&mut fixture.headless, ERRORS);
        *got = reply["diagnostics"]
            .as_array()
            .and_then(|listed| listed.first().cloned());
    })
}

/// The lines of `starts`, one a WM's start writes, once there are
/// `count` of them.
#[track_caller]
fn starts_listed(
    control: &mut Control,
    fixture: &mut Fixture,
    starts: &std::path::Path,
    count: usize,
) -> Vec<String> {
    until_filled("the WMs' starts", &mut None, |got| {
        control.ask(&mut fixture.headless, VERSION);
        let lines: Vec<String> = std::fs::read_to_string(starts)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect();
        if lines.len() >= count {
            *got = Some(lines);
        }
    })
}

/// Restart the joined WM on mod+q, once its first start is listed in
/// `starts`, and wait until its connection ends: the next WM has not
/// joined yet.
#[track_caller]
fn restart_joined_wm(control: &mut Control, fixture: &mut Fixture, starts: &std::path::Path) {
    control.wait_joined(&mut fixture.headless);
    starts_listed(control, fixture, starts, 1);
    assert_eq!(
        chord(&mut fixture.headless, &[LEFT_META], Q),
        Some(ReservedAction::RestartWm(BusyPolicy::Queue)),
        "the action of mod+q"
    );
    until_no_wm(control, fixture, "the old WM's connection to end");
}

#[test]
fn waits_a_wm_that_closes_its_socket_and_stays_is_listed_as_stopped() {
    let entry = stopped_after_the_grace("exec 0<&-; exec tail -f /dev/null", false);
    assert_eq!(entry["code"], "WMONAD-0004");
    assert_eq!(entry["count"], 1);
    // The compositor reads the close, or fails to write to it first:
    // either way the connection ended while the WM ran.
    let what = entry["what"].as_str().unwrap_or_default();
    assert_contains!(
        "what the stopped diagnostic says",
        "The compositor stopped the WM, because the WM",
        what
    );
    assert_contains!(
        "what the stopped diagnostic says",
        "connection to the compositor",
        what
    );
}

#[test]
fn waits_a_wm_that_closes_and_exits_with_a_status_on_sigterm_is_listed_as_stopped() {
    let entry = stopped_after_the_grace(
        "trap 'exit 7' TERM; exec 0<&-; exec 3<>\"$fifo\"; read -r _ <&3",
        false,
    );
    assert_eq!(entry["code"], "WMONAD-0004");
    assert_eq!(entry["count"], 1);
}

#[test]
fn waits_a_wm_that_closes_and_ignores_sigterm_is_stopped_with_sigkill() {
    let entry = stopped_after_the_grace("trap '' TERM; exec 0<&-; exec sleep 30", true);
    assert_eq!(entry["code"], "WMONAD-0004");
}

/// The one diagnostic once the supervisor gave up on a WM that joins and
/// then runs `rest`, each of its three times, on a clock that stands still
/// until then. The clock then moves past the exit wait, and the list stays
/// as it was: no wait left behind stops a WM that already exited.
#[track_caller]
fn exited_three_times(rest: &str) -> Value {
    let (mut fixture, clock) = supervised_then(rest);
    let entry = only_entry(&mut fixture);
    assert_eq!(entry["code"], "WMONAD-0001");
    assert_eq!(entry["count"], 3);
    // Past the 500 ms the compositor waits after a connection closes.
    clock.advance(Duration::from_millis(600));
    assert_eq!(
        only_entry(&mut fixture),
        entry,
        "the list once the wait passed"
    );
    entry
}

#[test]
fn waits_a_wm_whose_child_holds_its_socket_after_it_exits_is_listed_as_exited_alone() {
    let folder = short_temp_dir();
    let gate = folder.path().join("gate");
    let held = held_fifo(&gate);
    // The WM's socket is its stdin, which sh gives a background job as
    // /dev/null, so fd 3 holds a copy: each WM's child keeps the socket
    // open past the WM's exit, until the test lets go of the gate. The
    // child is a fork of sh that runs the builtin `read`, with no exec, so
    // its fds can be read from /proc from the moment it starts.
    let children = folder.path().join("children");
    let (mut fixture, clock) = supervised_then(&format!(
        "exec 3<&0 4<'{}'; read -r _ <&4 & echo $! >>'{}'; exit 3",
        gate.display(),
        children.display()
    ));
    let mut control = fixture.connect();
    // The compositor does not settle while the last WM's session is open,
    // so the list is read until it counts the third exit.
    let listed = until_filled("the third exit listed", &mut None, |got| {
        let reply = control.ask(&mut fixture.headless, ERRORS);
        let listed = reply["diagnostics"].as_array().cloned().unwrap_or_default();
        if listed.iter().any(|entry| entry["count"] == 3) {
            *got = Some(listed);
        }
    });
    let [entry] = assert_exactly!("the diagnostics listed at the third exit", listed);
    assert_eq!(entry["code"], "WMONAD-0001");
    assert_contains!(
        "what the exit diagnostic says",
        "exit status: 3",
        entry["what"].as_str().unwrap_or_default()
    );
    // Each exit was seen while the WM's child still held its socket, and
    // the last WM's connection was still open.
    let holders: Vec<String> = std::fs::read_to_string(&children)
        .unwrap_or_default()
        .lines()
        .map(|pid| {
            std::fs::read_link(format!("/proc/{pid}/fd/3"))
                .map_or_else(|err| err.to_string(), |link| link.display().to_string())
        })
        .collect();
    assert_that!(
        "what fd 3 of each WM's child is once the third exit was listed",
        "a socket, in each of three children",
        &holders,
        |links| links.len() == 3 && links.iter().all(|link| link.starts_with("socket:"))
    );
    assert_that!(
        "the joined WM once the last exit was listed",
        "the last WM, whose connection its child holds",
        &control.ask(&mut fixture.headless, VERSION)["wm"],
        |wm| !wm.is_null()
    );
    drop(held);
    until_no_wm(
        &mut control,
        &mut fixture,
        "the last WM's connection to end",
    );
    // Past the 500 ms the compositor waits after a connection closes.
    clock.advance(Duration::from_millis(600));
    assert_eq!(
        only_entry(&mut fixture),
        entry,
        "the list once the connection closed and the wait passed"
    );
}

/// A planned restart, by mod+q or, with `rebuilt`, by mod+q's rebuild,
/// raises nothing, even once the wait after the old WM's closed
/// connection passed before the next WM joined: the next WM waits at a
/// gate until the wait passed, and the test checks that no WM joined in
/// the meantime. The next WM's end is its own: killed from
/// outside, it exited.
#[track_caller]
fn planned_restart_raises_nothing(rebuilt: bool) {
    let folder = short_temp_dir();
    let starts = folder.path().join("starts");
    assert_ok!("the empty list of starts", std::fs::write(&starts, ""));
    let gate = folder.path().join("gate");
    let mut held = held_fifo(&gate);
    // The second start says hello only once the test writes a line to the
    // gate, so the wait after the old WM's connection closed passes before
    // it joins. The other starts do not wait.
    let prelude = format!(
        "[ \"$(wc -l <'{}')\" -eq 1 ] && read -r _ <'{}'; ",
        starts.display(),
        gate.display()
    );
    let rest = format!("echo $$ >>'{}'; exec cat >/dev/null", starts.display());
    let wm = FakeWmProgram::starts_then(&prelude, vec![version(MAJOR, 0)], &rest).command();
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let mut fixture = Fixture::with_clock(clock.clone());
    let build = rebuilt.then(|| FakeBuild::built(&wm));
    match &build {
        Some(build) => fixture
            .headless
            .supervise_wm_rebuilt_by(wm, build.program()),
        None => fixture.headless.supervise_wm(wm),
    }
    let mut control = fixture.connect();
    restart_joined_wm(&mut control, &mut fixture, &starts);
    // Past the 500 ms the compositor waits after a connection closes,
    // with the next WM not yet joined.
    clock.advance(Duration::from_millis(600));
    for _ in 0..ROUNDS {
        // The next WM waits at the gate, so the compositor never settles:
        // the list is read as it stands.
        assert_eq!(
            control.ask(&mut fixture.headless, ERRORS)["diagnostics"],
            json!([]),
            "the diagnostics after mod+q and the wait"
        );
    }
    // The wait passed while no WM was joined.
    assert_that!(
        "the joined WM once the wait passed",
        "none: the next WM waits at the gate",
        &control.ask(&mut fixture.headless, VERSION)["wm"],
        Value::is_null
    );
    assert_ok!("the line that opens the gate", held.write_all(b"\n"));
    let pids = starts_listed(&mut control, &mut fixture, &starts, 2);
    control.wait_joined(&mut fixture.headless);
    let next: i32 = assert_ok!("the next WM's pid", pids[1].parse());
    assert_ok!(
        "the kill of the next WM",
        rustix::process::kill_process(
            assert_some!(
                "the next WM's pid as a pid",
                rustix::process::Pid::from_raw(next)
            ),
            rustix::process::Signal::KILL
        )
    );
    let entry = first_listed(&mut control, &mut fixture);
    assert_eq!(entry["code"], "WMONAD-0001");
}

#[test]
fn waits_mod_q_raises_nothing_after_the_wait_and_the_next_wm_still_tells_its_end() {
    planned_restart_raises_nothing(false);
}

#[test]
fn waits_mod_q_that_rebuilds_raises_nothing_after_the_wait() {
    planned_restart_raises_nothing(true);
}

#[test]
fn waits_a_wm_killed_from_outside_is_listed_as_exited() {
    let entry = exited_three_times("kill -KILL $$");
    assert_contains!(
        "what the exit diagnostic says",
        "signal: 9",
        entry["what"].as_str().unwrap_or_default()
    );
}

#[test]
fn waits_a_wm_terminated_from_outside_is_listed_as_exited() {
    let entry = exited_three_times("kill -TERM $$");
    assert_contains!(
        "what the exit diagnostic says",
        "signal: 15",
        entry["what"].as_str().unwrap_or_default()
    );
}

#[test]
fn waits_a_wm_that_closes_and_exits_with_a_status_within_the_grace_is_listed_as_exited() {
    let entry = exited_three_times("trap 'exit 9' TERM; exec 0<&-; exit 7");
    assert_contains!(
        "what the exit diagnostic says",
        "exit status: 7",
        entry["what"].as_str().unwrap_or_default()
    );
}

#[test]
fn waits_a_wm_that_never_answers_is_listed_as_stopped_in_plain_words() {
    let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
    let (mut fixture, mut control) = joined_hello(clock.clone());
    // Past the hard deadline of the WM's first cycle, which it reads and
    // never answers.
    let entry = until_filled("a diagnostic for the hung WM", &mut None, |got| {
        clock.advance(Duration::from_secs(3));
        let reply = control.ask(&mut fixture.headless, ERRORS);
        *got = reply["diagnostics"]
            .as_array()
            .and_then(|listed| listed.first().cloned());
    });
    assert_eq!(entry["code"], "WMONAD-0004");
    let what = entry["what"].as_str().unwrap_or_default();
    assert_contains!(
        "what the hung diagnostic says",
        "The compositor stopped the WM, because the WM did not answer for ",
        what
    );
    // No cycle number, the protocol's own word for it, reaches the user.
    assert_not_contains!("what the hung diagnostic says", "cycle", what);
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
    // The refusal's own advice, with the session's restart chord, and no
    // command that does not exist yet.
    assert_eq!(
        entry["next"],
        "If wmonad was updated, restart the session; otherwise press super+q to rebuild the config and restart the WM. Compare the installed and the running compositor's versions with `wmonad version` and `wmonad msg version`."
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
            command(Diagnostic {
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

/// A synthetic GHC build log: the step's command, GHC's progress, then an
/// error with quotes and text that is not ASCII, and more errors past the
/// ring's cut.
fn ghc_build_log() -> String {
    format!(
        "$ ghc --make wmonad.hs -threaded -fno-omit-yields
[1 of 2] Compiling Main             ( wmonad.hs, build/Main.o )

{GHC_FIRST_ERROR}

{}",
        "wmonad.hs:9:17: error: [GHC-83865]
    \u{2022} Couldn't match expected type \u{2018}Text\u{2019} with \"grille\"
"
        .repeat(10)
    )
}

/// The first error of [`ghc_build_log`].
const GHC_FIRST_ERROR: &str = "wmonad.hs:5:9: error: [GHC-88464]
    Variable not in scope: tal :: Layout
    Suggested fix: Perhaps use \u{2018}tall\u{2019} (imported from WMonad)";

/// The one entry `wmonad msg errors` lists after mod+q, when the fake
/// front door fails with the message `message` and a build log that
/// holds `log`, and the fake.
#[track_caller]
fn listed_after_failed_build(message: &str, log: &str) -> (Value, FakeBuild) {
    let build = FakeBuild::failed_with_output(message, log);
    let entry = listed_after_build(&Session::default(), build.program());
    (entry, build)
}

/// A session's reserved chords, and the keys that press its restart
/// chord.
struct Session {
    chords: ReservedChords,
    mods: &'static [Key],
    key: Key,
}

impl Default for Session {
    /// The default session: super+q restarts the WM.
    fn default() -> Self {
        Self {
            chords: ReservedChords::default(),
            mods: &[LEFT_META],
            key: Q,
        }
    }
}

impl Session {
    /// The nested session: super+alt+q restarts the WM.
    fn nested() -> Self {
        Self {
            chords: ReservedChords::nested(),
            mods: &[LEFT_META, LEFT_ALT],
            key: Q,
        }
    }

    /// A session whose one restart chord, super+Return, has no character
    /// to show it by.
    fn unshown() -> Self {
        Self {
            chords: ReservedChords::new(vec![(
                Chord {
                    mods: Mods {
                        logo: true,
                        ..Mods::default()
                    },
                    key: Keysym::Return,
                },
                ReservedAction::RestartWm(BusyPolicy::Queue),
            )]),
            mods: &[LEFT_META],
            key: ENTER,
        }
    }
}

/// The one entry `wmonad msg errors` lists after `session`'s restart
/// chord, when the WM runs and `front_door` builds the config.
#[track_caller]
fn listed_after_build(session: &Session, front_door: std::path::PathBuf) -> Value {
    let [entry] = assert_exactly!(
        "the diagnostics listed after the failed build",
        all_listed_after_build(session, front_door)
    );
    entry
}

/// Each entry `wmonad msg errors` lists after `session`'s restart chord,
/// once it lists any, when the WM runs and `front_door` builds the
/// config.
#[track_caller]
fn all_listed_after_build(session: &Session, front_door: std::path::PathBuf) -> Vec<Value> {
    let wm = FakeWmProgram::hello(vec![version(MAJOR, 0)]).command();
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture.headless.set_reserved_chords(session.chords.clone());
    fixture.headless.supervise_wm_rebuilt_by(wm, front_door);
    let mut control = fixture.connect();
    control.wait_joined(&mut fixture.headless);
    assert_eq!(
        chord(&mut fixture.headless, session.mods, session.key),
        Some(ReservedAction::RestartWm(BusyPolicy::Queue)),
        "the restart chord restarts the WM"
    );
    wait_for_all_diagnostics(&mut control, &mut fixture, "the failed build's diagnostic")
}

/// The one diagnostic `wmonad msg errors` lists, waiting for it to
/// appear, once the compositor has run.
#[track_caller]
fn wait_for_first_diagnostic(control: &mut Control, fixture: &mut Fixture, what: &str) -> Value {
    let [entry] = assert_exactly!(
        "the diagnostics listed",
        wait_for_all_diagnostics(control, fixture, what)
    );
    entry
}

/// Each diagnostic `wmonad msg errors` lists, waiting for any to
/// appear, once the compositor has run.
#[track_caller]
fn wait_for_all_diagnostics(
    control: &mut Control,
    fixture: &mut Fixture,
    what: &str,
) -> Vec<Value> {
    until_filled(what, &mut None, |got| {
        let reply = control.ask(&mut fixture.headless, ERRORS);
        *got = reply["diagnostics"]
            .as_array()
            .filter(|listed| !listed.is_empty())
            .cloned();
    })
}

#[test]
fn waits_a_failed_check_on_mod_q_lists_each_diagnostic_of_the_new_wm() {
    let load_error = |subject: &str, line| Diagnostic {
        code: Code::KeyBoundTwice,
        severity: Severity::Error,
        what: "The key M-b of the binding is bound already, so the config fails to load."
            .to_owned(),
        next: "Keep one of the two bindings, then rebuild the config.".to_owned(),
        location: Some(Location {
            file: "wmonad.hs".to_owned(),
            line,
        }),
        subject: Some(subject.to_owned()),
        output: None,
    };
    let build = FakeBuild::check_failed(&[
        load_error("\"M-b\" (one)", 4),
        load_error("\"M-c\" (two)", 7),
    ]);
    let listed = all_listed_after_build(&Session::default(), build.program());
    // The check's diagnostics all came in one build's end, so one ask sees both.
    let [first, second] = assert_exactly!("the diagnostics listed after the failed check", listed);
    for (entry, (subject, line)) in [
        (first, ("\"M-b\" (one)", 4)),
        (second, ("\"M-c\" (two)", 7)),
    ] {
        assert_eq!(entry["code"], "WMONAD-0017");
        assert_eq!(entry["subject"], subject);
        assert_eq!(
            (&entry["file"], &entry["line"]),
            (&json!("wmonad.hs"), &json!(line))
        );
    }
}

/// The real front door's `wmonad build --json` output for a new WM whose
/// check found a hundred errors, as the Haskell tests write it from a run
/// of the front door and a WM.
const HUNDRED_ERRORS: &str =
    include_str!("../../../haskell/wmonad/test/golden/build-json-check-found-errors.txt");

/// The lines of [`HUNDRED_ERRORS`], each as JSON.
#[track_caller]
fn hundred_errors_lines() -> Vec<Value> {
    HUNDRED_ERRORS
        .lines()
        .map(|line| {
            assert_ok!(
                "a line of the real front door's output",
                serde_json::from_str(line)
            )
        })
        .collect()
}

#[test]
fn waits_a_check_that_finds_a_hundred_errors_lists_each_whole() {
    let build = FakeBuild::answering(&hundred_errors_lines(), Gate::Open);
    assert_hundred_errors_listed(&all_listed_after_build(
        &Session::default(),
        build.program(),
    ));
}

#[test]
fn waits_a_check_at_the_sessions_start_that_finds_a_hundred_errors_lists_each_whole() {
    let logged = hundred_errors_lines();
    // A result that names no kept log still has its report read.
    let mut unlogged = logged.clone();
    if let Some(result) = unlogged.last_mut().and_then(Value::as_object_mut) {
        result.remove("log");
    }
    for lines in [logged, unlogged] {
        let (listed, _build) = all_listed_at_start(StartBuild::check_found_errors(&lines));
        assert_hundred_errors_listed(&listed);
    }
}

/// The role test's path, as libtest's `--exact` takes it.
const LOAD_FAILS_ROLE: &str = "role_a_wm_whose_config_fails_to_load";

/// The diagnostics that the real WM made for the hundred errors of
/// [`HUNDRED_ERRORS`], in their order.
#[track_caller]
fn hundred_errors_diagnostics() -> Vec<Diagnostic> {
    hundred_errors_lines()
        .iter()
        .filter_map(|line| line["diagnostic"].as_str())
        .map(|text| {
            assert_ok!(
                "a diagnostic of the real WM",
                Diagnostic::from_bytes(&test_assert::bytes::unhex(text))
            )
        })
        .collect()
}

/// A WM whose config fails to load, when the test below starts this
/// binary as one; else nothing. It does what the real WM does then: it
/// says hello, answers its first cycle with each diagnostic of its load
/// and no other command, and exits 1 at once. The diagnostics are those
/// the real WM made ([`hundred_errors_diagnostics`]).
#[test]
#[ignore = "the test's WM: the test starts this binary again to run it"]
#[expect(
    clippy::exit,
    reason = "the real WM exits 1 at once after its answer, and so must this one"
)]
fn role_a_wm_whose_config_fails_to_load() {
    if std::env::var_os(WM_ROLE).is_none() {
        return;
    }
    let mut wm = FakeWm::on_stdin();
    wm.send(&FakeWm::hello_bytes(vec![version(MAJOR, MINOR)]));
    let answer = wm.read_answer();
    assert!(
        matches!(answer, FakeAnswer::Ack(..)),
        "the compositor refused the WM: {answer:?}"
    );
    let start = loop {
        if wm.next_frame_type() == ManageStart::FRAME_TYPE {
            break wm.read_message::<ManageStart>();
        }
        let _filter: LogFilterSet = wm.read_message();
    };
    wm.send_message(&ManageFinish {
        seq: start.seq,
        commands: hundred_errors_diagnostics()
            .into_iter()
            .map(|diagnostic| Command::Diagnostic(Box::new(diagnostic)))
            .collect(),
        saved_state: None,
    });
    std::process::exit(1);
}

#[test]
fn waits_a_wm_whose_config_fails_to_load_and_exits_is_listed_with_each_error() {
    let scratch = short_temp_dir();
    let wm = FakeWmProgram::this_test(LOAD_FAILS_ROLE, &scratch.path().join("pids")).command();
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture.headless.supervise_wm(wm);
    let mut control = fixture.connect();
    // Once the WM's exit is listed, the compositor has acted on it.
    let listed = until_filled("the failed WM's exit", &mut None, |got| {
        let reply = control.ask(&mut fixture.headless, ERRORS);
        *got = reply["diagnostics"]
            .as_array()
            .filter(|listed| listed.iter().any(|entry| entry["code"] == "WMONAD-0001"))
            .cloned();
    });
    let (exits, errors): (Vec<Value>, Vec<Value>) = listed
        .into_iter()
        .partition(|entry| entry["code"] == "WMONAD-0001");
    let [exit] = assert_exactly!("the WM's exits listed", exits);
    assert_hundred_errors_listed(&errors);
    // The supervisor starts the WM again after each exit. Each start's
    // answer was read, whether its exit came first or not: each error
    // came as often as the WM exited.
    for error in &errors {
        assert_eq!(error["count"], exit["count"], "the count of {error}");
    }
}

/// `listed` holds each of the hundred errors of [`HUNDRED_ERRORS`], in
/// its order, each whole.
#[track_caller]
fn assert_hundred_errors_listed(listed: &[Value]) {
    assert_eq!(listed.len(), 100, "each error of the check is listed");
    for (entry, line) in listed.iter().zip(1..) {
        assert_eq!(entry["code"], "WMONAD-0015");
        assert_eq!(
            entry["subject"],
            json!(format!("\"M-bad{line}\" (binding {line})"))
        );
        assert_eq!(
            (&entry["file"], &entry["line"]),
            (&json!("wmonad.hs"), &json!(line))
        );
        // Whole: the ring cut no text of it.
        assert_ends_with!(
            "what the diagnostic says",
            "So the config fails to load.",
            entry["what"].as_str().unwrap_or_default()
        );
    }
}

/// `entry` is a failed build's diagnostic of `message`, with the
/// excerpt of the GHC log `log` and its path shown as a user reads it,
/// naming `chord` to build again.
#[track_caller]
fn assert_ghc_failed_entry(
    entry: &Value,
    message: &str,
    log: &str,
    path: &std::path::Path,
    chord: &str,
) {
    assert_eq!(entry["code"], "WMONAD-0008");
    assert_eq!(entry["severity"], "error");
    assert_eq!(
        (&entry["file"], &entry["line"]),
        (&json!("wmonad.hs"), &json!(5))
    );
    let text = |key: &str| entry[key].as_str().unwrap_or_default().to_owned();
    assert_contains!("what the diagnostic says", message, &text("what"));
    // The path as the user reads it: a temporary folder under HOME, as
    // on CI, shows with `~` for HOME.
    let shown = shown_path(
        assert_some!("the build log's UTF-8 path", path.to_str()),
        std::env::var_os("HOME").as_deref(),
    );
    assert_contains!(
        "the diagnostic's next step",
        &format!("The build's whole output is in {shown}."),
        &text("next")
    );
    assert_contains!(
        "the diagnostic's next step",
        &format!("then press {chord} to build again."),
        &text("next")
    );
    let output = text("output");
    assert_starts_with!("the excerpt", GHC_FIRST_ERROR, &output);
    assert_ends_with!(
        "the excerpt, cut at a line",
        &format!("\n{CUT_MARKER}"),
        &output
    );
    assert_contains!("the log", output.trim_end_matches(CUT_MARKER), log);
}

#[test]
fn waits_a_failed_build_on_mod_q_is_listed_with_its_first_ghc_error_and_its_logs_path() {
    let log = ghc_build_log();
    let (entry, build) = listed_after_failed_build(
        "ghc --make wmonad.hs: failed with exit code 1 after 1s200ms.",
        &log,
    );
    assert_ghc_failed_entry(
        &entry,
        "ghc --make wmonad.hs: failed with exit code 1 after 1s200ms.",
        &log,
        build.log().expect("the fake's build log").as_path(),
        "super+q",
    );
}

/// Past two reads of the log (1 MiB each), lines of a build that says nothing
/// GHC-shaped.
fn long_noise() -> String {
    use std::fmt::Write as _;
    let mut noise = String::new();
    for n in 0..64_000 {
        assert_ok!(
            "a line of the noise",
            writeln!(noise, "building part {n:05} of a dependency")
        );
    }
    noise
}

#[test]
fn waits_a_long_failed_build_with_no_ghc_error_is_listed_with_its_last_lines() {
    let log = format!("{}the final reason: the linker failed\n", long_noise());
    assert!(
        log.len() > 2 * 1024 * 1024,
        "the log is longer than two reads"
    );
    let (entry, _build) =
        listed_after_failed_build("./build: failed with exit code 1 after 9s.", &log);
    let output = entry["output"].as_str().unwrap_or_default().to_owned();
    assert_ends_with!(
        "the excerpt of the log's last lines",
        "building part 63999 of a dependency\nthe final reason: the linker failed",
        &output
    );
    assert_eq!(entry["file"], Value::Null);
}

#[test]
fn waits_a_long_failed_build_whose_first_ghc_error_comes_late_is_listed_at_that_error() {
    let log = format!("{}{GHC_FIRST_ERROR}\n", long_noise());
    assert!(
        log.len() > 2 * 1024 * 1024,
        "the log is longer than two reads"
    );
    let (entry, _build) = listed_after_failed_build("ghc: failed with exit code 1 after 9s.", &log);
    assert_eq!(
        (&entry["file"], &entry["line"]),
        (&json!("wmonad.hs"), &json!(5))
    );
    let output = entry["output"].as_str().unwrap_or_default().to_owned();
    assert_starts_with!("the excerpt of the late error", GHC_FIRST_ERROR, &output);
}

/// The one diagnostic listed once the supervisor gave up on `wm`, in a
/// session with the reserved chords `chords`.
#[track_caller]
fn listed_in_session(chords: ReservedChords, wm: WmCommand) -> Value {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture.headless.set_reserved_chords(chords);
    fixture.headless.supervise_wm(wm);
    only_entry(&mut fixture)
}

/// A WM that did not start, one that exited and one the compositor
/// stopped, each failing at each of its starts.
fn failing_wms(folder: &std::path::Path) -> [(&'static str, WmCommand); 3] {
    [
        ("WMONAD-0003", missing_wm()),
        (
            "WMONAD-0001",
            FakeWmProgram::joins_then_exits(vec![version(MAJOR, 0)], 3).command(),
        ),
        (
            "WMONAD-0004",
            FakeWmProgram::hello_then_garbage(vec![version(MAJOR, 0)], &folder.join("log"))
                .command(),
        ),
    ]
}

#[test]
fn waits_each_failed_wm_in_the_nested_session_names_its_restart_chord() {
    let folder = short_temp_dir();
    for (code, wm) in failing_wms(folder.path()) {
        let entry = listed_in_session(ReservedChords::nested(), wm);
        assert_eq!(entry["code"], code);
        assert_ends_with!(
            "the failed WM's next step",
            "fix the cause, then press super+alt+q.",
            entry["next"].as_str().unwrap_or_default()
        );
    }
}

#[test]
fn waits_each_failed_wm_in_a_session_with_no_restart_chord_says_to_restart_the_session() {
    let folder = short_temp_dir();
    for (code, wm) in failing_wms(folder.path()) {
        let entry = listed_in_session(ReservedChords::new(Vec::new()), wm);
        assert_eq!(entry["code"], code);
        let next = entry["next"].as_str().unwrap_or_default();
        assert_ends_with!(
            "the failed WM's next step",
            "fix the cause, then restart the session.",
            next
        );
        assert_not_contains!("the failed WM's next step", "press", next);
    }
}

#[test]
fn waits_a_refused_hello_in_the_nested_session_names_its_restart_chord() {
    let entry = listed_in_session(
        ReservedChords::nested(),
        FakeWmProgram::hello(vec![version(99, 0)]).command(),
    );
    assert_eq!(entry["code"], "WMONAD-0002");
    assert_contains!(
        "the refused hello's next step",
        "If wmonad was updated, restart the session; otherwise press super+alt+q to rebuild the config and restart the WM.",
        entry["next"].as_str().unwrap_or_default()
    );
}

#[test]
fn waits_a_refused_hello_in_a_session_with_no_restart_chord_says_to_restart_the_session() {
    let entry = listed_in_session(
        ReservedChords::new(Vec::new()),
        FakeWmProgram::hello(vec![version(99, 0)]).command(),
    );
    assert_eq!(entry["code"], "WMONAD-0002");
    let next = entry["next"].as_str().unwrap_or_default();
    assert_starts_with!(
        "the refused hello's next step",
        "Restart the session, which starts an updated wmonad and rebuilds the config.",
        next
    );
    assert_not_contains!("the refused hello's next step", "press", next);
}

#[test]
fn waits_each_failed_build_in_the_nested_session_names_its_restart_chord() {
    let failed = FakeBuild::failed_with_output("ghc: failed with exit code 1 after 1s.", "");
    let no_result = FakeBuild::no_result();
    let folder = short_temp_dir();
    let builds = [
        ("WMONAD-0008", failed.program()),
        ("WMONAD-0012", no_result.program()),
        ("WMONAD-0013", folder.path().join("no-such-front-door")),
    ];
    for (code, front_door) in builds {
        let entry = listed_after_build(&Session::nested(), front_door);
        assert_eq!(entry["code"], code);
        assert_contains!(
            "the failed build's next step",
            "then press super+alt+q to build again.",
            entry["next"].as_str().unwrap_or_default()
        );
    }
}

#[test]
fn waits_a_failed_build_whose_restart_chord_cannot_be_shown_says_to_restart_the_session() {
    let build = FakeBuild::failed_with_output("ghc: failed with exit code 1 after 1s.", "");
    let entry = listed_after_build(&Session::unshown(), build.program());
    assert_eq!(entry["code"], "WMONAD-0008");
    let next = entry["next"].as_str().unwrap_or_default();
    assert_contains!(
        "the failed build's next step",
        "then restart the session to build again.",
        next
    );
    assert_not_contains!("the failed build's next step", "press", next);
}

/// The one diagnostic `wmonad msg errors` lists once a session started
/// with `failed`, waiting for the start build's log to be read off the
/// event loop.
#[track_caller]
fn listed_at_start(failed: StartBuild) -> (Value, StartBuild) {
    let (listed, failed) = all_listed_at_start(failed);
    let [entry] = assert_exactly!("the diagnostics listed", listed);
    (entry, failed)
}

/// Each diagnostic `wmonad msg errors` lists once a session started with
/// `failed`, waiting for the start build's files to be read off the
/// event loop.
#[track_caller]
fn all_listed_at_start(failed: StartBuild) -> (Vec<Value>, StartBuild) {
    let wm = FakeWmProgram::hello(vec![version(MAJOR, 0)]).command();
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture
        .headless
        .supervise_wm_with_failed_build(wm, None, Some(failed.line().to_owned()));
    let mut control = fixture.connect();
    let listed =
        wait_for_all_diagnostics(&mut control, &mut fixture, "the start build's diagnostics");
    (listed, failed)
}

#[test]
fn waits_a_failed_build_at_start_is_listed_with_its_first_ghc_error_and_its_logs_path() {
    let log = ghc_build_log();
    let build = StartBuild::failed_with_output(
        "ghc --make wmonad.hs: failed with exit code 1 after 1s200ms.",
        &log,
    );
    let (entry, build) = listed_at_start(build);
    assert_ghc_failed_entry(
        &entry,
        "ghc --make wmonad.hs: failed with exit code 1 after 1s200ms.",
        &log,
        build.log().expect("the start build's log").as_path(),
        "super+q",
    );
    let what = entry["what"].as_str().unwrap_or_default();
    assert_contains!(
        "what the diagnostic says",
        "the last WM that built starts",
        what
    );
    assert_not_contains!("what the diagnostic says", "keeps running", what);
}

/// A fixture whose hello WM has joined, and a control client for it.
#[track_caller]
fn joined_hello(clock: FakeClock) -> (Fixture, Control) {
    let mut fixture = Fixture::with_clock(clock);
    fixture
        .headless
        .supervise_wm(FakeWmProgram::hello(vec![version(MAJOR, 0)]).command());
    let mut control = fixture.connect();
    control.wait_joined(&mut fixture.headless);
    (fixture, control)
}

#[test]
fn waits_a_session_started_without_a_failed_build_lists_none() {
    let (mut fixture, mut control) = joined_hello(FakeClock::at(Timestamp::UNIX_EPOCH));
    assert_eq!(
        control.ask(&mut fixture.headless, ERRORS),
        json!({"reply": "errors", "diagnostics": [], "dropped": 0})
    );
}

#[test]
fn waits_a_failed_build_at_start_with_no_log_is_listed_without_an_excerpt() {
    let (entry, _build) = listed_at_start(StartBuild::failed_without_log());
    assert_eq!(entry["code"], "WMONAD-0010");
    assert_eq!(entry["output"], Value::Null);
    assert_eq!(entry["file"], Value::Null);
    assert_contains!(
        "what the diagnostic says",
        "the last WM that built starts",
        entry["what"].as_str().unwrap_or_default()
    );
    assert_contains!(
        "the diagnostic's next step",
        "Install the tool",
        entry["next"].as_str().unwrap_or_default()
    );
    assert_contains!(
        "the diagnostic's next step",
        "then press super+q to build again.",
        entry["next"].as_str().unwrap_or_default()
    );
}

#[test]
fn waits_a_failed_build_at_start_whose_log_cannot_be_read_is_listed_without_an_excerpt_and_logs_why()
 {
    capturing("info", |hub| {
        let build = StartBuild::failed_with_missing_log();
        let log = build
            .log()
            .expect("the start build's missing log")
            .to_string_lossy()
            .into_owned();
        let (entry, _) = listed_at_start(build);
        assert_eq!(entry["code"], "WMONAD-0008");
        assert_eq!(entry["output"], Value::Null);
        let records = hub.ring();
        let logged: Vec<wmonad_comp::log::Draft> = with_message(
            &records,
            "the config's build failed; the last WM that built starts",
        )
        .into_iter()
        .cloned()
        .collect();
        let [failed] = assert_exactly!("the records of the failed build at the start", logged);
        assert_eq!(failed.level, wmonad_comp::log::Level::Warn);
        assert_eq!(text(&failed, "failure"), Some("step-failed"));
        assert_eq!(text(&failed, "log"), Some(log.as_str()));
        assert_some!(
            "the failed build's record's unread field",
            text(&failed, "unread")
        );
        assert_eq!(text(&failed, "output"), None);
    });
}

#[test]
fn waits_a_wm_restart_after_a_failed_start_raises_the_start_diagnostic_once() {
    let folder = short_temp_dir();
    let starts = folder.path().join("starts");
    assert_ok!("the empty list of starts", std::fs::write(&starts, ""));
    let rest = format!("echo $$ >>'{}'; exec cat >/dev/null", starts.display());
    let wm = FakeWmProgram::joins_then(vec![version(MAJOR, 0)], &rest).command();
    let build = StartBuild::failed_with_output(
        "ghc --make wmonad.hs: failed with exit code 1 after 1s200ms.",
        &ghc_build_log(),
    );
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture
        .headless
        .supervise_wm_with_failed_build(wm, None, Some(build.line().to_owned()));
    let mut control = fixture.connect();
    let entry =
        wait_for_first_diagnostic(&mut control, &mut fixture, "the start build's diagnostic");
    assert_eq!(entry["code"], "WMONAD-0008");
    assert_eq!(entry["count"], 1);
    // Restart the WM on mod+q, with no rebuild.
    restart_joined_wm(&mut control, &mut fixture, &starts);
    starts_listed(&mut control, &mut fixture, &starts, 2);
    control.wait_joined(&mut fixture.headless);
    let [after] = assert_exactly!(
        "the diagnostics listed after the restart",
        control.ask(&mut fixture.headless, ERRORS)["diagnostics"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    );
    assert_eq!(after["code"], "WMONAD-0008");
    // The fake clock stands still, so a second raising would bump this
    // entry's count within the repeat window instead of adding another.
    assert_eq!(after["count"], 1);
    assert_contains!(
        "what the diagnostic says after the restart",
        "the last WM that built starts",
        after["what"].as_str().unwrap_or_default()
    );
}

/// A session started with `line` that is not a `failed` result lists no
/// diagnostic, and logs a warning that names what it got.
#[track_caller]
fn start_with_bad_line_logs_a_warning(line: &str) {
    capturing("info", |hub| {
        let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
        fixture.headless.supervise_wm_with_failed_build(
            FakeWmProgram::hello(vec![version(MAJOR, 0)]).command(),
            None,
            Some(line.to_owned()),
        );
        let mut control = fixture.connect();
        control.wait_joined(&mut fixture.headless);
        assert_eq!(
            control.ask(&mut fixture.headless, ERRORS)["diagnostics"],
            json!([])
        );
        let records = hub.ring();
        let logged: Vec<wmonad_comp::log::Draft> = with_message(
            &records,
            "the build result given at the session's start is not a failed build; the session starts without its diagnostic",
        )
        .into_iter()
        .cloned()
        .collect();
        let [warning] = assert_exactly!("the warning of the start build line", logged);
        assert_eq!(warning.level, wmonad_comp::log::Level::Warn);
        assert_eq!(text(&warning, "line"), Some(line));
    });
}

#[test]
fn waits_a_malformed_start_build_line_raises_nothing_and_logs_a_warning() {
    start_with_bad_line_logs_a_warning("not json");
}

#[test]
fn waits_a_built_start_build_line_raises_nothing_and_logs_a_warning() {
    start_with_bad_line_logs_a_warning(r#"{"result":"built","wm":["/wm"]}"#);
}

#[test]
fn waits_a_failed_start_build_line_with_an_unknown_kind_raises_nothing_and_logs_a_warning() {
    start_with_bad_line_logs_a_warning(r#"{"result":"failed","failure":"exploded","message":"x"}"#);
}
