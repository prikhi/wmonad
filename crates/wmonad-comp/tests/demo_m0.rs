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
//!
//! The demo with the real pieces, the real front door, the example config
//! and a real foot, needs foot and the flake's `wmonad-trial` on `PATH`, so
//! it is ignored here and runs in the Nix check `wmonad-demo-m0`
//! (`nix build .#checks.x86_64-linux.wmonad-demo-m0`).

use std::path::{Path, PathBuf};
use std::process::Command;

use jiff::Timestamp;
use serde_json::json;
use test_assert::assert_contains;
use wmonad_comp::chords::{BusyPolicy, Mods, ReservedAction, ReservedChords};
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{Hub, Value};
use wmonad_test_support::build::{FakeBuild, FrontDoor};
use wmonad_test_support::client::{Client, start_program};
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::{Control, Fixture};
use wmonad_test_support::keys::{LEFT_META, Q, chord};
use wmonad_test_support::log::{capturing, fields_of};
use wmonad_test_support::process::cleared_command;
use wmonad_test_support::socket::short_temp_dir;
use wmonad_test_support::turns::until_filled;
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

/// The gave-up records logged so far.
fn gave_up(hub: &Hub) -> Vec<wmonad_comp::log::Draft> {
    hub.ring()
        .iter()
        .map(|record| record.draft().clone())
        .filter(|draft| draft.message.contains("no WM is left"))
        .collect()
}

/// The text field `name` of `draft`, if it has one.
fn field_of(draft: &wmonad_comp::log::Draft, name: &str) -> Option<String> {
    for (key, value) in &draft.fields {
        if key == name
            && let Value::Text(text) = value
        {
            return Some(text.clone());
        }
    }
    None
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
        let gave_up = gave_up(hub);
        assert_eq!(
            gave_up.len(),
            1,
            "the supervisor gave up on the WM that built"
        );
        assert_contains!("the gave-up line", "wmonad log", &gave_up[0].message);
        assert_eq!(
            field_of(&gave_up[0], "chord").as_deref(),
            Some("super+q"),
            "the gave-up line's chord field"
        );
    });
}

/// The gave-up records for a WM that exits at once, under `chords`.
#[track_caller]
fn run_gave_up(hub: &Hub, chords: ReservedChords) -> Vec<wmonad_comp::log::Draft> {
    let mut fixture = Fixture::with_clock(FakeClock::at(Timestamp::UNIX_EPOCH));
    fixture.headless.set_reserved_chords(chords);
    fixture
        .headless
        .supervise_wm(FakeWmProgram::exits(1).command());
    until_filled("the gave-up line", &mut None, |got| {
        fixture
            .headless
            .dispatch()
            .expect("dispatch the compositor");
        if !gave_up(hub).is_empty() {
            *got = Some(());
        }
    });
    gave_up(hub)
}

#[test]
fn waits_the_gave_up_line_names_the_alt_restart_chord_and_the_log() {
    capturing("info", |hub| {
        let gave_up = run_gave_up(
            hub,
            ReservedChords::with_mod(Mods {
                alt: true,
                ..Mods::default()
            }),
        );
        assert_eq!(gave_up.len(), 1, "the supervisor gave up");
        assert_contains!("the gave-up line", "wmonad log", &gave_up[0].message);
        assert_eq!(
            field_of(&gave_up[0], "chord").as_deref(),
            Some("alt+q"),
            "the gave-up line's chord field"
        );
    });
}

#[test]
fn waits_the_gave_up_line_with_no_restart_chord_names_the_session_restart() {
    capturing("info", |hub| {
        let quit_only = ReservedChords::new(vec![(
            wmonad_comp::chords::Chord {
                mods: Mods {
                    logo: true,
                    shift: true,
                    ..Mods::default()
                },
                key: smithay::input::keyboard::Keysym::q,
            },
            ReservedAction::Quit,
        )]);
        let gave_up = run_gave_up(hub, quit_only);
        assert_eq!(gave_up.len(), 1, "the supervisor gave up");
        assert_contains!(
            "the gave-up line",
            "restart the session to start the WM again",
            &gave_up[0].message
        );
        assert_contains!("the gave-up line", "wmonad log", &gave_up[0].message);
        assert_eq!(field_of(&gave_up[0], "chord"), None, "no chord field");
    });
}

/// The example config, which the real front door builds.
fn example_config() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/minimal")
}

/// foot, the terminal, from `PATH`, with a shell and nothing of the
/// machine's but `PATH` and the fonts' config, with its home and runtime
/// folder in `folder`. It runs under `setpriv --pdeathsig KILL`, so the
/// kernel ends it with the thread that started it, as it does a fake WM.
fn foot(folder: &Path) -> Command {
    let mut command = cleared_command("setpriv");
    command
        .args(["--pdeathsig", "KILL", "--", "foot", "--", "/bin/sh"])
        .env("HOME", folder.join("home"))
        .env("XDG_RUNTIME_DIR", folder);
    for name in ["PATH", "FONTCONFIG_FILE"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
}

#[test]
#[ignore = "needs foot and the flake's wmonad-trial on PATH: the Nix check wmonad-demo-m0 runs it"]
fn waits_demo_m0_with_the_real_front_door_the_example_config_and_foot() {
    capturing("info", |hub| {
        let folder = short_temp_dir();
        let front_door = FrontDoor::building(&example_config());
        let wm = front_door.build();
        let mut fixture = Fixture::new();
        fixture
            .headless
            .supervise_wm_rebuilt_by(wm, front_door.program());
        let mut control = fixture.connect();
        settled(&mut control, &mut fixture.headless);

        // foot maps its window, and the WM lays it out.
        let mut foot = start_program(&mut fixture.headless, foot(folder.path()));
        until_filled("foot's window", &mut None, |mapped| {
            fixture
                .headless
                .dispatch()
                .expect("dispatch the compositor");
            if fixture.headless.windows() == 1 {
                *mapped = Some(());
            }
        });
        settled(&mut control, &mut fixture.headless);
        let before = fixture.headless.snapshot();
        insta::assert_snapshot!("real_before", before);

        mod_q(&mut fixture.headless);
        // Through the real build, the old WM's end and the new WM's first
        // cycle.
        settled(&mut control, &mut fixture.headless);
        assert_eq!(
            fields_of(hub, "started the config's build", "program"),
            [Value::Text(front_door.program().display().to_string())],
            "mod+q ran the real front door's build"
        );
        let pids = fields_of(hub, "the WM joined its session", "pid");
        assert_eq!(pids.len(), 2, "each WM said its own hello: {pids:?}");
        assert_ne!(pids[0], pids[1], "the new WM is a new process");

        // foot is still running and connected, its window where it was.
        assert_eq!(foot.exited(), None, "foot is still running");
        assert_eq!(fixture.headless.windows(), 1);
        assert_eq!(fixture.headless.snapshot(), before);
    });
}
