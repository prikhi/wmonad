//! A control client that asked for the log: its connection, handed to a
//! log follower's thread (`log::Follower`).
//!
//! The thread writes each record as the line the session file holds, then
//! `{"log":"caught-up"}` once the ring is out, and `{"log":"dropped","count":N}`
//! before a record when it fell behind. The socket stays non-blocking, as
//! the event loop shares its file status, so a write that would block
//! waits on `poll` instead. This thread never logs through `tracing`, as
//! a sink thread never does.

use std::io::{self, Write};
use std::mem;
use std::os::unix::net::UnixStream;

use jiff::Timestamp;
use rustix::event::{PollFd, PollFlags, poll};

use super::Slot;
use crate::log::{Follower, LogRecord, json_line};

/// The line that ends the ring's records for a follower that stays.
const CAUGHT_UP: &[u8] = b"{\"log\":\"caught-up\"}\n";

/// A control client's connection, written by its follower's thread.
pub(super) struct SocketFollower {
    stream: UnixStream,
    /// Replies the client had not read when it asked for the log, which
    /// go out first.
    pending: Vec<u8>,
    /// One record's line, kept to reuse its buffer.
    line: String,
    /// The client's place among the connected ones, given back when the
    /// follower ends.
    _slot: Option<Slot>,
}

impl SocketFollower {
    /// A follower that writes `pending`, then the log, to `stream`.
    pub(super) const fn new(stream: UnixStream, pending: Vec<u8>, slot: Option<Slot>) -> Self {
        Self {
            stream,
            pending,
            line: String::new(),
            _slot: slot,
        }
    }

    /// Write `bytes` whole.
    fn send(&self, bytes: &[u8]) -> io::Result<()> {
        send(&self.stream, bytes)
    }
}

/// Write `bytes` whole to `stream`, waiting for room each time the socket
/// is full.
fn send(mut stream: &UnixStream, bytes: &[u8]) -> io::Result<()> {
    let mut left = bytes;
    while !left.is_empty() {
        match stream.write(left) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => left = &left[written..],
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                let mut fds = [PollFd::new(&stream, PollFlags::OUT)];
                match poll(&mut fds, None) {
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(errno) => return Err(errno.into()),
                }
            }
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

impl Follower for SocketFollower {
    fn start(&mut self) -> io::Result<()> {
        let pending = mem::take(&mut self.pending);
        self.send(&pending)
    }

    fn record(&mut self, record: &LogRecord, wall: Timestamp) -> io::Result<()> {
        let mut line = mem::take(&mut self.line);
        line.clear();
        json_line(&mut line, record, Some(wall));
        let sent = self.send(line.as_bytes());
        self.line = line;
        sent
    }

    fn dropped(&mut self, count: u64) -> io::Result<()> {
        self.send(format!("{{\"log\":\"dropped\",\"count\":{count}}}\n").as_bytes())
    }

    fn caught_up(&mut self) -> io::Result<()> {
        self.send(CAUGHT_UP)
    }
}
