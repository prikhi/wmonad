//! A fake WM: the WM's end of its socket, played by a test.
//!
//! The test keeps the compositor's end, from [`FakeWm::pair`], for the
//! code under test. The fake sends what a WM would and reads the
//! compositor's answer with a bound on each wait.

pub mod log;
pub mod modes;
pub mod session;

use std::ffi::OsString;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use crate::process::readable;

use wmonad_comp::headless::Headless;
use wmonad_comp::wm::exchange::Agreed;
use wmonad_comp::wm::supervisor::WmCommand;
use wmonad_proto::frame::{self, HELLO_CAP, MAGIC};
use wmonad_proto::generated::session::{
    Clock, FRAME_CAP, Hello, HelloAck, HelloRefused, HelloVersion, SessionStart, SessionStartFacts,
};
use wmonad_proto::generated::version::{MAJOR, MINOR};
use wmonad_proto::wire::Framed;

/// The variable a test binary started by [`FakeWmProgram::this_test`]
/// finds set: it plays the WM.
pub const WM_ROLE: &str = "WMONAD_TEST_WM_ROLE";

/// How long one read by the fake may wait for the compositor.
const READ_WAIT: Duration = Duration::from_secs(5);

/// A version a WM speaks: `major`, with every minor up to `max_minor`.
#[must_use]
pub const fn version(major: u32, max_minor: u32) -> HelloVersion {
    HelloVersion { major, max_minor }
}

/// The session start the compositor's tests send after an Ack. The
/// Haskell runtime's tests send the same one.
#[must_use]
pub const fn session_start() -> SessionStart {
    SessionStart {
        rng_seed: 7,
        spawn: 1,
        facts: SessionStartFacts {
            nested: true,
            xwayland: false,
        },
        clock: Clock {
            monotonic: 2000,
            unix: 1_766_000_000_000,
        },
    }
}

/// The WM's end of a socket pair.
#[derive(Debug)]
pub struct FakeWm {
    stream: UnixStream,
    /// What the compositor sent that no answer took yet.
    input: Vec<u8>,
}

/// What the compositor answered to the fake's hello.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeAnswer {
    /// The agreed version and the session start after it.
    Ack(HelloAck, SessionStart),
    /// The refusal.
    Refused(HelloRefused),
}

impl FakeWm {
    /// A socket pair: the compositor's end, and the fake on the other.
    ///
    /// # Panics
    ///
    /// When the pair cannot be made.
    #[must_use]
    #[track_caller]
    pub fn pair() -> (UnixStream, Self) {
        let (compositor, wm) = UnixStream::pair().expect("make the WM's socket pair");
        wm.set_read_timeout(Some(READ_WAIT))
            .expect("bound the fake WM's reads");
        (
            compositor,
            Self {
                stream: wm,
                input: Vec::new(),
            },
        )
    }

    /// The fake on this process's stdin, the socket a WM gets from the
    /// compositor that starts it, with nothing said yet.
    ///
    /// # Panics
    ///
    /// When stdin cannot be taken.
    #[must_use]
    #[track_caller]
    pub fn on_stdin() -> Self {
        use std::os::fd::AsFd as _;
        let stdin = std::io::stdin()
            .as_fd()
            .try_clone_to_owned()
            .expect("take stdin as the WM's socket");
        let stream = UnixStream::from(stdin);
        stream
            .set_read_timeout(Some(READ_WAIT))
            .expect("bound the fake WM's reads");
        Self {
            stream,
            input: Vec::new(),
        }
    }

    /// A fake WM whose hello is done at the current version, naming no
    /// build, and
    /// the agreement the compositor holds for it: the compositor's end of
    /// the socket, made non-blocking, and `rest`, what the compositor read
    /// past the hello.
    ///
    /// # Panics
    ///
    /// When the pair cannot be made.
    #[must_use]
    #[track_caller]
    pub fn agreed(rest: Vec<u8>) -> (Agreed, Self) {
        Self::agreed_at(MINOR, rest)
    }

    /// [`FakeWm::agreed`], on the minor version `minor` of the current
    /// major, as an older WM's hello agrees.
    ///
    /// # Panics
    ///
    /// When the pair cannot be made.
    #[must_use]
    #[track_caller]
    pub fn agreed_at(minor: u32, rest: Vec<u8>) -> (Agreed, Self) {
        let (socket, wm) = Self::pair();
        socket
            .set_nonblocking(true)
            .expect("make the compositor's end non-blocking");
        let agreed = Agreed {
            ack: HelloAck {
                major: MAJOR,
                minor,
            },
            build: None,
            socket,
            rest,
            spawn: 0,
        };
        (agreed, wm)
    }

    /// A fake joined to `headless` with nothing read past its hello: the
    /// compositor runs the manage cycle with it, each cycle's `now` on
    /// `headless`'s one clock.
    ///
    /// # Panics
    ///
    /// When the pair cannot be made.
    #[must_use]
    #[track_caller]
    pub fn join(headless: &mut Headless) -> Self {
        Self::join_at(headless, MINOR)
    }

    /// [`FakeWm::join`], agreed on the minor version `minor`.
    ///
    /// # Panics
    ///
    /// When the pair cannot be made.
    #[must_use]
    #[track_caller]
    pub fn join_at(headless: &mut Headless, minor: u32) -> Self {
        let (agreed, wm) = Self::agreed_at(minor, Vec::new());
        headless.join_wm(agreed);
        wm
    }

    /// The bytes a WM that speaks `versions` starts its stream with: the
    /// magic, then its hello.
    ///
    /// # Panics
    ///
    /// When the hello does not encode.
    #[must_use]
    #[track_caller]
    pub fn hello_bytes(versions: Vec<HelloVersion>) -> Vec<u8> {
        Self::hello_bytes_of(&Hello {
            versions,
            build: None,
        })
    }

    /// The bytes a WM that sends `hello` starts its stream with: the
    /// magic, then the hello.
    ///
    /// # Panics
    ///
    /// When the hello does not encode.
    #[must_use]
    #[track_caller]
    pub fn hello_bytes_of(hello: &Hello) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(frame::encode_frame(hello).expect("encode the hello"));
        bytes
    }

    /// Send `bytes` as they are.
    ///
    /// # Panics
    ///
    /// When the write fails.
    #[track_caller]
    pub fn send(&mut self, bytes: &[u8]) {
        self.stream
            .write_all(bytes)
            .expect("write to the compositor");
    }

    /// Close the fake's sending side, as a WM that exits does.
    ///
    /// # Panics
    ///
    /// When the shutdown fails.
    #[track_caller]
    pub fn close(&self) {
        self.stream
            .shutdown(std::net::Shutdown::Write)
            .expect("close the fake WM's side");
    }

    /// The compositor's answer: the magic, then `HelloAck` and
    /// `SessionStart`, or `HelloRefused`.
    ///
    /// # Panics
    ///
    /// When the answer does not come whole within the read bound, or is not
    /// an answer.
    #[track_caller]
    pub fn read_answer(&mut self) -> FakeAnswer {
        loop {
            if let Some((answer, taken)) = self.whole_answer() {
                self.input.drain(..taken);
                return answer;
            }
            self.read_more();
        }
    }

    /// The next `count` bytes the compositor sends after its answer.
    ///
    /// # Panics
    ///
    /// When they do not come within the read bound.
    #[track_caller]
    pub fn read_bytes(&mut self, count: usize) -> Vec<u8> {
        while self.input.len() < count {
            self.read_more();
        }
        self.input.drain(..count).collect()
    }

    /// The next frame the compositor sends, read as an `M`.
    ///
    /// # Panics
    ///
    /// When it does not come whole within the read bound, or is not an `M`.
    #[must_use]
    #[track_caller]
    pub fn read_message<M: Framed>(&mut self) -> M {
        let (_, length) = self.whole_frame();
        let (frame, _) = frame::take_frame(FRAME_CAP, &self.input[..length])
            .expect("a frame")
            .expect("the whole frame");
        let message = frame.message().expect("a message of the type asked for");
        self.input.drain(..length);
        message
    }

    /// The type number and the length in bytes of the next frame, once
    /// all of it has come.
    #[track_caller]
    fn whole_frame(&mut self) -> (u32, usize) {
        loop {
            let taken = frame::take_frame(FRAME_CAP, &self.input).expect("a frame");
            if let Some((frame, rest)) = taken {
                return (frame.number, self.input.len() - rest.len());
            }
            self.read_more();
        }
    }

    /// Whether the compositor sent something the fake has not read yet, or
    /// closed its end, without waiting. A test that drives the compositor
    /// on its own thread checks this before it reads, since a read would
    /// wait on a compositor that cannot run.
    #[must_use]
    #[track_caller]
    pub fn has_input(&self) -> bool {
        !self.input.is_empty() || readable(&self.stream, Duration::ZERO)
    }

    /// Send `message` as one frame.
    ///
    /// # Panics
    ///
    /// When it does not encode, or the write fails.
    #[track_caller]
    pub fn send_message<M: Framed>(&mut self, message: &M) {
        let bytes = frame::encode_frame(message).expect("encode the message");
        self.send(&bytes);
    }

    /// Wait with no bound until the compositor sends more, or closes its
    /// end, as a WM that runs its whole session waits. Whether more came.
    ///
    /// # Panics
    ///
    /// When a read fails.
    #[track_caller]
    pub fn wait_for_more(&mut self) -> bool {
        if !self.input.is_empty() {
            return true;
        }
        let mut buf = [0; 4096];
        self.stream
            .set_read_timeout(None)
            .expect("let the fake WM's read wait");
        let more = loop {
            match self.stream.read(&mut buf) {
                Ok(0) => break false,
                Ok(read) => {
                    self.input.extend_from_slice(&buf[..read]);
                    break true;
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) => panic!("the fake WM's wait failed: {err}"),
            }
        };
        self.stream
            .set_read_timeout(Some(READ_WAIT))
            .expect("bound the fake WM's reads");
        more
    }

    /// The type number of the next frame the compositor sends, once all of
    /// it has come, without taking it.
    ///
    /// # Panics
    ///
    /// When it does not come whole within the read bound.
    #[must_use]
    #[track_caller]
    pub fn next_frame_type(&mut self) -> u32 {
        self.whole_frame().0
    }

    /// Whether the compositor closed its end, once what it sent is read.
    ///
    /// # Panics
    ///
    /// When the compositor sends more, or neither sends nor closes within
    /// the read bound.
    #[track_caller]
    pub fn read_end(&mut self) {
        let mut buf = [0; 64];
        match self.stream.read(&mut buf) {
            Ok(0) => {}
            Ok(read) => panic!("the compositor sent {read} more bytes, not an end"),
            Err(err) => panic!("the compositor did not close its end: {err}"),
        }
    }

    /// The answer, once all of it has come, and how many bytes it took.
    #[track_caller]
    fn whole_answer(&self) -> Option<(FakeAnswer, usize)> {
        let after_magic = frame::take_magic(&self.input).expect("the magic")?;
        let (first, rest) = frame::take_frame(HELLO_CAP, after_magic).expect("a frame")?;
        if first.number == HelloRefused::FRAME_TYPE {
            let refused = first.message().expect("a refusal");
            return Some((FakeAnswer::Refused(refused), self.input.len() - rest.len()));
        }
        let ack: HelloAck = first.message().expect("an Ack");
        let (second, rest) = frame::take_frame(HELLO_CAP, rest).expect("a frame")?;
        let start = second.message().expect("a session start");
        Some((FakeAnswer::Ack(ack, start), self.input.len() - rest.len()))
    }

    /// Read what the compositor sent next.
    #[track_caller]
    fn read_more(&mut self) {
        let mut buf = [0; 4096];
        loop {
            match self.stream.read(&mut buf) {
                Ok(0) => panic!(
                    "the compositor closed its end after {} bytes of what it sent",
                    self.input.len()
                ),
                Ok(read) => {
                    self.input.extend_from_slice(&buf[..read]);
                    return;
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) => panic!(
                    "nothing more within {READ_WAIT:?}, {} bytes in: {err}",
                    self.input.len()
                ),
            }
        }
    }
}

/// A WM command whose program does not exist, so its spawn fails and no
/// process starts: for a test of a WM that cannot start, which
/// [`FakeWmProgram::command`] cannot give.
#[must_use]
pub fn missing_wm() -> WmCommand {
    WmCommand {
        program: OsString::from("/nonexistent/wmonad-test-wm"),
        args: Vec::new(),
    }
}

/// A fake WM program for the compositor to spawn: a `/bin/sh` script with
/// the WM's socket as its stdin.
///
/// It runs under `setpriv --pdeathsig KILL`, so the kernel kills it when
/// the thread that started it ends, even when a failed test never stops it
/// and it ignores SIGTERM. A parent that ended before setpriv set the
/// signal sends none, so the script first checks that its parent is still
/// this test process, and exits 0 if not. Only [`Self::command`] hands it
/// out, so every fake has that bound, or [`Self::command_under_child`] for
/// a compositor that the test runs as a child process, whose fakes check
/// that their parent's parent is this test. Start it from the thread that
/// outlives it: the event loop's, as the supervisor does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeWmProgram {
    script: String,
}

impl FakeWmProgram {
    /// The command that starts the fake, with its bound in front.
    #[must_use]
    pub fn command(&self) -> WmCommand {
        // The shell reads its parent after setpriv set the signal: a
        // parent gone by then is no longer this process.
        self.bound(&format!("[ \"$PPID\" = {} ]", std::process::id()))
    }

    /// The command that starts the fake from a compositor that this test
    /// runs as a child process, such as the compositor binary: the fake's
    /// parent is that compositor, and its parent this test. The kernel
    /// kills the fake when the compositor's thread that started it ends.
    #[must_use]
    pub fn command_under_child(&self) -> WmCommand {
        // The fourth field of /proc/PID/stat is that process's parent.
        self.bound(&format!(
            "[ \"$(cut -d' ' -f4 /proc/$PPID/stat)\" = {} ]",
            std::process::id()
        ))
    }

    /// The command that starts the fake under setpriv, once `guard`, a
    /// shell test of its parentage, holds.
    fn bound(&self, guard: &str) -> WmCommand {
        let script = format!("{guard} || exit 0; {}", self.script);
        WmCommand {
            program: OsString::from("setpriv"),
            args: ["--pdeathsig", "KILL", "--", "/bin/sh", "-c", &script]
                .map(OsString::from)
                .to_vec(),
        }
    }

    /// Reads one line from its socket, then writes back what it read and
    /// the kind of file its stdin is, as `got <line> on a <kind>`.
    #[must_use]
    pub fn echo_line() -> Self {
        Self {
            script: r#"read line; printf 'got %s on a %s\n' "$line" "$(readlink /proc/$$/fd/0 | cut -d: -f1)" >&0"#
                .to_owned(),
        }
    }

    /// Reads one line from its socket, then exits 0.
    #[must_use]
    pub fn read_line() -> Self {
        Self {
            script: "read line".to_owned(),
        }
    }

    /// Exits with `code` before it says anything.
    #[must_use]
    pub fn exits(code: u8) -> Self {
        Self {
            script: format!("exit {code}"),
        }
    }

    /// Writes `out` to its stdout and then `err` to its stderr, and exits
    /// with `code` before it says anything on its socket, as a WM that
    /// crashed would.
    #[must_use]
    pub fn writes(out: &str, err: &str, code: u8) -> Self {
        Self {
            script: format!(
                "printf '{}'; printf '{}' >&2; exit {code}",
                octal(out.as_bytes()),
                octal(err.as_bytes())
            ),
        }
    }

    /// Says nothing and never reads its socket. SIGTERM ends it.
    #[must_use]
    pub fn silent() -> Self {
        Self {
            script: "exec tail -f /dev/null".to_owned(),
        }
    }

    /// Ignores SIGTERM, so only SIGKILL ends it, then says hello as a WM
    /// that speaks `versions` and never reads its socket. Its hello comes
    /// only once SIGTERM is ignored.
    #[must_use]
    #[track_caller]
    pub fn deaf(versions: Vec<HelloVersion>) -> Self {
        Self {
            script: format!(
                "trap '' TERM; printf '{}' >&0; exec tail -f /dev/null",
                octal(&FakeWm::hello_bytes(versions))
            ),
        }
    }

    /// Says hello as a WM that speaks `versions` and never reads its
    /// socket, so the socket closing does not end it. SIGTERM ends it.
    #[must_use]
    #[track_caller]
    pub fn stays(versions: Vec<HelloVersion>) -> Self {
        Self {
            script: format!(
                "printf '{}' >&0; exec tail -f /dev/null",
                octal(&FakeWm::hello_bytes(versions))
            ),
        }
    }

    /// Says hello as a WM that speaks `versions`, reads the first byte of
    /// the compositor's answer, then exits with `code`: a WM that crashes
    /// once it joined.
    #[must_use]
    #[track_caller]
    pub fn joins_then_exits(versions: Vec<HelloVersion>, code: u8) -> Self {
        Self {
            script: format!(
                "printf '{}' >&0; head -c 1 >/dev/null; exit {code}",
                octal(&FakeWm::hello_bytes(versions))
            ),
        }
    }

    /// Says hello as a WM that speaks `versions`, reads the first byte of
    /// the compositor's answer, then runs `rest`, a shell script: a WM
    /// that joins and then does what `rest` says, such as signal itself.
    #[must_use]
    #[track_caller]
    pub fn joins_then(versions: Vec<HelloVersion>, rest: &str) -> Self {
        Self::starts_then("", versions, rest)
    }

    /// [`FakeWmProgram::joins_then`], running `prelude`, a shell script,
    /// before its hello: such as a wait that makes a later start slow.
    #[must_use]
    #[track_caller]
    pub fn starts_then(prelude: &str, versions: Vec<HelloVersion>, rest: &str) -> Self {
        Self {
            script: format!(
                "{prelude}printf '{}' >&0; head -c 1 >/dev/null; {rest}",
                octal(&FakeWm::hello_bytes(versions))
            ),
        }
    }

    /// Says hello as a WM that speaks `versions`, reads the first byte of
    /// the compositor's answer, then closes its socket and stays alive: a
    /// WM whose connection ends while it runs. SIGTERM ends it.
    #[must_use]
    #[track_caller]
    pub fn joins_then_closes(versions: Vec<HelloVersion>) -> Self {
        Self {
            script: format!(
                "printf '{}' >&0; head -c 1 >/dev/null; exec 0<&-; exec tail -f /dev/null",
                octal(&FakeWm::hello_bytes(versions))
            ),
        }
    }

    /// Says hello as a WM that speaks `versions`, then reads its socket
    /// until the compositor closes it.
    #[must_use]
    #[track_caller]
    pub fn hello(versions: Vec<HelloVersion>) -> Self {
        Self {
            script: format!(
                "printf '{}' >&0; exec cat >/dev/null",
                octal(&FakeWm::hello_bytes(versions))
            ),
        }
    }
}

impl FakeWmProgram {
    /// Says hello as a WM that speaks `versions`, then writes everything
    /// the compositor sends into the file at `record`, until the
    /// compositor closes the socket.
    ///
    /// # Panics
    ///
    /// When `record` is not UTF-8, which a test's own folder always is.
    #[must_use]
    #[track_caller]
    pub fn hello_recording(versions: Vec<HelloVersion>, record: &std::path::Path) -> Self {
        let record = record.to_str().expect("a UTF-8 path");
        Self {
            script: format!(
                "printf '{}' >&0; exec cat >'{record}'",
                octal(&FakeWm::hello_bytes(versions))
            ),
        }
    }
}

impl FakeWmProgram {
    /// This test binary, started again to run only its test `test`, with
    /// [`WM_ROLE`] set: a test that calls [`modes::serve_as_wm`] plays a WM
    /// that answers every cycle. Each start adds the WM's pid to the file
    /// at `pids`. Name `test` with its whole path, as libtest's `--exact`
    /// takes it, and mark it `#[ignore]`, so that only this start runs it.
    ///
    /// # Panics
    ///
    /// When this binary's path or `pids` is not UTF-8.
    #[must_use]
    #[track_caller]
    pub fn this_test(test: &str, pids: &std::path::Path) -> Self {
        let exe = std::env::current_exe().expect("this test binary's path");
        let exe = exe.to_str().expect("a UTF-8 path");
        let pids = pids.to_str().expect("a UTF-8 path");
        Self {
            script: format!(
                "echo $$ >>'{pids}'; {WM_ROLE}=1 exec '{exe}' --exact '{test}' --include-ignored --quiet --test-threads 1"
            ),
        }
    }

    /// Says hello as a WM that speaks `versions`, then writes everything
    /// the compositor sends into a file in `folder` named for its pid,
    /// until the compositor closes the socket: one file for each start.
    ///
    /// # Panics
    ///
    /// When `folder` is not UTF-8, which a test's own folder always is.
    #[must_use]
    #[track_caller]
    pub fn hello_recording_each(versions: Vec<HelloVersion>, folder: &std::path::Path) -> Self {
        let folder = folder.to_str().expect("a UTF-8 path");
        Self {
            script: format!(
                "printf '{}' >&0; exec cat >'{folder}'/$$",
                octal(&FakeWm::hello_bytes(versions))
            ),
        }
    }
}

impl FakeWmProgram {
    /// Adds `started` to the file at `log` each time it starts, says hello
    /// as a WM that speaks `versions`, sends a frame of length zero, which
    /// no frame may have, and then lives on with its socket ignored, so
    /// only a signal ends it. SIGTERM adds `ended` to the file and ends it.
    /// Left alive, as by a test that fails, it ends itself after 30 s.
    ///
    /// # Panics
    ///
    /// When `log` is not UTF-8, which a test's own folder always is.
    #[must_use]
    #[track_caller]
    pub fn hello_then_garbage(versions: Vec<HelloVersion>, log: &std::path::Path) -> Self {
        let log = log.to_str().expect("a UTF-8 path");
        Self {
            script: format!(
                "echo started >>'{log}'; trap 'echo ended >>\"{log}\"; kill $!; exit' TERM; \
                 printf '{}\\000\\000\\000\\000' >&0; sleep 30 & wait",
                octal(&FakeWm::hello_bytes(versions))
            ),
        }
    }
}

/// The type numbers of the frames in `bytes`, a WM's record of what the
/// compositor sent: the magic, then frames. A frame not yet whole ends the
/// list.
///
/// # Panics
///
/// When the bytes do not start with the magic or hold a bad frame.
#[must_use]
#[track_caller]
pub fn frame_types(bytes: &[u8]) -> Vec<u32> {
    let mut types = Vec::new();
    let Some(mut rest) = frame::take_magic(bytes).expect("the magic") else {
        return types;
    };
    while let Some((frame, after)) = frame::take_frame(FRAME_CAP, rest).expect("a frame") {
        types.push(frame.number);
        rest = after;
    }
    types
}

/// `bytes` as `printf` escapes, three octal digits each.
#[track_caller]
fn octal(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in bytes {
        write!(out, "\\{byte:03o}").expect("write to a string");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::Duration;

    #[test]
    fn waits_fake_wm_wait_for_more_returns_true_with_input_already_buffered() {
        let (mut compositor, mut wm) = FakeWm::pair();
        compositor
            .write_all(b"0123456789")
            .expect("write to the fake WM");
        assert_eq!(wm.read_bytes(4), b"0123".to_vec());
        // Six bytes, "456789", stay buffered in `input`; nothing is left
        // on the socket. A wait that read the socket would block with no
        // bound, so the wait runs on a thread with its own deadline.
        let (more, mut wm) = crate::turns::finished_within(
            Duration::from_secs(5),
            "wait_for_more with input already buffered",
            move || {
                let more = wm.wait_for_more();
                (more, wm)
            },
            || "6 bytes buffered in input, none on the socket".to_owned(),
        );
        assert!(more, "wait_for_more with input already buffered");
        // The buffered bytes stay, in order, for the next read.
        assert_eq!(wm.read_bytes(6), b"456789".to_vec());
    }
}
