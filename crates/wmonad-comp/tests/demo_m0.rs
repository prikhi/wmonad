//! The M0 demo, mod+q on a session with a terminal open (#28). A
//! supervised WM lays the terminal's window out. mod+q rebuilds the config
//! and restarts the WM: the new WM is a process of its own with a hello of
//! its own, the client stays connected, and once the compositor settles,
//! its state is what it was before.
//!
//! A fake front door plays the build. This test binary, started again in
//! the role test below, plays both WMs: each answers every cycle with the
//! column layout. Every test here captures the log, so they keep a binary
//! of their own (`wmonad_test_support::log::capture`).

use std::path::Path;

use serde_json::json;
use wmonad_comp::chords::{BusyPolicy, ReservedAction};
use wmonad_comp::headless::Headless;
use wmonad_comp::log::Hub;
use wmonad_test_support::build::FakeBuild;
use wmonad_test_support::client::Client;
use wmonad_test_support::control::{Control, Fixture};
use wmonad_test_support::keys::{LEFT_META, Q, chord};
use wmonad_test_support::log::capturing;
use wmonad_test_support::wm::modes::serve_as_wm;
use wmonad_test_support::wm::{FakeWmProgram, missing_wm};

/// The role test's path, as libtest's `--exact` takes it.
const ROLE: &str = "role_the_demo_wm";

/// The demo's WM, when the demo starts this binary as one; else nothing.
#[test]
#[ignore = "the demo's WM: the demo starts this binary again to run it"]
fn role_the_demo_wm() {
    let _played = serve_as_wm();
}

/// Wait until nothing the WM decides is pending.
#[track_caller]
fn settled(control: &mut Control, headless: &mut Headless) {
    let line = json!({"request": "settled"}).to_string();
    assert_eq!(
        control.ask_waiting_here(headless, &line),
        json!({"reply": "settled"})
    );
}

/// The WMs' pids, one line per start, from the file at `pids`.
#[track_caller]
fn started(pids: &Path) -> Vec<String> {
    std::fs::read_to_string(pids)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// How many WMs said hello and joined, by the compositor's log.
fn hellos(hub: &Hub) -> usize {
    hub.ring()
        .iter()
        .filter(|record| record.draft().message == "the WM joined its session")
        .count()
}

/// Press mod+q, the restart chord.
#[track_caller]
fn mod_q(headless: &mut Headless) {
    assert_eq!(
        chord(headless, &[LEFT_META], Q),
        Some(ReservedAction::RestartWm(BusyPolicy::Queue))
    );
}

#[test]
fn waits_demo_m0_mod_q_restarts_the_wm_and_the_terminal_keeps_its_place() {
    capturing("info", |hub| {
        let folder = tempfile::tempdir().expect("a scratch folder");
        let pids = folder.path().join("pids");
        let wm = FakeWmProgram::this_test(ROLE, &pids).command();
        let build = FakeBuild::built(&wm);
        let mut fixture = Fixture::new();
        fixture
            .headless
            .supervise_wm_rebuilt_by(wm, build.program());
        let mut control = fixture.connect();
        settled(&mut control, &mut fixture.headless);

        // A terminal maps, and the WM lays it out.
        let mut client = Client::connect(&mut fixture.headless);
        client.open_window(&mut fixture.headless);
        settled(&mut control, &mut fixture.headless);
        client.exchange(&mut fixture.headless);
        let before = fixture.headless.snapshot();
        insta::assert_snapshot!("before", before);

        mod_q(&mut fixture.headless);
        // Through the build, the old WM's end and the new WM's first cycle.
        settled(&mut control, &mut fixture.headless);
        assert_eq!(build.runs(), ["build --json"]);
        let pids_seen = started(&pids);
        assert_eq!(pids_seen.len(), 2, "two WMs started: {pids_seen:?}");
        assert_ne!(pids_seen[0], pids_seen[1], "the new WM is a new process");
        assert_eq!(hellos(hub), 2, "each WM said its own hello");

        // The client is still connected, its window still mapped where it
        // was.
        client.exchange(&mut fixture.headless);
        settled(&mut control, &mut fixture.headless);
        assert_eq!(fixture.headless.windows(), 1);
        assert_eq!(fixture.headless.snapshot(), before);

        // The new WM knows the window from before: a second one shares the
        // output with it in two columns.
        client.open_window(&mut fixture.headless);
        settled(&mut control, &mut fixture.headless);
        client.exchange(&mut fixture.headless);
        insta::assert_snapshot!("second_window", fixture.headless.snapshot());
    });
}

#[test]
fn waits_with_no_front_door_settled_waits_for_the_wm_that_mod_q_starts() {
    capturing("info", |hub| {
        let folder = tempfile::tempdir().expect("a scratch folder");
        let pids = folder.path().join("pids");
        let mut fixture = Fixture::new();
        fixture
            .headless
            .supervise_wm(FakeWmProgram::this_test(ROLE, &pids).command());
        let mut control = fixture.connect();
        settled(&mut control, &mut fixture.headless);

        mod_q(&mut fixture.headless);
        settled(&mut control, &mut fixture.headless);
        assert_eq!(started(&pids).len(), 2);
        assert_eq!(hellos(hub), 2);
    });
}

#[test]
fn waits_settled_replies_once_a_restart_s_wm_cannot_start_and_the_supervisor_gives_up() {
    capturing("info", |hub| {
        let folder = tempfile::tempdir().expect("a scratch folder");
        let pids = folder.path().join("pids");
        let build = FakeBuild::built(&missing_wm());
        let mut fixture = Fixture::new();
        fixture.headless.supervise_wm_rebuilt_by(
            FakeWmProgram::this_test(ROLE, &pids).command(),
            build.program(),
        );
        let mut control = fixture.connect();
        settled(&mut control, &mut fixture.headless);

        mod_q(&mut fixture.headless);
        settled(&mut control, &mut fixture.headless);
        let gave_up = hub
            .ring()
            .iter()
            .filter(|record| {
                record.draft().message == "no WM is left to start; the session goes on without one"
            })
            .count();
        assert_eq!(gave_up, 1, "the supervisor gave up on the WM that built");
    });
}
