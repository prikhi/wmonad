//! The real compositor binary, headless, started with the failed build's
//! result on `--build-failed`: the shipped path from the flag through
//! `Wiring` and `serve` to the diagnostic `wmonad msg errors` lists.
//! The in-process tests of `wmonad-comp` reach the same diagnostic
//! through `Headless::supervise_wm_with_failed_build`, which skips both.

use std::time::Duration;

use serde_json::{Value, json};
use test_assert::{assert_contains, assert_exactly, assert_ok, assert_some};
use wmonad_comp::diag::shown_path;
use wmonad_test_support::binary::{Binary, START_DEADLINE};
use wmonad_test_support::build::StartBuild;
use wmonad_test_support::clock::{Budget, RealDeadline};
use wmonad_test_support::control::Control;
use wmonad_test_support::process::readable;
use wmonad_test_support::wm::FakeWmProgram;
use wmonad_test_support::wm::modes::serve_as_wm;

/// The `errors` request, as `wmonad msg errors` sends it.
const ERRORS: &str = r#"{"request":"errors"}"#;

/// How long the failed build's diagnostic may take to appear, far above
/// a normal start. It and the start's wait come from one [`Budget`], so
/// they end below the harness's 30 s for a `waits_` test.
const DIAGNOSTIC_WAIT: Duration = Duration::from_secs(10);

/// How long a compositor whose wait failed may take to exit and say why,
/// before the test reads its stderr anyway.
const EXIT_WAIT: Duration = Duration::from_secs(5);

/// The role test's path, as libtest's `--exact` takes it.
const ROLE: &str = "role_the_start_wm";

/// The first error of the build log the failed result names.
const GHC_FIRST_ERROR: &str = "wmonad.hs:5:9: error: [GHC-88464]\n    Variable not in scope: tal\n    Suggested fix: Perhaps use \u{2018}tall\u{2019} (imported from WMonad)";

/// The WM, when the test starts this binary as one; else nothing. It
/// answers every cycle, so the compositor raises no diagnostic of its own.
#[test]
#[ignore = "the test's WM: the test starts this binary again to run it"]
fn role_the_start_wm() {
    let _played = serve_as_wm();
}

#[test]
fn waits_a_failed_build_flag_raises_its_diagnostic_in_the_binary() {
    let budget = Budget::start();
    let build = StartBuild::failed_with_output(
        "ghc --make wmonad.hs: failed with exit code 1 after 1s200ms.",
        &format!("{GHC_FIRST_ERROR}\n"),
    );
    let log = assert_some!(
        "the start build's log",
        build
            .log()
            .and_then(|path| path.to_str().map(str::to_owned))
    );
    let shown = shown_path(&log, std::env::var_os("HOME").as_deref());
    let scratch = assert_ok!("a folder for the WM's starts", tempfile::tempdir());
    let wm = FakeWmProgram::this_test(ROLE, &scratch.path().join("pids")).command_under_child();
    let mut compositor = Binary::spawn(env!("CARGO_BIN_EXE_wmonad-compositor"), |command| {
        command
            .args(["--headless", "1", "--build-failed"])
            .arg(build.line())
            .arg("--wm")
            .arg(&wm.program)
            .args(&wm.args);
    });
    let path = compositor.socket(budget.up_to(START_DEADLINE));
    let mut control = Control::connect(&path);
    let reply = errors_until_listed(&mut compositor, &mut control, &budget);
    let [entry] = assert_exactly!(
        "the diagnostics listed",
        reply["diagnostics"].as_array().cloned().unwrap_or_default()
    );
    assert_eq!(entry["code"], "WMONAD-0008");
    assert_eq!(entry["severity"], "error");
    assert_eq!(entry["count"], 1);
    assert_eq!(
        (&entry["file"], &entry["line"]),
        (&json!("wmonad.hs"), &json!(5))
    );
    let what = entry["what"].as_str().unwrap_or_default().to_owned();
    assert_contains!(
        "what the diagnostic says",
        "ghc --make wmonad.hs: failed with exit code 1 after 1s200ms.",
        &what
    );
    assert_contains!(
        "what the diagnostic says",
        "the last WM that built starts",
        &what
    );
    let next = entry["next"].as_str().unwrap_or_default().to_owned();
    assert_contains!(
        "the diagnostic's next step",
        &format!("The build's whole output is in {shown}."),
        &next
    );
    assert_contains!(
        "the diagnostic's next step",
        "then press super+q to build again.",
        &next
    );
    assert_contains!(
        "the excerpt of the kept log",
        GHC_FIRST_ERROR,
        entry["output"].as_str().unwrap_or_default()
    );
}

/// The `errors` reply, once a diagnostic is listed, asking until one is
/// within the diagnostic wait: the start build's log is read off the
/// event loop, so the first replies may still list none.
#[track_caller]
fn errors_until_listed(compositor: &mut Binary, control: &mut Control, budget: &Budget) -> Value {
    let deadline = RealDeadline::after(budget.up_to(DIAGNOSTIC_WAIT));
    loop {
        let reply = compositor.ask_waiting(
            control,
            ERRORS,
            budget.up_to(DIAGNOSTIC_WAIT),
            Budget::exit(EXIT_WAIT),
            String::new,
        );
        if reply["diagnostics"]
            .as_array()
            .is_some_and(|listed| !listed.is_empty())
        {
            return reply;
        }
        assert!(
            !deadline.passed(),
            "no diagnostic listed after {DIAGNOSTIC_WAIT:?}; last reply: {reply:?}; \
             its stderr:\n{}",
            compositor.stderr()
        );
        readable(control.stream(), Duration::from_millis(50));
    }
}
