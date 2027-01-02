//! mod+q on a supervised WM. The compositor rebuilds the config with the
//! front door's `build --json` and restarts the WM that built. A failed
//! build keeps the old WM and logs why, a missing config starts the stock
//! WM the build names, and a restart asked for while a build runs follows
//! its busy policy. With no front door, mod+q starts the same WM again. A
//! fake front door plays the build and fake WM programs play the WMs.
//!
//! The fake WMs answer no cycle, so these tests wait on what the WMs were
//! sent and on the compositor's log records, never on `settled`. Every
//! test here captures the log, so they share a binary of their own
//! (`wmonad_test_support::log::capture`).

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::path::{Path, PathBuf};

use serde_json::json;
use smithay::input::keyboard::Keysym;
use test_assert::{assert_contains, assert_not_contains};
use wmonad_comp::chords::{BusyPolicy, Chord, Mods, ReservedAction, ReservedChords};
use wmonad_comp::diag::build_excerpt;
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{Draft, Hub, Level, Value};
use wmonad_comp::wm::supervisor::WmCommand;
use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Severity};
use wmonad_proto::generated::log::LogLocation;
use wmonad_proto::generated::session::{HelloAck, ManageStart, SessionStart};
use wmonad_proto::wire::Framed;
use wmonad_test_support::build::{FakeBuild, Gate};
use wmonad_test_support::keys::{LEFT_ALT, LEFT_META, Q, R, chord};
use wmonad_test_support::log::{capturing, field, text, with_message};
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::{FakeWmProgram, frame_types, version};

/// The frames a WM that joined and got its first cycle has been sent.
const JOINED: [u32; 3] = [
    HelloAck::FRAME_TYPE,
    SessionStart::FRAME_TYPE,
    ManageStart::FRAME_TYPE,
];

/// What a build that named a WM logs before the restart.
const BUILT: &str = "the config built; restarting the WM";

/// A headless compositor, the hub its log goes to, and a scratch folder
/// for the WMs' records.
struct Rig<'a> {
    headless: Headless,
    hub: &'a Hub,
    folder: tempfile::TempDir,
}

impl<'a> Rig<'a> {
    #[track_caller]
    fn new(hub: &'a Hub) -> Self {
        Self {
            headless: Headless::new(1).expect("start the headless compositor"),
            hub,
            folder: tempfile::tempdir().expect("a scratch folder"),
        }
    }

    /// A WM that records what it is sent in a file named `name`, and the
    /// file.
    fn wm(&self, name: &str) -> (WmCommand, PathBuf) {
        let record = self.folder.path().join(name);
        let program = FakeWmProgram::hello_recording(vec![version(1, 0)], &record);
        (program.command(), record)
    }

    /// Press and release mod+q, which must be the restart chord.
    #[track_caller]
    fn mod_q(&mut self) {
        assert_eq!(
            chord(&mut self.headless, &[LEFT_META], Q),
            Some(ReservedAction::RestartWm(BusyPolicy::Queue))
        );
    }

    /// Supervise a WM that records into `old`, rebuilt by the fake front
    /// door that `build` makes for the WM that records into `new`, and let
    /// the compositor run until the old WM joined.
    #[track_caller]
    fn start(&mut self, build: impl FnOnce(&WmCommand) -> FakeBuild) -> Started {
        let (old, old_record) = self.wm("old");
        let (new, new_record) = self.wm("new");
        let build = build(&new);
        self.headless.supervise_wm_rebuilt_by(old, build.program());
        self.joined(&old_record);
        Started {
            build,
            old: old_record,
            new: new_record,
        }
    }

    /// Let the compositor run until the WM recording into `record` has
    /// joined and got its first cycle.
    #[track_caller]
    fn joined(&mut self, record: &Path) {
        until_filled("the WM's first cycle", &mut None, |got| {
            self.headless.dispatch().expect("dispatch");
            if frame_types(&std::fs::read(record).unwrap_or_default()).starts_with(&JOINED) {
                *got = Some(());
            }
        });
    }

    /// Let the compositor run until the fake front door has run `runs`
    /// times.
    #[track_caller]
    fn ran(&mut self, build: &FakeBuild, runs: usize) {
        until_filled("the build's runs", &mut None, |got| {
            self.headless.dispatch().expect("dispatch");
            if build.runs().len() >= runs {
                *got = Some(());
            }
        });
    }

    /// The records logged so far with the message `message`.
    fn logged(&self, message: &str) -> Vec<Draft> {
        with_message(&self.hub.ring(), message)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Let the compositor run until `times` records with the message
    /// `message` were logged, and return the last.
    #[track_caller]
    fn until_logged(&mut self, message: &str, times: usize) -> Draft {
        until_filled(message, &mut None, |got| {
            self.headless.dispatch().expect("dispatch");
            let logged = self.logged(message);
            if logged.len() >= times {
                *got = logged.last().cloned();
            }
        })
    }
}

/// A started rig's fake front door and the records of its two WMs.
struct Started {
    build: FakeBuild,
    /// The record of the WM that runs first.
    old: PathBuf,
    /// The record of the WM that the build names.
    new: PathBuf,
}

/// How many WMs that record into `record` were sent a session start.
#[track_caller]
fn starts(record: &Path) -> usize {
    frame_types(&std::fs::read(record).unwrap_or_default())
        .into_iter()
        .filter(|frame| *frame == SessionStart::FRAME_TYPE)
        .count()
}

/// The codes of the diagnostics logged so far, oldest first.
fn diagnostic_codes(rig: &Rig<'_>) -> Vec<String> {
    rig.logged("a diagnostic")
        .iter()
        .filter_map(|draft| text(draft, "code").map(str::to_owned))
        .collect()
}

#[test]
fn waits_mod_q_rebuilds_the_config_and_restarts_the_wm_that_built() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        let started = rig.start(FakeBuild::built);
        assert_eq!(started.build.runs(), Vec::<String>::new());

        rig.mod_q();
        rig.joined(&started.new);
        assert_eq!(started.build.runs(), ["build --json"]);
        assert_eq!(rig.logged(BUILT).len(), 1);
        let step = rig.until_logged("the config's build", 1);
        assert_eq!(
            (step.level, text(&step, "said")),
            (Level::Info, Some("building the config"))
        );
        assert_eq!(starts(&started.old), 1);
    });
}

#[test]
fn waits_a_failed_build_keeps_the_old_wm_and_logs_why() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        let started = rig.start(|_| FakeBuild::failed());

        rig.mod_q();
        let failed = rig.until_logged("the config's build failed; the WM keeps running", 1);
        assert_eq!(failed.level, Level::Warn);
        assert_eq!(text(&failed, "said"), Some("the build failed"));
        assert_eq!(text(&failed, "log"), Some("/build.log"));
        assert_eq!(text(&failed, "failure"), Some("step-failed"));
        // The log does not exist: the record says why it has no output.
        assert_eq!(text(&failed, "output"), None);
        assert!(
            text(&failed, "unread").is_some(),
            "the record says the log could not be read"
        );
        assert_eq!(diagnostic_codes(&rig), ["WMONAD-0008"]);
        let step = rig.until_logged("the config's build", 1);
        assert_eq!(
            (step.level, text(&step, "said")),
            (Level::Warn, Some("wmonad.hs: parse error"))
        );
        // The old WM was never ended, and no other WM started.
        assert_eq!(rig.logged("ending the WM for its restart").len(), 0);
        assert_eq!(rig.logged(BUILT).len(), 0);
        assert_eq!(starts(&started.old), 1);
        assert!(!started.new.exists(), "no new WM started");
        assert_eq!(started.build.runs(), ["build --json"]);
    });
}

/// A diagnostic of the WM's load, of `code`, at line `line` of wmonad.hs.
fn load_error(code: Code, line: u32) -> Diagnostic {
    Diagnostic {
        code,
        severity: Severity::Error,
        what: "The key of the binding at wmonad.hs:3 is not a key.".to_owned(),
        next: "Write the key as the message says, then rebuild the config.".to_owned(),
        location: Some(LogLocation {
            file: "wmonad.hs".to_owned(),
            line,
        }),
        subject: Some(format!("the binding at line {line}")),
        output: None,
    }
}

#[test]
fn waits_a_failed_check_raises_each_diagnostic_it_lists_and_keeps_the_old_wm() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        let listed = [
            load_error(Code::KeyNotAKey, 3),
            load_error(Code::KeyBoundTwice, 4),
        ];
        let started = rig.start(|_| FakeBuild::check_failed(&listed));

        rig.mod_q();
        let failed = rig.until_logged("the new WM's config fails to load; the WM keeps running", 1);
        assert_eq!(failed.level, Level::Warn);
        assert_eq!(text(&failed, "failure"), Some("check-found-errors"));
        assert_eq!(field(&failed, "diagnostics"), Some(&Value::Uint(2)));
        // One diagnostic for each the check listed, in its order, and no
        // diagnostic of the compositor's own.
        assert_eq!(diagnostic_codes(&rig), ["WMONAD-0015", "WMONAD-0017"]);
        assert_eq!(
            rig.logged("the config's build failed; the WM keeps running")
                .len(),
            0
        );
        assert_eq!(rig.logged("ending the WM for its restart").len(), 0);
        assert_eq!(starts(&started.old), 1);
        assert!(!started.new.exists(), "no new WM started");
    });
}

#[test]
fn waits_a_failed_check_whose_diagnostics_do_not_read_raises_the_compositors_own() {
    for listed in [vec!["zz".to_owned()], vec!["a0".to_owned()], Vec::new()] {
        capturing("info", |hub| {
            let mut rig = Rig::new(hub);
            let started = rig.start(|_| FakeBuild::check_failed_listing(&listed));

            rig.mod_q();
            let failed = rig.until_logged("the config's build failed; the WM keeps running", 1);
            assert_eq!(text(&failed, "failure"), Some("check-found-errors"));
            assert_eq!(
                text(&failed, "unreadable").is_some(),
                !listed.is_empty(),
                "the record says why a listed diagnostic does not read: {listed:?}"
            );
            assert_eq!(diagnostic_codes(&rig), ["WMONAD-0020"]);
            // It says the check found errors it could not read, and where
            // to see them.
            let raised = rig.until_logged("a diagnostic", 1);
            assert_contains!(
                "what the diagnostic says",
                "found errors, but the compositor could not read them",
                text(&raised, "what").unwrap_or_default()
            );
            assert_contains!(
                "the diagnostic's next step",
                "Run wmonad build in a terminal to see each error",
                text(&raised, "next").unwrap_or_default()
            );
            assert_eq!(starts(&started.old), 1);
        });
    }
}

/// The codes of the diagnostics raised, and the last one's text and next
/// step, once mod+q built with a front door that says the new WM's check
/// failed as `failure`, and the old WM kept running.
#[track_caller]
fn raised_for_failed_check(rig: &mut Rig<'_>, failure: &str) -> (Vec<String>, String, String) {
    let started = rig.start(|_| {
        FakeBuild::answering(
            &[json!({"result": "failed", "failure": failure, "message": "the check of the new WM", "log": "/build.log"})],
            Gate::Open,
        )
    });
    rig.mod_q();
    let failed = rig.until_logged("the config's build failed; the WM keeps running", 1);
    assert_eq!(text(&failed, "failure"), Some(failure));
    let raised = rig.until_logged("a diagnostic", 1);
    assert_eq!(starts(&started.old), 1);
    (
        diagnostic_codes(rig),
        text(&raised, "what").unwrap_or_default().to_owned(),
        text(&raised, "next").unwrap_or_default().to_owned(),
    )
}

#[test]
fn waits_a_check_that_did_not_finish_in_time_has_a_code_of_its_own() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        let (codes, what, step) = raised_for_failed_check(&mut rig, "check-timed-out");
        assert_eq!(codes, ["WMONAD-0022"]);
        assert_contains!("what the diagnostic says", "did not finish in time", &what);
        for fragment in [
            "a config value that never ends",
            "a main that waits before it calls wmonad",
        ] {
            assert_contains!("the diagnostic's next step", fragment, &step);
        }
    });
}

#[test]
fn waits_a_check_that_gave_no_report_or_one_that_does_not_read_says_which() {
    // What the compositor's diagnostic must say of each, and must not.
    for (failure, says, next, never) in [
        (
            "check-unreadable",
            "wrote a report that wmonad could not read",
            "the same wmonad version",
            "Run wmonad build",
        ),
        (
            "check-gave-no-report",
            "ended without a report",
            "Run wmonad build in a terminal to see how the check ends",
            "report",
        ),
    ] {
        capturing("info", |hub| {
            let mut rig = Rig::new(hub);
            let (codes, what, step) = raised_for_failed_check(&mut rig, failure);
            assert_eq!(codes, ["WMONAD-0020"]);
            assert_contains!("what the diagnostic says", says, &what);
            assert_contains!("the diagnostic's next step", next, &step);
            // A check that gave no report gets no next step that points at one.
            assert_not_contains!(
                "the next step before the log's path",
                never,
                step.split(" The build's whole output")
                    .next()
                    .unwrap_or_default()
            );
        });
    }
}

#[test]
fn waits_a_build_with_no_result_keeps_the_old_wm() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        let started = rig.start(|_| FakeBuild::no_result());

        rig.mod_q();
        let ended = rig.until_logged(
            "the config's build ended without a result; the WM keeps running",
            1,
        );
        assert_eq!(ended.level, Level::Warn);
        let printed = rig.until_logged("the config's build printed", 1);
        assert_eq!(text(&printed, "line"), Some("\"not an object\""));
        assert_eq!(rig.logged("ending the WM for its restart").len(), 0);
        assert!(!started.new.exists(), "no new WM started");
        assert_eq!(diagnostic_codes(&rig), ["WMONAD-0012"]);
    });
}

#[test]
fn waits_a_failed_builds_record_carries_the_diagnostics_excerpt_and_the_kept_logs_path() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        // Past the ring's cut, with newlines, quotes and text that is not ASCII.
        let output = format!(
            "wmonad.hs:2:1: error: [GHC-58481]\n    parse error on input \u{2018}\"\u{2019}\n{}",
            "  \u{2022} \"more\" \u{00e9}\n".repeat(100)
        );
        let started = rig.start(|_| FakeBuild::failed_with_output("the build failed", &output));

        rig.mod_q();
        let failed = rig.until_logged("the config's build failed; the WM keeps running", 1);
        // The excerpt, as the diagnostic lists it: the whole output is in the
        // kept log the record names.
        let (excerpt, _) = build_excerpt(&output);
        assert!(excerpt.len() < output.len(), "the excerpt is cut");
        assert_eq!(text(&failed, "output"), Some(excerpt.as_str()));
        assert_eq!(text(&failed, "unread"), None);
        let log = started.build.log().expect("the fake's build log");
        assert_eq!(text(&failed, "log"), log.to_str());
        assert_eq!(diagnostic_codes(&rig), ["WMONAD-0008"]);
        assert_eq!(starts(&started.old), 1);
    });
}

#[test]
fn waits_with_no_config_mod_q_starts_the_stock_wm_the_build_names() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        // The build names the second WM as the stock one.
        let started = rig.start(FakeBuild::no_config);

        rig.mod_q();
        rig.joined(&started.new);
        let notice = rig.until_logged("there is no config to build; restarting the stock WM", 1);
        assert_eq!(
            (notice.level, text(&notice, "said")),
            (Level::Info, Some("no config to build"))
        );
    });
}

#[test]
fn waits_with_no_front_door_mod_q_starts_the_same_wm_again() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        let records = rig.folder.path().join("by-pid");
        std::fs::create_dir_all(&records).expect("a folder for the records");
        let program = FakeWmProgram::hello_recording_each(vec![version(1, 0)], &records);
        rig.headless.supervise_wm(program.command());
        let started = |count: usize| -> Vec<PathBuf> {
            let files: Vec<PathBuf> = std::fs::read_dir(&records)
                .expect("read the records")
                .map(|entry| entry.expect("a record").path())
                .collect();
            assert!(
                files.len() <= count,
                "more WMs started than {count}: {files:?}"
            );
            files
        };
        let first = until_filled("the first WM's record", &mut None, |got| {
            rig.headless.dispatch().expect("dispatch");
            *got = started(1).pop();
        });
        rig.joined(&first);

        rig.mod_q();
        // A second WM, with a pid of its own, joins; the first was ended.
        let second = until_filled("the second WM's record", &mut None, |got| {
            rig.headless.dispatch().expect("dispatch");
            *got = started(2).into_iter().find(|record| *record != first);
        });
        rig.joined(&second);
        rig.until_logged("the WM exited for its restart", 1);
    });
}

#[test]
fn waits_mod_q_during_a_build_queues_one_more_build_after_it() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        let started = rig.start(|wm: &WmCommand| FakeBuild::built_behind(wm, Gate::Shut));
        let build = &started.build;

        rig.mod_q();
        rig.ran(build, 1);
        // Twice more while it runs: one more build, not two.
        rig.mod_q();
        rig.mod_q();
        assert_eq!(
            rig.logged("a build of the config runs; one more follows it")
                .len(),
            2
        );
        build.open_gate();
        rig.until_logged(BUILT, 1);
        rig.ran(build, 2);
        build.open_gate();
        rig.until_logged(BUILT, 2);
        rig.joined(&started.new);
        assert_eq!(build.runs(), ["build --json", "build --json"]);
    });
}

/// A restart with `busy` while a build runs at `gate`, through a chord
/// that a config binds, alt+r. The rig and what it started, for the test
/// to read.
#[track_caller]
fn while_building(hub: &Hub, busy: BusyPolicy, gate: Gate) -> (Rig<'_>, Started) {
    let mut rig = Rig::new(hub);
    rig.headless.set_reserved_chords(ReservedChords::new(vec![
        (
            Chord {
                mods: Mods {
                    logo: true,
                    ..Mods::default()
                },
                key: Keysym::q,
            },
            ReservedAction::RestartWm(BusyPolicy::Queue),
        ),
        (
            Chord {
                mods: Mods {
                    alt: true,
                    ..Mods::default()
                },
                key: Keysym::r,
            },
            ReservedAction::RestartWm(busy),
        ),
    ]));
    let started = rig.start(|wm: &WmCommand| FakeBuild::built_behind(wm, gate));
    rig.mod_q();
    rig.ran(&started.build, 1);
    assert_eq!(
        chord(&mut rig.headless, &[LEFT_ALT], R),
        Some(ReservedAction::RestartWm(busy))
    );
    (rig, started)
}

#[test]
fn waits_abort_ends_the_running_build_and_builds_again() {
    capturing("info", |hub| {
        let (mut rig, started) = while_building(hub, BusyPolicy::Abort, Gate::Shut);
        // The first build ends at its gate, unanswered, and counts for
        // nothing; the second waits there.
        rig.until_logged("the aborted build of the config ended", 1);
        rig.ran(&started.build, 2);
        assert_eq!(rig.logged(BUILT).len(), 0);
        started.build.open_gate();
        rig.until_logged(BUILT, 1);
        rig.joined(&started.new);
        assert_eq!(started.build.runs(), ["build --json", "build --json"]);
    });
}

#[test]
fn waits_ignore_lets_the_running_build_go_on_alone() {
    capturing("info", |hub| {
        let (mut rig, started) = while_building(hub, BusyPolicy::Ignore, Gate::Shut);
        assert_eq!(
            rig.logged("a build of the config runs; this restart is ignored")
                .len(),
            1
        );
        started.build.open_gate();
        rig.until_logged(BUILT, 1);
        rig.joined(&started.new);
        assert_eq!(started.build.runs(), ["build --json"]);
        assert_eq!(
            rig.logged("building the config again, as a restart asked during the last build")
                .len(),
            0
        );
    });
}

#[test]
fn waits_abort_kills_a_build_that_ignores_sigterm_once_its_grace_passes() {
    capturing("info", |hub| {
        let (mut rig, started) = while_building(hub, BusyPolicy::Abort, Gate::ShutIgnoringTerm);
        // SIGTERM leaves it at its gate; SIGKILL ends it.
        rig.until_logged("the aborted build of the config ended", 1);
        rig.ran(&started.build, 2);
        started.build.open_gate();
        rig.until_logged(BUILT, 1);
        rig.joined(&started.new);
    });
}

#[test]
fn waits_a_front_door_that_cannot_start_keeps_the_old_wm() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        let (old, old_record) = rig.wm("old");
        let missing = rig.folder.path().join("no-such-front-door");
        rig.headless.supervise_wm_rebuilt_by(old, missing);
        rig.joined(&old_record);

        rig.mod_q();
        let refused = rig.until_logged(
            "the config's build could not start; the WM keeps running",
            1,
        );
        assert_eq!(refused.level, Level::Warn);
        assert_eq!(rig.logged("ending the WM for its restart").len(), 0);
        assert_eq!(starts(&old_record), 1);
        assert_eq!(diagnostic_codes(&rig), ["WMONAD-0013"]);
    });
}

/// A build whose one line is `result`, which the compositor must refuse:
/// mod+q logs `refusal` as a warning, and the old WM goes on.
#[track_caller]
fn refused_keeps_the_old_wm(hub: &Hub, result: &serde_json::Value, refusal: &str) {
    let mut rig = Rig::new(hub);
    let started = rig.start(|_| FakeBuild::answering(std::slice::from_ref(result), Gate::Open));

    rig.mod_q();
    let refused = rig.until_logged(refusal, 1);
    assert_eq!(refused.level, Level::Warn);
    assert_eq!(rig.logged("ending the WM for its restart").len(), 0);
    assert_eq!(starts(&started.old), 1);
}

#[test]
fn waits_a_queued_build_that_cannot_start_raises_its_diagnostic() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        let started = rig.start(|wm: &WmCommand| FakeBuild::built_behind(wm, Gate::Shut));
        rig.mod_q();
        rig.ran(&started.build, 1);
        rig.mod_q();
        // The front door goes while its first build runs.
        std::fs::remove_file(started.build.program()).expect("remove the front door");
        started.build.open_gate();
        rig.until_logged(
            "the config's build could not start; the WM keeps running",
            1,
        );
        assert_eq!(diagnostic_codes(&rig), ["WMONAD-0013"]);
    });
}

#[test]
fn waits_a_build_that_names_no_wm_keeps_the_old_wm() {
    capturing("info", |hub| {
        refused_keeps_the_old_wm(
            hub,
            &json!({"result": "built", "wm": []}),
            "the config's build named no WM; the WM keeps running",
        );
    });
}

#[test]
fn waits_a_build_that_runs_when_the_session_ends_is_killed_and_reaped() {
    capturing("info", |hub| {
        let mut rig = Rig::new(hub);
        let started =
            rig.start(|wm: &WmCommand| FakeBuild::built_behind(wm, Gate::ShutIgnoringTerm));
        rig.mod_q();
        rig.ran(&started.build, 1);
        let [pid] = started.build.pids()[..] else {
            panic!("one run of the build, with its pid");
        };
        let alive = Path::new("/proc").join(pid.to_string());
        assert!(alive.exists(), "the build runs before the session ends");

        drop(rig);
        // Reaped, so gone from /proc, not a zombie.
        assert!(!alive.exists(), "the build is gone once the session ended");
        let killed = hub
            .ring()
            .iter()
            .filter(|record| {
                record.draft().message
                    == "the session ends during a build of the config; killing the build"
            })
            .count();
        assert_eq!(killed, 1, "the session's end killed the build");
    });
}

#[test]
fn waits_a_no_config_result_that_names_no_stock_wm_keeps_the_old_wm() {
    capturing("info", |hub| {
        refused_keeps_the_old_wm(
            hub,
            &json!({"result": "no-config", "message": "no config to build", "wm": []}),
            "there is no config to build, and the build named no stock WM; the WM keeps running",
        );
    });
}
