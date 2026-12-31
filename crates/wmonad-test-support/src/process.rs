//! Child processes and waits on file descriptors.

use std::ffi::OsStr;
use std::io;
use std::process::{Child, Command, ExitStatus, Output};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fd::AsFd;

/// The environment variables a command from [`cleared_command`] keeps.
///
/// It keeps each one the test's own process has: where a coverage build
/// writes its profile, so that the run counts, and where the time zone
/// files are.
pub const KEPT_VARIABLES: [&str; 2] = ["LLVM_PROFILE_FILE", "TZDIR"];

/// The time zone a command from [`cleared_command`] runs in.
///
/// It is UTC, as a POSIX rule, which needs no time zone files. A name
/// such as `UTC` would need them, and a build sandbox has none. A test that needs a named
/// zone sets `TZ` itself, and the Nix check of the tests then needs
/// `TZDIR` set to nixpkgs' `tzdata` (`nix/rust.nix`), which the command
/// keeps.
pub const TEST_TZ: &str = "UTC0";

/// A command that runs `program` with an empty environment, but for
/// [`KEPT_VARIABLES`] and `TZ` set to [`TEST_TZ`], so that nothing of the
/// machine's leaks into the run. The test sets what else the program
/// reads.
#[must_use]
pub fn cleared_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.env_clear().env("TZ", TEST_TZ);
    for name in KEPT_VARIABLES {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
}

/// What a finished command wrote on stdout, as text.
///
/// # Panics
///
/// Panics when the stdout is not UTF-8.
#[must_use]
#[track_caller]
pub fn stdout_text(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("the command's stdout is UTF-8")
}

/// What a finished command wrote on stderr, as text.
///
/// # Panics
///
/// Panics when the stderr is not UTF-8.
#[must_use]
#[track_caller]
pub fn stderr_text(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("the command's stderr is UTF-8")
}

/// A child process, killed and reaped if the test ends before it exits.
#[derive(Debug)]
pub struct Running(Option<Child>);

impl Running {
    /// Guard `child`.
    #[must_use]
    pub const fn new(child: Child) -> Self {
        Self(Some(child))
    }

    /// The exit status, if the child has exited.
    pub fn exited(&mut self) -> Option<ExitStatus> {
        self.0
            .as_mut()
            .and_then(|child| child.try_wait().ok().flatten())
    }

    /// The exit status once the child exits, waiting up to `wait` for it;
    /// none while it still runs then.
    pub fn exited_within(&mut self, wait: Duration) -> Option<ExitStatus> {
        if let Some(status) = self.exited() {
            return Some(status);
        }
        let pid = self
            .0
            .as_ref()
            .and_then(|child| i32::try_from(child.id()).ok())
            .and_then(rustix::process::Pid::from_raw)?;
        // The process's file descriptor turns readable when it exits.
        if let Ok(fd) = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()) {
            readable(&fd, wait);
        }
        self.exited()
    }

    /// Send `signal` to the child.
    ///
    /// # Errors
    ///
    /// If the child was already waited for, or sending the signal fails.
    pub fn signal(&mut self, signal: rustix::process::Signal) -> io::Result<()> {
        let Some(child) = self.0.as_ref() else {
            return Err(io::Error::other("already waited for"));
        };
        let pid = i32::try_from(child.id()).map_err(io::Error::other)?;
        let pid = rustix::process::Pid::from_raw(pid)
            .ok_or_else(|| io::Error::other("the child has no pid"))?;
        rustix::process::kill_process(pid, signal).map_err(io::Error::from)
    }

    /// The child's stdout, if it was piped and not taken already.
    pub fn take_stdout(&mut self) -> Option<std::process::ChildStdout> {
        self.0.as_mut().and_then(|child| child.stdout.take())
    }

    /// Wait for the child to exit.
    ///
    /// # Errors
    ///
    /// If the wait fails, or the child was already waited for.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.0.take().map_or_else(
            || Err(io::Error::other("already waited for")),
            |mut child| child.wait(),
        )
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            // The test is already failing, so a failed cleanup adds nothing.
            child.kill().ok();
            child.wait().ok();
        }
    }
}

/// The hexadecimal mask on the line `name` of `status`, the text of a
/// `/proc/<pid>/status` file, such as `SigIgn`. Signal `N` is bit
/// `N - 1`. None when the line is missing or its value is not
/// hexadecimal.
#[must_use]
pub fn status_mask(status: &str, name: &str) -> Option<u64> {
    status.lines().find_map(|line| {
        u64::from_str_radix(line.strip_prefix(name)?.strip_prefix(':')?.trim(), 16).ok()
    })
}

/// Wait up to `wait` for `fd` to be ready, and say whether it is: it has
/// something to read, its peer hung up, or it has an error, which the next
/// read reports.
///
/// # Panics
///
/// If the poll fails.
#[track_caller]
pub fn readable(fd: &impl AsFd, wait: Duration) -> bool {
    let timeout = Timespec {
        tv_sec: i64::try_from(wait.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(wait.subsec_nanos()),
    };
    let mut fds = [PollFd::new(fd, PollFlags::IN)];
    poll(&mut fds, Some(&timeout)).expect("poll the descriptor");
    !fds[0].revents().is_empty()
}
