//! The WM child: the compositor starts it with its socket as stdin.
//!
//! [`Wm::spawn`] is how the compositor's supervisor starts the WM. Nothing
//! else in the compositor starts one.
//!
//! The compositor makes a socket pair and hands the WM its end as file
//! descriptor 0, through std's safe `Stdio` API. No code of ours runs in
//! the child between `fork` and `exec`. The compositor's end is
//! close-on-exec, so no other child holds it, and the WM sees end of file
//! once the compositor closes it or exits.
//! `docs/adr/0019-wm-socket-on-stdin-without-a-death-signal.md` records the
//! decision.

pub mod cycle;
pub mod exchange;
pub mod hello;
pub(crate) mod link;
pub mod log;
pub mod session;
pub mod start;
pub mod supervisor;
pub mod tap;

use std::ffi::OsStr;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};

use tracing::info;

/// A WM process that the compositor started, and the compositor's end of
/// its socket.
#[derive(Debug)]
pub struct Wm {
    child: Child,
    socket: UnixStream,
}

impl Wm {
    /// Start `program` with `args` as the WM, with its end of a fresh
    /// socket pair as its stdin. Its stdout and stderr are the
    /// compositor's.
    ///
    /// # Errors
    ///
    /// [`WmSpawnError::Pair`] when the socket pair cannot be made, and
    /// [`WmSpawnError::Spawn`] when the program cannot start.
    pub fn spawn<I, S>(program: impl AsRef<OsStr>, args: I) -> Result<Self, WmSpawnError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        // Std makes both ends close-on-exec. `Stdio` moves the WM's end
        // onto fd 0 in the child, which clears the flag there only.
        let (ours, theirs) = UnixStream::pair().map_err(WmSpawnError::Pair)?;
        let program = program.as_ref();
        // The `Command` owns the WM's end and closes it when it drops at
        // the end of this call, so the compositor sees end of file when
        // the WM exits.
        let child = Command::new(program)
            .args(args)
            .stdin(Stdio::from(OwnedFd::from(theirs)))
            .spawn()
            .map_err(WmSpawnError::Spawn)?;
        info!(pid = child.id(), program = %program.display(), "started the WM");
        Ok(Self {
            child,
            socket: ours,
        })
    }

    /// The compositor's end of the WM's socket.
    #[must_use]
    pub const fn socket(&self) -> &UnixStream {
        &self.socket
    }

    /// The WM process, to wait on or stop.
    pub const fn child_mut(&mut self) -> &mut Child {
        &mut self.child
    }

    /// The WM process and the compositor's end of its socket, apart.
    #[must_use]
    pub fn into_parts(self) -> (Child, UnixStream) {
        (self.child, self.socket)
    }
}

/// Why the WM could not start.
#[derive(Debug, thiserror::Error)]
pub enum WmSpawnError {
    /// The socket pair could not be made.
    #[error("the WM's socket pair could not be made: {0}")]
    Pair(#[source] io::Error),
    /// The WM program could not start.
    #[error("the WM could not start: {0}")]
    Spawn(#[source] io::Error),
}
