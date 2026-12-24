//! The WM child gets its socket as stdin: it can talk on it both ways, the
//! compositor sees end of file when it exits, and no later child holds the
//! compositor's end.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use test_assert::{assert_elem, assert_exit, assert_not_elem, assert_starts_with, assert_that};
use wmonad_comp::wm::{Wm, WmOutput};
use wmonad_test_support::wm::{FakeWmProgram, version};

/// How long a read on the WM's socket may wait for the shell child.
const READ_WAIT: Duration = Duration::from_secs(5);

/// What `/proc` shows for an fd of this process, such as `socket:[1234]`.
#[track_caller]
fn fd_link(fd: &impl AsRawFd) -> String {
    let path = format!("/proc/self/fd/{}", fd.as_raw_fd());
    std::fs::read_link(path)
        .expect("read the fd's link")
        .to_string_lossy()
        .into_owned()
}

/// The fd links of a fresh `/bin/sh` child, which gets `stdin`. The fd
/// that the shell opened to list the directory is gone by the time
/// `readlink` reaches it, so a failed `readlink` is skipped.
#[track_caller]
fn child_fd_links(stdin: Stdio) -> Vec<String> {
    let output = Command::new("/bin/sh")
        .args([
            "-c",
            r#"for f in /proc/$$/fd/*; do readlink "$f" || :; done"#,
        ])
        .stdin(stdin)
        .output()
        .expect("run the listing child");
    assert_exit!("the listing child", 0, &output);
    String::from_utf8(output.stdout)
        .expect("utf-8 listing")
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Start the fake as the compositor starts a WM, with its output the
/// test's own.
#[track_caller]
fn spawn(program: &FakeWmProgram) -> Wm {
    let command = program.command();
    Wm::spawn(&command.program, &command.args, &WmOutput::Inherited).expect("spawn the WM")
}

#[test]
fn waits_wm_talks_over_its_stdin_socket() {
    // The child reads a line from fd 0, and writes back to fd 0 what it
    // read and what kind of file fd 0 is.
    let mut wm = spawn(&FakeWmProgram::echo_line());
    wm.socket()
        .set_read_timeout(Some(READ_WAIT))
        .expect("read timeout");

    let mut socket = wm.socket();
    socket.write_all(b"hello\n").expect("write to the WM");
    let mut reader = BufReader::new(wm.socket());
    let mut reply = String::new();
    reader.read_line(&mut reply).expect("read the WM's reply");
    assert_eq!(reply, "got hello on a socket\n");

    // The child has exited, and nothing else holds its end, so the
    // compositor reads end of file rather than waiting.
    let mut rest = Vec::new();
    reader.read_to_end(&mut rest).expect("read to end of file");
    assert_eq!(rest, b"");
    assert_that!(
        "the exit status of the WM that answered",
        "a success",
        &wm.child_mut().wait().expect("wait"),
        ExitStatus::success
    );
}

#[test]
fn waits_later_children_do_not_inherit_the_compositor_end() {
    let mut wm = spawn(&FakeWmProgram::read_line());
    let ours = fd_link(wm.socket());
    assert_starts_with!("the link of the compositor's end", "socket:[", &ours);

    // Positive control: a child given the compositor's end does list it.
    let given = OwnedFd::from(wm.socket().try_clone().expect("clone"));
    let with_it = child_fd_links(Stdio::from(given));
    assert_elem!(
        "the fd links of a child given the compositor's end",
        &ours,
        &with_it
    );

    let without_it = child_fd_links(Stdio::null());
    assert_not_elem!("the fd links of a later child", &ours, &without_it);

    let mut socket = wm.socket();
    socket.write_all(b"\n").expect("let the WM finish");
    assert_that!(
        "the exit status of the WM that read its line",
        "a success",
        &wm.child_mut().wait().expect("wait"),
        ExitStatus::success
    );
}

/// How long the positive control lets a live fake stay quiet.
const STILL_ALIVE: Duration = Duration::from_millis(200);

#[test]
fn waits_a_fake_wm_ends_with_the_thread_that_started_it() {
    let (hand_over, fake) = mpsc::channel();
    let (finish, finished) = mpsc::channel::<()>();
    let starter = thread::spawn(move || {
        let program = FakeWmProgram::deaf(vec![version(1, 0)]);
        let wm = spawn(&program);
        hand_over.send(wm).expect("hand the fake WM over");
        finished.recv().expect("the word to finish");
    });
    let mut wm = fake.recv().expect("the fake WM");

    // Positive control: while the thread lives, the fake, which ignores
    // SIGTERM and never reads, keeps its socket open.
    let mut socket = wm.socket();
    socket
        .set_read_timeout(Some(STILL_ALIVE))
        .expect("read timeout");
    let mut said = Vec::new();
    let quiet = socket
        .read_to_end(&mut said)
        .expect_err("a live fake WM closes nothing");
    assert_eq!(
        quiet.kind(),
        ErrorKind::WouldBlock,
        "the read of a live fake WM"
    );

    finish.send(()).expect("tell the thread to finish");
    starter.join().expect("the starting thread");
    socket
        .set_read_timeout(Some(READ_WAIT))
        .expect("read timeout");
    let mut rest = Vec::new();
    socket
        .read_to_end(&mut rest)
        .expect("end of file once the starting thread is gone");
    let status = wm.child_mut().wait().expect("wait");
    assert_eq!(
        status.signal(),
        Some(9),
        "the signal that ended the fake WM"
    );
}

#[test]
fn waits_a_fake_wm_whose_parent_is_not_the_test_exits_at_once() {
    // A shell between the test and the fake stands for a parent that
    // ended before the death signal was set: the fake's parent is then not
    // this process. A deaf fake would otherwise live on, and the shell
    // with it, until nextest's limit.
    let command = FakeWmProgram::deaf(vec![version(1, 0)]).command();
    let output = Command::new("/bin/sh")
        .arg("-c")
        .arg(r#""$@"; echo "fake exited $?""#)
        .arg("sh")
        .arg(&command.program)
        .args(&command.args)
        .stdin(Stdio::null())
        .output()
        .expect("run the fake under a shell");
    assert_exit!("the shell that started the fake", 0, &output);
    assert_eq!(
        String::from_utf8(output.stdout).expect("utf-8 output"),
        "fake exited 0\n"
    );
}
