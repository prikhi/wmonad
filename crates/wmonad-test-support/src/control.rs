//! The control socket: a headless compositor listening on one, a client
//! of it, in this process or another, and a fake session that plays a
//! script to one client.

use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

use rustix::fd::OwnedFd;
use rustix::fs::inotify::WatchFlags;
use serde_json::Value;
use tempfile::TempDir;
use test_assert::{assert_ok, assert_one, hint};
use wmonad_comp::clock::{Clock, SystemClock};
use wmonad_comp::headless::Headless;

use crate::fs::{make_dir, watch_folder};
use crate::process::readable;
use crate::socket::{connect_at, listen_at, short_temp_dir};
use crate::turns::until_filled;

/// How many compositor dispatches a reply in this process may take to
/// arrive.
pub const ROUNDS: usize = 8;

/// The `errors` request, as `wmonad msg errors` sends it.
pub const ERRORS: &str = r#"{"request":"errors"}"#;

/// A fresh runtime folder with its control folder, watched.
///
/// The control folder, `wmonad`, exists already with its private mode, and
/// an inotify watch sees each file created or renamed in it. The compositor
/// accepts a private control folder that exists, so a test can watch it
/// before the compositor starts, and see its socket appear.
#[derive(Debug)]
pub struct WatchedRuntime {
    /// The runtime folder, `XDG_RUNTIME_DIR`, removed with this.
    pub runtime: TempDir,
    /// The control folder, `$XDG_RUNTIME_DIR/wmonad`.
    pub dir: PathBuf,
    /// The watch on the control folder, which never blocks a read.
    pub watch: OwnedFd,
}

impl WatchedRuntime {
    /// A runtime folder and its watched control folder.
    ///
    /// # Panics
    ///
    /// If the folders or the watch cannot be made.
    #[must_use]
    #[track_caller]
    pub fn new() -> Self {
        let runtime = short_temp_dir();
        let dir = runtime.path().join("wmonad");
        make_dir(&dir, 0o700);
        let watch = watch_folder(&dir, WatchFlags::CREATE | WatchFlags::MOVED_TO);
        Self {
            runtime,
            dir,
            watch,
        }
    }
}

impl Default for WatchedRuntime {
    fn default() -> Self {
        Self::new()
    }
}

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
    #[track_caller]
    pub fn new() -> Self {
        Self::with_clock(SystemClock::new())
    }

    /// [`Fixture::new`], with the compositor timing its recorder, its
    /// supervised WMs and every WM that joins on `clock`.
    ///
    /// # Panics
    ///
    /// If the compositor or its socket cannot start.
    #[must_use]
    #[track_caller]
    pub fn with_clock(clock: impl Clock) -> Self {
        let runtime = short_temp_dir();
        let mut headless = Headless::with_clock(1, clock).expect("start the headless compositor");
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
    #[track_caller]
    pub fn connect(&mut self) -> Control {
        self.connect_sending("")
    }

    /// A client that wrote `text` before the compositor accepted it, as a
    /// one-shot client like `wmonad msg` does.
    ///
    /// # Panics
    ///
    /// If the socket refuses the client or the compositor fails.
    #[track_caller]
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
    #[track_caller]
    pub fn connect(path: &Path) -> Self {
        Self::connect_sending(path, "")
    }

    /// Connect to the control socket at `path` and write `text` at once.
    ///
    /// # Panics
    ///
    /// If the socket refuses the client or the write fails.
    #[must_use]
    #[track_caller]
    pub fn connect_sending(path: &Path, text: &str) -> Self {
        let mut stream = connect_at(path).expect("connect to the control socket");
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
    #[track_caller]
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
    #[track_caller]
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
    #[track_caller]
    pub fn exchange(&mut self, headless: &mut Headless) {
        headless.dispatch().expect("dispatch the compositor");
        self.read_ready();
    }

    /// The whole reply lines received so far, decoded.
    ///
    /// # Panics
    ///
    /// If a reply is not JSON.
    #[track_caller]
    pub fn take_replies(&mut self) -> Vec<Value> {
        let end = self
            .input
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |end| end + 1);
        let lines: Vec<u8> = self.input.drain(..end).collect();
        let mut replies = Vec::new();
        // A loop, not a `map`: a closure does not track its caller.
        for line in lines
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
        {
            let hint = hint!("the reply line").with(String::from_utf8_lossy(line));
            replies.push(assert_ok(&hint, serde_json::from_slice(line)));
        }
        replies
    }

    /// Send `line` to the compositor in this process and return the one
    /// reply to it, letting the compositor run up to [`ROUNDS`] times.
    ///
    /// # Panics
    ///
    /// If anything but one reply arrives.
    #[track_caller]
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

    /// Send `line` to the compositor in this process and return the one
    /// reply to it, letting the compositor run until it comes, as for a
    /// `settled` that waits on a child process, within [`crate::turns::GIVE_UP`].
    ///
    /// # Panics
    ///
    /// If no reply comes within [`crate::turns::GIVE_UP`], or anything but one reply
    /// arrives.
    #[track_caller]
    pub fn ask_waiting_here(&mut self, headless: &mut Headless, line: &str) -> Value {
        self.send_line(line);
        until_filled(line, &mut None, |got| {
            self.exchange(headless);
            if self.input.contains(&b'\n') {
                *got = Some(());
            }
        });
        self.one_reply(line)
    }

    /// The `wm` part of the `version` reply once a WM has joined the
    /// compositor in this process, asking until one has, within
    /// [`crate::turns::GIVE_UP`].
    ///
    /// # Panics
    ///
    /// If no WM joins in time, or a reply is not the one reply to its
    /// request.
    #[track_caller]
    pub fn wait_joined(&mut self, headless: &mut Headless) -> Value {
        until_filled("a version reply with a WM part", &mut None, |got| {
            let reply = self.ask(headless, r#"{"request":"version"}"#);
            *got = reply.get("wm").filter(|wm| wm.is_object()).cloned();
        })
    }

    /// Send `line` to a compositor in another process and return the one
    /// reply to it, waiting up to `wait`.
    ///
    /// # Panics
    ///
    /// At the deadline, with what arrived so far, or if anything but one
    /// reply arrives.
    #[track_caller]
    pub fn ask_waiting(&mut self, line: &str, wait: Duration) -> Value {
        self.send_line(line);
        self.reply_waiting(line, wait)
    }

    /// Wait up to `wait` for the one reply to `line`, which the client
    /// sent already, such as through [`Self::connect_sending`], from a
    /// compositor in another process.
    ///
    /// # Panics
    ///
    /// At the deadline, with what arrived so far, or if anything but one
    /// reply arrives.
    #[track_caller]
    pub fn reply_waiting(&mut self, line: &str, wait: Duration) -> Value {
        let deadline = crate::clock::RealDeadline::after(wait);
        while !self.input.contains(&b'\n') && !self.closed {
            let left = deadline.left();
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

    /// Write `line` and the line break that ends it.
    #[track_caller]
    fn send_line(&mut self, line: &str) {
        self.send(line);
        self.send("\n");
    }

    /// The one reply to `line` among what arrived. A failure also shows
    /// what is left of a reply that did not end, and whether the
    /// compositor closed the connection.
    #[track_caller]
    fn one_reply(&mut self, line: &str) -> Value {
        let replies = self.take_replies();
        let hint = hint!("the replies to").with(format_args!(
            "{line} (left over: {:?}; closed: {})",
            String::from_utf8_lossy(&self.input),
            self.closed
        ));
        assert_one(&hint, replies)
    }
}

/// A fake running session on a control socket: it takes one client, reads
/// its request line, writes a script, closes the connection and removes
/// its socket, as a session that ends does.
#[derive(Debug)]
pub struct FakeSession {
    path: PathBuf,
    thread: JoinHandle<String>,
}

impl FakeSession {
    /// Listen at `<dir>/<display>.sock`, making `dir` private if it is
    /// not there, and play `script` to the first client. The socket
    /// appears by a rename once it listens, as the compositor's does.
    ///
    /// # Panics
    ///
    /// If the socket cannot be made.
    #[must_use]
    #[track_caller]
    pub fn start(dir: &Path, display: &str, script: Vec<u8>) -> Self {
        if !dir.exists() {
            make_dir(dir, 0o700);
        }
        let path = dir.join(format!("{display}.sock"));
        let staged = dir.join(format!(".{display}.sock.new"));
        let listener = assert_ok!("the fake session's socket", listen_at(&staged));
        assert_ok!("the fake session's rename", std::fs::rename(&staged, &path));
        let served = path.clone();
        let thread = std::thread::spawn(move || {
            let (stream, _) = assert_ok!("the fake session's client", listener.accept());
            let mut request = String::new();
            assert_ok!(
                "the client's request",
                BufReader::new(&stream).read_line(&mut request)
            );
            // A client that hung up early has its answer already.
            (&stream).write_all(&script).unwrap_or_default();
            drop(stream);
            std::fs::remove_file(&served).unwrap_or_default();
            request
        });
        Self { path, thread }
    }

    /// The socket's path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Wait for the session to end and return the request its client sent.
    ///
    /// # Panics
    ///
    /// If the session's thread failed.
    #[must_use]
    #[track_caller]
    pub fn request(self) -> String {
        self.thread.join().expect("the fake session's thread ran")
    }
}

/// What each line the client got says: a record's message, `log:<what>`
/// for a follower's own line, `log:notice <message>` for a notice, or the
/// reply's `reply` or `error`.
#[must_use]
pub fn said(lines: &[Value]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            if line["log"] == "notice" {
                let message = line["message"].as_str().unwrap_or_default();
                return format!("log:notice {message}");
            }
            [
                ("msg", ""),
                ("log", "log:"),
                ("reply", "reply:"),
                ("error", "error:"),
            ]
            .iter()
            .find_map(|(key, prefix)| line[key].as_str().map(|text| format!("{prefix}{text}")))
            .unwrap_or_else(|| line.to_string())
        })
        .collect()
}

/// Let the compositor run and read what a log follower writes, until
/// `done` holds.
///
/// `done` gets what each line said so far, as [`said`] words it, and
/// whether the connection closed. A follower writes from its own thread,
/// so this waits on the socket between turns.
///
/// # Panics
///
/// When `done` does not hold within 10 s, with the lines so far.
#[track_caller]
pub fn follower_lines(
    control: &mut Control,
    headless: &mut Headless,
    done: impl Fn(&[String], bool) -> bool,
) -> Vec<String> {
    let deadline = crate::clock::RealDeadline::after(Duration::from_secs(10));
    let mut lines = Vec::new();
    loop {
        control.exchange(headless);
        lines.extend(control.take_replies());
        let said = said(&lines);
        if done(&said, control.closed()) {
            return said;
        }
        assert!(
            !deadline.passed(),
            "the follower's lines after 10 s: {said:?} (closed: {})",
            control.closed()
        );
        readable(control.stream(), Duration::from_millis(50));
    }
}
