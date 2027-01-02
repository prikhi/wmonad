//! A fake front door for the compositor's rebuild on mod+q, and the real
//! one on folders of the test's own.
//!
//! The fake is a script that answers `build --json` as `wmonad build
//! --json` does, with lines the test chose, and records each run.
//!
//! As [`FakeWmProgram`](crate::wm::FakeWmProgram) does, the script runs
//! under `setpriv --pdeathsig KILL`, so the kernel kills it when the
//! thread that started it ends, and it exits at once when its parent is no
//! longer this test process. Start it from the thread that outlives it:
//! the event loop's, as the compositor's rebuild does.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use test_assert::bytes::hex;
use test_assert::{assert_matches, assert_ok, assert_some, hint};
use wmonad_comp::wm::supervisor::WmCommand;
use wmonad_proto::generated::diagnostics::Diagnostic;
use wmonad_proto::wire::Message as _;

use crate::fs::make_fifo;

/// A fake front door in a folder of its own, which goes with it.
#[derive(Debug)]
pub struct FakeBuild {
    folder: TempDir,
    /// The folder of the build log the fake's result names, if it wrote one.
    log: Option<TempDir>,
}

/// What a fake front door waits for before it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Nothing: it answers at once.
    Open,
    /// The test opening its gate ([`FakeBuild::open_gate`]) for each run.
    Shut,
    /// As [`Gate::Shut`], with SIGTERM ignored, so only SIGKILL ends it
    /// before the gate opens.
    ShutIgnoringTerm,
}

impl FakeBuild {
    /// Says a step went well, then that the WM `wm` built.
    #[must_use]
    #[track_caller]
    pub fn built(wm: &WmCommand) -> Self {
        Self::answering(
            &[
                json!({"event": "notice", "message": "building the config"}),
                json!({"result": "built", "wm": words(wm)}),
            ],
            Gate::Open,
        )
    }

    /// Says that the WM `wm` built, once `gate` lets it.
    #[must_use]
    #[track_caller]
    pub fn built_behind(wm: &WmCommand, gate: Gate) -> Self {
        Self::answering(&[json!({"result": "built", "wm": words(wm)})], gate)
    }

    /// Says a step failed, then that the build failed, with a log that
    /// does not exist.
    #[must_use]
    #[track_caller]
    pub fn failed() -> Self {
        Self::answering(
            &[
                json!({"event": "failure", "message": "wmonad.hs: parse error"}),
                json!({"result": "failed", "failure": "step-failed", "message": "the build failed", "log": "/build.log"}),
            ],
            Gate::Open,
        )
    }

    /// Says that a step failed with the message `message`, with a build
    /// log in the fake's folder that holds `output`.
    ///
    /// # Panics
    ///
    /// When its folder or its files cannot be made.
    #[must_use]
    #[track_caller]
    pub fn failed_with_output(message: &str, output: &str) -> Self {
        let (result, folder) = failed_result(message, Some(output));
        let mut fake = Self::answering(&[result], Gate::Open);
        fake.log = Some(folder);
        fake
    }

    /// Says that the new WM's check of its config failed, and lists
    /// `diagnostics`, each as its CBOR in hexadecimal on a line of its
    /// own, as the front door lists those of a check that found errors.
    ///
    /// # Panics
    ///
    /// When a diagnostic cannot be written.
    #[must_use]
    #[track_caller]
    pub fn check_failed(diagnostics: &[Diagnostic]) -> Self {
        let listed: Vec<String> = diagnostics
            .iter()
            .map(|diagnostic| hex(&diagnostic.to_bytes().expect("write the diagnostic")))
            .collect();
        Self::check_failed_listing(&listed)
    }

    /// Says that the new WM's check of its config failed, and lists
    /// `listed` as its diagnostics, as they are, a line each, with a
    /// result that counts as many.
    #[must_use]
    #[track_caller]
    pub fn check_failed_listing(listed: &[String]) -> Self {
        let mut lines = vec![json!({"event": "notice", "message": "checking the config's values"})];
        lines.extend(
            listed
                .iter()
                .map(|diagnostic| json!({"diagnostic": diagnostic})),
        );
        lines.push(json!({"result": "failed", "failure": "check-found-errors", "message": "the config fails to load", "log": "/build.log", "diagnostics": listed.len()}));
        Self::answering(&lines, Gate::Open)
    }

    /// The build log the fake's result names, if the fake wrote one.
    #[must_use]
    pub fn log(&self) -> Option<PathBuf> {
        self.log.as_ref().map(|folder| build_log_in(folder.path()))
    }

    /// Says there is no config, and that the stock WM is `stock`.
    #[must_use]
    #[track_caller]
    pub fn no_config(stock: &WmCommand) -> Self {
        Self::answering(
            &[json!({"result": "no-config", "message": "no config to build", "wm": words(stock)})],
            Gate::Open,
        )
    }

    /// Prints a line that is no JSON, then exits with no result.
    #[must_use]
    #[track_caller]
    pub fn no_result() -> Self {
        Self::answering(&[json!("not an object")], Gate::Open)
    }

    /// Prints `lines`, one JSON value each, once `gate` lets it.
    ///
    /// # Panics
    ///
    /// When its folder, its files or its gate cannot be made.
    #[must_use]
    #[track_caller]
    pub fn answering(lines: &[Value], gate: Gate) -> Self {
        let folder = tempfile::tempdir().expect("a folder for the fake front door");
        let fake = Self { folder, log: None };
        let mut answer = String::new();
        for line in lines {
            answer.push_str(&line.to_string());
            answer.push('\n');
        }
        fs::write(fake.path("answer"), answer).expect("write the fake's answer");
        if gate != Gate::Open {
            make_fifo(&fake.path("gate"), 0o666);
        }
        let wait = match gate {
            Gate::Open => "",
            Gate::Shut => "read _ <gate; ",
            Gate::ShutIgnoringTerm => "trap '' TERM; read _ <gate; ",
        };
        let body = format!(
            "[ \"$PPID\" = {pid} ] || exit 0; cd '{folder}' || exit 1; \
             echo $$ >>pids; echo \"$*\" >>runs; {wait}cat answer",
            pid = std::process::id(),
            folder = utf8(fake.folder.path()),
        );
        let script = format!(
            "#!/bin/sh\nexec setpriv --pdeathsig KILL -- /bin/sh -c '{}' fake-build \"$@\"\n",
            body.replace('\'', "'\\''")
        );
        write_script(&fake.program(), &script);
        fake
    }

    /// The fake front door, as the compositor's `--build` takes it.
    #[must_use]
    pub fn program(&self) -> PathBuf {
        self.path("wmonad")
    }

    /// The arguments of each run so far, the oldest first, as one line
    /// each.
    #[must_use]
    pub fn runs(&self) -> Vec<String> {
        fs::read_to_string(self.path("runs"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The pid of each run so far, the oldest first.
    ///
    /// # Panics
    ///
    /// When a line of the fake's record is no pid.
    #[must_use]
    #[track_caller]
    pub fn pids(&self) -> Vec<i32> {
        fs::read_to_string(self.path("pids"))
            .unwrap_or_default()
            .lines()
            .map(|pid| pid.parse().expect("a pid"))
            .collect()
    }

    /// Let the run that waits at the gate answer. It blocks until a run
    /// reads the gate.
    ///
    /// # Panics
    ///
    /// When the fake has no gate, or the gate cannot be written.
    #[track_caller]
    pub fn open_gate(&self) {
        let mut gate: File = OpenOptions::new()
            .write(true)
            .open(self.path("gate"))
            .expect("open the fake's gate");
        gate.write_all(b"\n").expect("open the fake's gate");
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }
}

/// A failed build's result, as the front door hands it to the compositor
/// at the session's start. It owns the log's folder for the test's life,
/// as [`FakeBuild`] does.
#[derive(Debug)]
pub struct StartBuild {
    /// The result line, as JSON.
    line: String,
    /// The folder of the build log the result names, if it wrote one.
    log: Option<TempDir>,
    /// The folder of the check's report the result names, if it wrote
    /// one, kept for the test's life.
    _report: Option<TempDir>,
}

impl StartBuild {
    /// A step that failed with the message `message`, with a build log
    /// that holds `output`.
    ///
    /// # Panics
    ///
    /// When its folder or its log cannot be made.
    #[must_use]
    #[track_caller]
    pub fn failed_with_output(message: &str, output: &str) -> Self {
        let (result, folder) = failed_result(message, Some(output));
        Self {
            line: result.to_string(),
            log: Some(folder),
            _report: None,
        }
    }

    /// A build that failed before it could keep a log: the tool is not
    /// on `PATH`, so the result names no log.
    #[must_use]
    #[track_caller]
    pub fn failed_without_log() -> Self {
        let line = json!({
            "result": "failed",
            "failure": "tool-missing",
            "message": "ghc is not on PATH.",
        })
        .to_string();
        Self {
            line,
            log: None,
            _report: None,
        }
    }

    /// A step that failed, naming a build log that does not exist.
    ///
    /// # Panics
    ///
    /// When its folder cannot be made.
    #[must_use]
    #[track_caller]
    pub fn failed_with_missing_log() -> Self {
        let (result, folder) = failed_result("the build failed", None);
        Self {
            line: result.to_string(),
            log: Some(folder),
            _report: None,
        }
    }

    /// A new WM's check that found errors, from `lines`, what
    /// `wmonad build --json` printed for it: the diagnostic lines, then
    /// the result. The diagnostics go in a report, one line each as the
    /// check writes it, and the result names that report.
    ///
    /// # Panics
    ///
    /// When `lines` end in no result, or the report cannot be written.
    #[must_use]
    #[track_caller]
    pub fn check_found_errors(lines: &[Value]) -> Self {
        let (result, listed) = lines.split_last().expect("the lines end in a result");
        let folder = tempfile::tempdir().expect("a folder for the check's report");
        let report = folder.path().join("check-report");
        let mut written = String::new();
        for diagnostic in listed.iter().filter_map(|line| line["diagnostic"].as_str()) {
            written.push_str(diagnostic);
            written.push('\n');
        }
        fs::write(&report, written).expect("write the check's report");
        let mut result = result.clone();
        result["report"] = json!(utf8(&report));
        Self {
            line: result.to_string(),
            log: None,
            _report: Some(folder),
        }
    }

    /// The failed result line, as the compositor's `--build-failed`
    /// takes it.
    #[must_use]
    pub fn line(&self) -> &str {
        &self.line
    }

    /// The build log the result names, if it wrote one.
    #[must_use]
    pub fn log(&self) -> Option<PathBuf> {
        self.log.as_ref().map(|folder| build_log_in(folder.path()))
    }
}

/// A failed build's result, as JSON, and the folder of its log: with
/// `output`, a log in the folder holding it; with none, a log path in
/// the folder that nothing wrote. The caller keeps the folder for the
/// life of the result.
#[track_caller]
fn failed_result(message: &str, output: Option<&str>) -> (Value, TempDir) {
    let folder = tempfile::tempdir().expect("a folder for the failed build's log");
    let log = build_log_in(folder.path());
    if let Some(output) = output {
        fs::write(&log, output).expect("write the failed build's log");
    }
    (
        json!({
            "result": "failed",
            "failure": "step-failed",
            "message": message,
            "log": utf8(&log),
        }),
        folder,
    )
}

/// The failed build's log in `folder`.
fn build_log_in(folder: &Path) -> PathBuf {
    folder.join("build-error.log")
}

/// How long [`FrontDoor::build`] lets a build run: under nextest's 30 s
/// limit on a `waits_` test, so the test fails at its own deadline, with
/// what the build said.
pub const BUILD_WAIT: Duration = Duration::from_secs(20);

/// The real front door, `wmonad` on `PATH`, building the config in a
/// folder the test names into a home and a state folder of its own, which
/// go with it.
///
/// Its program is a script that becomes `wmonad` under `setpriv
/// --pdeathsig KILL`, as the fake does, with an environment of only its
/// folders and `PATH`, so nothing else of the machine's reaches the build.
/// `PATH` must also hold the GHC that the front door builds with, as the
/// flake's `wmonad-trial` does.
#[derive(Debug)]
pub struct FrontDoor {
    folder: TempDir,
}

impl FrontDoor {
    /// The front door that builds the config in `config`.
    ///
    /// # Panics
    ///
    /// When its folder or its script cannot be made.
    #[must_use]
    #[track_caller]
    pub fn building(config: &Path) -> Self {
        let folder = tempfile::tempdir().expect("a folder for the front door");
        let front_door = Self { folder };
        // A GHC environment file of the machine's would hide the library
        // from the front door's GHC, as `just nested` says.
        let script = format!(
            "#!/bin/sh\nexec setpriv --pdeathsig KILL -- env -i PATH=\"$PATH\" \
             HOME='{home}' XDG_STATE_HOME='{state}' WMONAD_CONFIG_DIR='{config}' \
             GHC_ENVIRONMENT=- TZ={tz} wmonad \"$@\"\n",
            tz = crate::process::TEST_TZ,
            home = utf8(&front_door.path("home")),
            state = utf8(&front_door.path("state")),
            config = utf8(config),
        );
        write_script(&front_door.program(), &script);
        front_door
    }

    /// The front door, as the compositor's `--build` takes it.
    #[must_use]
    pub fn program(&self) -> PathBuf {
        self.path("wmonad")
    }

    /// Build the config, as `wmonad build --json`, and return the WM that
    /// built. The build is ended after [`BUILD_WAIT`].
    ///
    /// # Panics
    ///
    /// When the front door cannot run or ran out of time, with what it
    /// said so far, or when its last line says no WM built.
    #[must_use]
    #[track_caller]
    pub fn build(&self) -> WmCommand {
        let output = Command::new("timeout")
            .arg(BUILD_WAIT.as_secs().to_string())
            .arg(self.program())
            .args(["build", "--json"])
            .output()
            .expect("run the front door");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let said = hint!("the last line of the front door's build, which").with(format_args!(
            "ended {} and said {stdout:?} and {:?}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
        let last = assert_some(&said, stdout.lines().last());
        let result: Value = assert_ok(&said, serde_json::from_str(last));
        let words = assert_matches!(
            hint: said,
            (result["result"].as_str(), result["wm"].as_array()),
            (Some("built"), Some(words)) => words
        );
        let text = hint!("a word of the WM that built");
        let mut words = words
            .iter()
            .map(|word| OsString::from(assert_some(&text, word.as_str())));
        WmCommand {
            program: assert_some(&hint!("the program of the WM that built"), words.next()),
            args: words.collect(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }
}

/// The program and the arguments of `command`, as the build's JSON names
/// a WM.
#[track_caller]
fn words(command: &WmCommand) -> Vec<String> {
    std::iter::once(&command.program)
        .chain(&command.args)
        .map(|word| word.to_str().expect("a UTF-8 word").to_owned())
        .collect()
}

#[track_caller]
fn utf8(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}

/// Write `script` to `path` as a program its owner and everyone may run.
///
/// # Panics
///
/// If the file cannot be written or made executable.
#[track_caller]
fn write_script(path: &Path, script: &str) {
    assert_ok!("the script's write", fs::write(path, script));
    assert_ok!(
        "the script's mode",
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
    );
}
