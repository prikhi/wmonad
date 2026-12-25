//! A fake front door for the compositor's rebuild on mod+q: a script that
//! answers `build --json` as `wmonad build --json` does, with lines the
//! test chose, and records each run.
//!
//! As [`FakeWmProgram`](crate::wm::FakeWmProgram) does, the script runs
//! under `setpriv --pdeathsig KILL`, so the kernel kills it when the
//! thread that started it ends, and it exits at once when its parent is no
//! longer this test process. Start it from the thread that outlives it:
//! the event loop's, as the compositor's rebuild does.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use tempfile::TempDir;
use wmonad_comp::wm::supervisor::WmCommand;

/// A fake front door in a folder of its own, which goes with it.
#[derive(Debug)]
pub struct FakeBuild {
    folder: TempDir,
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

    /// Says a step failed, then that the build failed, with its log.
    #[must_use]
    #[track_caller]
    pub fn failed() -> Self {
        Self::answering(
            &[
                json!({"event": "failure", "message": "wmonad.hs: parse error"}),
                json!({"result": "failed", "message": "the build failed", "log": "/build.log"}),
            ],
            Gate::Open,
        )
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
        let fake = Self { folder };
        let mut answer = String::new();
        for line in lines {
            answer.push_str(&line.to_string());
            answer.push('\n');
        }
        fs::write(fake.path("answer"), answer).expect("write the fake's answer");
        if gate != Gate::Open {
            let made = Command::new("mkfifo")
                .arg(fake.path("gate"))
                .status()
                .expect("run mkfifo");
            assert!(made.success(), "mkfifo failed: {made}");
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
        let program = fake.program();
        fs::write(&program, script).expect("write the fake front door");
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
            .expect("make the fake front door executable");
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
