//! The control socket: a headless compositor listening on one, and a
//! client of it, in this process or another.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::TempDir;
use wmonad_comp::headless::Headless;

use crate::process::readable;

/// How many compositor dispatches a reply in this process may take to
/// arrive.
pub const ROUNDS: usize = 8;

/// A headless compositor with one output and its control socket in a fresh
/// runtime folder, named for the display `wayland-test`.
#[derive(Debug)]
pub struct Fixture {
    /// The compositor, which tests drive by hand.
    pub headless: Headless,
    /// The control socket's path.
    pub path: PathBuf,
    /// The runtime folder, removed with the fixture.
    pub runtime: TempDir,
}

impl Fixture {
    /// A compositor listening on its control socket.
    ///
    /// # Panics
    ///
    /// If the compositor or its socket cannot start.
    #[must_use]
    pub fn new() -> Self {
        let runtime = tempfile::tempdir().expect("make the runtime folder");
        let mut headless = Headless::new(1).expect("start the headless compositor");
        let path = headless
            .listen_control(runtime.path(), OsStr::new("wayland-test"))
            .expect("listen on the control socket");
        Self {
            headless,
            path,
            runtime,
        }
    }

    /// A client the compositor has accepted.
    pub fn connect(&mut self) -> Control {
        self.connect_sending("")
    }

    /// A client that wrote `text` before the compositor accepted it, as a
    /// one-shot client like `wmonad msg` does.
    ///
    /// # Panics
    ///
    /// If the socket refuses the client or the compositor fails.
    pub fn connect_sending(&mut self, text: &str) -> Control {
        let control = Control::connect_sending(&self.path, text);
        self.headless.dispatch().expect("dispatch the compositor");
        control
    }
}

impl Default for Fixture {
    fn default() -> Self {
        Self::new()
    }
}

/// A control client, which never blocks on a read.
///
/// A client of a compositor in this process lets the compositor run
/// between reads, and one of a compositor in another process waits on the
/// socket with a deadline.
#[derive(Debug)]
pub struct Control {
    stream: UnixStream,
    /// What arrived and is not yet taken as a reply.
    input: Vec<u8>,
    /// The compositor closed the connection.
    closed: bool,
}

impl Control {
    /// Connect to the control socket at `path`.
    #[must_use]
    pub fn connect(path: &Path) -> Self {
        Self::connect_sending(path, "")
    }

    /// Connect to the control socket at `path` and write `text` at once.
    ///
    /// # Panics
    ///
    /// If the socket refuses the client or the write fails.
    #[must_use]
    pub fn connect_sending(path: &Path, text: &str) -> Self {
        let mut stream = UnixStream::connect(path).expect("connect to the control socket");
        stream
            .write_all(text.as_bytes())
            .expect("write to the control socket");
        stream
            .set_nonblocking(true)
            .expect("make the client non-blocking");
        Self {
            stream,
            input: Vec::new(),
            closed: false,
        }
    }

    /// The socket, for a test that writes or shuts it down itself.
    #[must_use]
    pub const fn stream(&self) -> &UnixStream {
        &self.stream
    }

    /// Whether the compositor closed the connection.
    #[must_use]
    pub const fn closed(&self) -> bool {
        self.closed
    }

    /// Write `text`. The socket does not block, so `text` must fit in its
    /// send buffer; a test that sends more writes through [`Self::stream`]
    /// and lets the compositor read between writes.
    ///
    /// # Panics
    ///
    /// If the write fails, or would block.
    pub fn send(&mut self, text: &str) {
        self.stream
            .write_all(text.as_bytes())
            .expect("write to the control socket");
    }

    /// Read whatever has arrived, without waiting.
    ///
    /// # Panics
    ///
    /// If the read fails.
    pub fn read_ready(&mut self) {
        let mut buf = [0; 4096];
        loop {
            match self.stream.read(&mut buf) {
                Ok(0) => {
                    self.closed = true;
                    return;
                }
                Ok(read) => self.input.extend_from_slice(&buf[..read]),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return,
                Err(err) => panic!("read the control socket: {err}"),
            }
        }
    }

    /// Let the compositor in this process run, then read whatever arrived.
    ///
    /// # Panics
    ///
    /// If the compositor or the read fails.
    pub fn exchange(&mut self, headless: &mut Headless) {
        headless.dispatch().expect("dispatch the compositor");
        self.read_ready();
    }

    /// The whole reply lines received so far, decoded.
    ///
    /// # Panics
    ///
    /// If a reply is not JSON.
    pub fn take_replies(&mut self) -> Vec<Value> {
        let end = self
            .input
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |end| end + 1);
        let lines: Vec<u8> = self.input.drain(..end).collect();
        lines
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).expect("a reply is JSON"))
            .collect()
    }

    /// Send `line` to the compositor in this process and return the one
    /// reply to it, letting the compositor run up to [`ROUNDS`] times.
    ///
    /// # Panics
    ///
    /// If anything but one reply arrives.
    pub fn ask(&mut self, headless: &mut Headless, line: &str) -> Value {
        self.send_line(line);
        for _ in 0..ROUNDS {
            self.exchange(headless);
            if self.input.contains(&b'\n') {
                break;
            }
        }
        self.one_reply(line)
    }

    /// Send `line` to a compositor in another process and return the one
    /// reply to it, waiting up to `wait`.
    ///
    /// # Panics
    ///
    /// At the deadline, with what arrived so far, or if anything but one
    /// reply arrives.
    pub fn ask_waiting(&mut self, line: &str, wait: Duration) -> Value {
        self.send_line(line);
        let deadline = Instant::now() + wait;
        while !self.input.contains(&b'\n') && !self.closed {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "no reply to {line} after {wait:?}; received: {:?}",
                String::from_utf8_lossy(&self.input)
            );
            if readable(&self.stream, left) {
                self.read_ready();
            }
        }
        self.one_reply(line)
    }

    fn send_line(&mut self, line: &str) {
        self.send(line);
        self.send("\n");
    }

    fn one_reply(&mut self, line: &str) -> Value {
        let mut replies = self.take_replies();
        assert_eq!(
            replies.len(),
            1,
            "one reply to {line}: {replies:?}; left over: {:?}; closed: {}",
            String::from_utf8_lossy(&self.input),
            self.closed
        );
        replies.remove(0)
    }
}
