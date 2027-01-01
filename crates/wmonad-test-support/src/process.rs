//! Child processes and waits on file descriptors.

use std::ffi::OsStr;
use std::io::{self, ErrorKind};
use std::process::{Child, Command, ExitStatus, Output};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fd::AsFd;
use rustix::process::{Pid, Signal};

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
            .and_then(Pid::from_raw)?;
        // The process's file descriptor turns readable when it exits.
        if let Ok(fd) = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()) {
            readable(&fd, wait);
        }
        self.exited()
    }

    /// Wait up to `wait` for the child to exit and return what it wrote
    /// on stdout and stderr. Its pipes are read only once it exits, so
    /// it suits a child that writes less than a pipe holds (pipe(7):
    /// 65536 bytes by default): a longer write blocks it until the
    /// deadline. A descendant still holding the child's stdout or
    /// stderr keeps the wait open past the deadline: `kill` reaches
    /// only the direct child, and the pipes are read to their end.
    ///
    /// # Panics
    ///
    /// When the child was already waited for, when the child is still
    /// running at the deadline, after ending it and naming what it
    /// wrote, or when the wait cannot be made.
    #[track_caller]
    pub fn output_within(&mut self, wait: Duration) -> Output {
        assert!(self.0.is_some(), "the child was already waited for");
        if self.exited_within(wait).is_some() {
            let child = self.0.take().expect("the child that exited");
            return child.wait_with_output().expect("wait for the child");
        }
        // `exited_within` says none only while the child still runs.
        let mut child = self.0.take().expect("the child still running");
        child.kill().ok();
        let output = child.wait_with_output().expect("wait for the ended child");
        panic!(
            "the child did not exit within {wait:?}; its stdout: {:?}, its stderr: {:?}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }

    /// Send `signal` to the child.
    ///
    /// # Errors
    ///
    /// If the child was already waited for, or sending the signal fails.
    pub fn signal(&mut self, signal: Signal) -> io::Result<()> {
        let pid = self.pid()?;
        rustix::process::kill_process(pid, signal).map_err(io::Error::from)
    }

    /// Send `signal` to the child, and wait up to `wait` until the
    /// child's main thread has run the signal's handler and sleeps
    /// again, or the child has exited. The result says which: true
    /// when the child has exited, false when the handler returned
    /// and the main thread sleeps again. This holds only for a child
    /// whose main thread sleeps outside the event loop, as a hung
    /// start does. A running session's main thread sleeps in epoll
    /// inside its loop, so the wait does not hold there: a second
    /// send can merge into the first or find the process gone.
    ///
    /// The kernel gives a signal sent to a process to its main thread
    /// when that thread can take it, as a sleeping thread can. While
    /// the first of two sends of one signal is pending, the second
    /// merges into it. While its handler runs, another thread can take
    /// the second. For a child whose main thread sleeps outside the
    /// event loop, a wait between the two sends prevents both.
    ///
    /// A read of the child's status can find the signal clear just
    /// before the kernel blocks it for the handler. So the wait ends
    /// only at a later read that finds it clear with the main thread
    /// asleep, which it is only once the handler has returned.
    ///
    /// # Errors
    ///
    /// If sending the signal fails, the status has no state or mask, or
    /// the deadline passes, with the last status read.
    pub fn signal_handled(&mut self, signal: Signal, wait: Duration) -> io::Result<bool> {
        let path = format!("/proc/{}/status", self.pid()?.as_raw_nonzero());
        self.signal(signal)?;
        let deadline = crate::clock::RealDeadline::after(wait);
        let mut cleared = false;
        let mut last_status = String::new();
        loop {
            let read = match std::fs::read_to_string(&path) {
                Ok(status) => {
                    let read = signal_read(&status, signal.as_raw()).ok_or_else(|| {
                        io::Error::new(
                            ErrorKind::InvalidData,
                            format!("no state or mask in {status:?}"),
                        )
                    })?;
                    last_status = status;
                    read
                }
                // A child that the test reaped has no status at all.
                Err(_) => SignalRead {
                    clear: false,
                    asleep: false,
                    gone: true,
                },
            };
            if read.gone {
                return Ok(true);
            }
            if cleared && read.clear && read.asleep {
                return Ok(false);
            }
            cleared |= read.clear;
            if deadline.passed() {
                return Err(io::Error::new(
                    ErrorKind::TimedOut,
                    format!(
                        "the handler had not run after {wait:?}; the last status: {last_status:?}"
                    ),
                ));
            }
            std::thread::yield_now();
        }
    }

    /// The child's pid.
    ///
    /// # Errors
    ///
    /// If the child was already waited for.
    fn pid(&self) -> io::Result<Pid> {
        let Some(child) = self.0.as_ref() else {
            return Err(io::Error::other("already waited for"));
        };
        let pid = i32::try_from(child.id()).map_err(io::Error::other)?;
        Pid::from_raw(pid).ok_or_else(|| io::Error::other("the child has no pid"))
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

/// What one read of a `/proc/<pid>/status` file says about one signal
/// and the process's main thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalRead {
    /// The signal is neither pending, for the main thread or for the
    /// process, nor blocked by the main thread, as it is while the main
    /// thread runs its handler.
    pub clear: bool,
    /// The main thread sleeps: its state is `S`.
    pub asleep: bool,
    /// The process has exited: its state is `Z` or `X`.
    pub gone: bool,
}

/// What `status`, the text of a `/proc/<pid>/status` file, says about
/// `signal`. None when the state or a mask is missing.
#[must_use]
pub fn signal_read(status: &str, signal: i32) -> Option<SignalRead> {
    let state = status
        .lines()
        .find_map(|line| line.strip_prefix("State:"))?
        .trim_start()
        .chars()
        .next()?;
    let bit = u32::try_from(signal - 1)
        .ok()
        .and_then(|shift| 1_u64.checked_shl(shift))?;
    let held = ["SigPnd", "ShdPnd", "SigBlk"]
        .into_iter()
        .map(|name| status_mask(status, name))
        .collect::<Option<Vec<u64>>>()?
        .into_iter()
        .any(|mask| mask & bit != 0);
    Some(SignalRead {
        clear: !held,
        asleep: state == 'S',
        gone: matches!(state, 'Z' | 'X'),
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
    let timeout = timespec(wait);
    let mut fds = [PollFd::new(fd, PollFlags::IN)];
    poll(&mut fds, Some(&timeout)).expect("poll the descriptor");
    !fds[0].revents().is_empty()
}

/// `wait` as the timeout [`readable`] polls with: all of it, its
/// nanoseconds included. A wait past the timeout's seconds is cut to them.
#[must_use]
pub fn timespec(wait: Duration) -> Timespec {
    Timespec {
        tv_sec: i64::try_from(wait.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(wait.subsec_nanos()),
    }
}

/// The number of `ppoll`, the system call that [`readable`] waits in, as
/// the kernel's `/proc` names it.
#[cfg(target_arch = "x86_64")]
const PPOLL: u32 = 271;
/// The number of `ppoll`, the system call that [`readable`] waits in, as
/// the kernel's `/proc` names it.
#[cfg(target_arch = "aarch64")]
const PPOLL: u32 = 73;

/// The thread that calls this, as [`polling`] takes it.
#[must_use]
pub fn this_thread() -> Pid {
    rustix::thread::gettid()
}

/// The number of the system call that `thread`, of this process, is
/// blocked in now; none while it runs, or waits outside a system call.
///
/// # Panics
///
/// When the kernel does not say what the thread is doing.
#[must_use]
#[track_caller]
pub fn blocked_in(thread: Pid) -> Option<u32> {
    let path = format!("/proc/self/task/{}/syscall", thread.as_raw_pid());
    let call = std::fs::read_to_string(&path).expect("the thread's system call, from /proc");
    // A number while it is blocked in a system call, else -1 or `running`.
    call.split_whitespace().next()?.parse().ok()
}

/// Whether `thread`, of this process, is blocked in the wait of
/// [`readable`] now: a test can then make something happen only once that
/// wait has begun.
///
/// # Panics
///
/// When the kernel does not say what the thread is doing.
#[must_use]
#[track_caller]
pub fn polling(thread: Pid) -> bool {
    blocked_in(thread) == Some(PPOLL)
}
