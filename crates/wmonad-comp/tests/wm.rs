//! The WM child gets its socket as stdin: it can talk on it both ways, the
//! compositor sees end of file when it exits, and no later child holds the
//! compositor's end.

#![expect(
    clippy::expect_used,
    reason = "the test's helpers are test code and should fail loudly"
)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::process::{Command, Stdio};
use std::time::Duration;

use wmonad_comp::wm::Wm;

/// How long a read on the WM's socket may wait for the shell child.
const READ_WAIT: Duration = Duration::from_secs(5);

/// What `/proc` shows for an fd of this process, such as `socket:[1234]`.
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
fn child_fd_links(stdin: Stdio) -> Vec<String> {
    let output = Command::new("/bin/sh")
        .args([
            "-c",
            r#"for f in /proc/$$/fd/*; do readlink "$f" || :; done"#,
        ])
        .stdin(stdin)
        .output()
        .expect("run the listing child");
    assert!(output.status.success(), "listing child failed: {output:?}");
    String::from_utf8(output.stdout)
        .expect("utf-8 listing")
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn waits_wm_talks_over_its_stdin_socket() {
    // The child reads a line from fd 0, and writes back to fd 0 what it
    // read and what kind of file fd 0 is.
    let script = r#"read line; printf 'got %s on a %s\n' "$line" "$(readlink /proc/$$/fd/0 | cut -d: -f1)" >&0"#;
    let mut wm = Wm::spawn("/bin/sh", ["-c", script]).expect("spawn the WM");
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
    assert!(wm.child_mut().wait().expect("wait").success());
}

#[test]
fn waits_later_children_do_not_inherit_the_compositor_end() {
    let mut wm = Wm::spawn("/bin/sh", ["-c", "read line"]).expect("spawn the WM");
    let ours = fd_link(wm.socket());
    assert!(ours.starts_with("socket:["), "unexpected link {ours}");

    // Positive control: a child given the compositor's end does list it.
    let given = OwnedFd::from(wm.socket().try_clone().expect("clone"));
    let with_it = child_fd_links(Stdio::from(given));
    assert!(with_it.contains(&ours), "{ours} missing from {with_it:?}");

    let without_it = child_fd_links(Stdio::null());
    assert!(
        !without_it.contains(&ours),
        "{ours} leaked into {without_it:?}"
    );

    let mut socket = wm.socket();
    socket.write_all(b"\n").expect("let the WM finish");
    assert!(wm.child_mut().wait().expect("wait").success());
}
