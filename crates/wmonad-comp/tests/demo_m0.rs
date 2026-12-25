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

use serde_json::json;
use test_assert::assert_contains;
use wmonad_comp::chords::{BusyPolicy, ReservedAction};
use wmonad_comp::headless::Headless;
use wmonad_test_support::build::FakeBuild;
use wmonad_test_support::client::Client;
use wmonad_test_support::control::{Control, Fixture};
use wmonad_test_support::keys::{LEFT_META, Q, chord};
use wmonad_test_support::log::capturing;
use wmonad_test_support::wm::FakeWmProgram;
use wmonad_test_support::wm::modes::serve_as_wm;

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
        insta::assert_snapshot!(before);

        assert_eq!(
            chord(&mut fixture.headless, &[LEFT_META], Q),
            Some(ReservedAction::RestartWm(BusyPolicy::Queue))
        );
        // Through the build, the old WM's end and the new WM's first cycle.
        settled(&mut control, &mut fixture.headless);
        client.exchange(&mut fixture.headless);
        settled(&mut control, &mut fixture.headless);

        assert_eq!(build.runs(), ["build --json"]);
        let started: Vec<String> = std::fs::read_to_string(&pids)
            .expect("the WMs' pids")
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(started.len(), 2, "two WMs started: {started:?}");
        assert_ne!(started[0], started[1], "the new WM is a new process");
        let hellos = hub
            .ring()
            .iter()
            .filter(|record| record.draft().message == "the WM joined its session")
            .count();
        assert_eq!(hellos, 2, "each WM said its own hello");
        // The client is still connected, its window still mapped, and the
        // new WM put it where the old one had.
        assert_eq!(fixture.headless.windows(), 1);
        assert_contains!(
            "the state after mod+q",
            "win ",
            &fixture.headless.snapshot()
        );
        assert_eq!(fixture.headless.snapshot(), before);
    });
}
