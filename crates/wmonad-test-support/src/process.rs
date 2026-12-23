//! Child processes and waits on file descriptors.

use std::io;
use std::process::{Child, ExitStatus};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fd::AsFd;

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
