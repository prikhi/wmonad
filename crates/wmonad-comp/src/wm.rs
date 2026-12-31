//! The WM child: the compositor starts it with its socket as stdin.
//!
//! [`Wm::spawn`] is how the compositor's supervisor starts the WM. Nothing
//! else in the compositor starts one.
//!
//! The compositor makes a socket pair and hands the WM its end as file
//! descriptor 0, through std's safe `Stdio` API. No code of ours runs in
//! the child between `fork` and `exec`. The compositor's end is
//! close-on-exec, so no other child holds it, and the WM sees end of file
//! once the compositor closes it or exits. The WM's stdout and stderr go
//! where its [`WmOutput`] says: into the log hub, as [`output`] reads
//! them, or the compositor's own.
//! `docs/adr/0019-wm-socket-on-stdin-without-a-death-signal.md` records the
//! decision.

pub mod clock_timer;
pub mod cycle;
pub mod deadline;
pub(crate) mod ending;
pub mod exchange;
pub mod hello;
pub(crate) mod link;
pub mod log;
pub(crate) mod log_relay;
pub mod output;
pub mod rebuild;
pub mod recorder;
pub mod saved;
pub mod session;
pub mod start;
pub mod supervisor;
pub mod tap;

use std::ffi::OsStr;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

use tracing::info;

pub use output::WmOutput;

/// A WM process that the compositor started, and the compositor's end of
/// its socket.
#[derive(Debug)]
pub struct Wm {
    child: Child,
    socket: UnixStream,
}

impl Wm {
    /// Start `program` with `args` as the WM, with its end of a fresh
    /// socket pair as its stdin, and its stdout and stderr where `output`
    /// says.
    ///
    /// # Errors
    ///
    /// [`WmSpawnError::Pair`] when the socket pair cannot be made,
    /// [`WmSpawnError::Output`] when the output's pipe or its reader
    /// cannot start, and [`WmSpawnError::Spawn`] when the program cannot
    /// start.
    pub fn spawn<I, S>(
        program: impl AsRef<OsStr>,
        args: I,
        output: &WmOutput,
    ) -> Result<Self, WmSpawnError>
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
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::from(OwnedFd::from(theirs)));
        if let WmOutput::Logged { hub, filter } = output {
            // Std makes the pipe close-on-exec too. The reader starts
            // first: when the WM then cannot start, the `Command` drops
            // the write end and the reader ends at end of file.
            let (pipe, writes) = io::pipe().map_err(WmSpawnError::Output)?;
            let stdout = writes.try_clone().map_err(WmSpawnError::Output)?;
            command.stdout(stdout).stderr(writes);
            output::read_in_thread(pipe, Arc::clone(hub), filter.clone())
                .map_err(WmSpawnError::Output)?;
        }
        let child = command.spawn().map_err(WmSpawnError::Spawn)?;
        // The write ends go with the `Command`, so only the WM holds them
        // and the reader sees end of file when it exits.
        drop(command);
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
    /// The pipe for the WM's output, or the thread that reads it, could
    /// not be made.
    #[error("the WM's output pipe could not be read: {0}")]
    Output(#[source] io::Error),
    /// The WM program could not start.
    #[error("the WM could not start: {0}")]
    Spawn(#[source] io::Error),
}
