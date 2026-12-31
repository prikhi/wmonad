//! A virtual X server, Xvfb, for tests that open the nested compositor's
//! window: it draws in memory, so a test needs no display of its own.
//!
//! Xvfb picks a free display itself (`-displayfd`) and says its number
//! only once it accepts clients, so the start waits on that line, not on
//! time.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use wmonad_comp::log::{Draft, Level};

use crate::process::{Running, readable};

/// The screen Xvfb makes: a common laptop's size, in 24-bit color.
const SCREEN: &str = "1440x900x24";

/// The folder of the X servers' sockets.
const SOCKETS: &str = "/tmp/.X11-unix";

/// A running Xvfb, killed when this is dropped.
#[derive(Debug)]
pub struct Xvfb {
    /// The server, killed and reaped if the test ends first.
    _running: Running,
    /// Its display, such as `:99`, for `DISPLAY`.
    display: String,
    /// The file its stderr goes to.
    stderr_file: tempfile::NamedTempFile,
}

impl Xvfb {
    /// Start Xvfb, from `PATH`, and wait up to `wait` until it accepts
    /// clients.
    ///
    /// # Panics
    ///
    /// If it cannot start, or says no display within `wait`.
    #[must_use]
    #[track_caller]
    pub fn start(wait: Duration) -> Self {
        // Xvfb puts its socket in /tmp/.X11-unix, and an X server that is
        // not root makes no such folder: a build sandbox has none. Make it
        // as the X server would, open to every user and sticky.
        let sockets = std::path::Path::new(SOCKETS);
        if !sockets.is_dir() {
            std::fs::create_dir_all(sockets).expect("make the X sockets' folder");
            std::fs::set_permissions(
                sockets,
                std::os::unix::fs::PermissionsExt::from_mode(0o1777),
            )
            .expect("open the X sockets' folder");
        }
        let stderr_file = tempfile::NamedTempFile::new().expect("a file for Xvfb's stderr");
        let stderr = stderr_file.reopen().expect("Xvfb's stderr file");
        let child = Command::new("Xvfb")
            .args([
                "-displayfd",
                "1",
                "-screen",
                "0",
                SCREEN,
                "-nolisten",
                "tcp",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .expect("start Xvfb, which the dev shell and the test check provide");
        let mut running = Running::new(child);
        let stdout = running.take_stdout().expect("Xvfb's stdout");
        let deadline = Instant::now() + wait;
        assert!(
            readable(&stdout, deadline.saturating_duration_since(Instant::now())),
            "Xvfb named no display within {wait:?}"
        );
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("read Xvfb's display number");
        let number = line.trim();
        assert!(
            !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()),
            "Xvfb named no display: {line:?}"
        );
        Self {
            _running: running,
            display: format!(":{number}"),
            stderr_file,
        }
    }

    /// What Xvfb wrote to its stderr so far, for a failure's message.
    #[must_use]
    pub fn stderr(&self) -> String {
        std::fs::read_to_string(self.stderr_file.path()).unwrap_or_default()
    }

    /// Its display, such as `:99`, for a client's `DISPLAY`.
    #[must_use]
    pub fn display(&self) -> &str {
        &self.display
    }
}

/// Whether `draft` is winit's error for a clipboard selection that has
/// no owner.
///
/// winit logs one for each selection it asks about, and on Xvfb, with no
/// other client, no client owns one: a test of the compositor on Xvfb
/// ignores these, and its other errors still count.
#[must_use]
pub fn is_clipboard_error(draft: &Draft) -> bool {
    draft.level == Level::Error
        && draft.target.as_str() == "smithay.winit_x11.data_transfer"
        && draft.message.starts_with("Unable to request TARGETS for ")
}
