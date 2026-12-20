//! The real compositor binary, headless, ended by a quit request on its
//! control socket.

use std::error::Error;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};

/// The log line that says where the control socket listens.
const LISTENING: &str = "control socket listening";

/// A running compositor, killed if the test ends before it exits.
struct Running(Option<Child>);

impl Running {
    fn wait(&mut self) -> std::io::Result<ExitStatus> {
        match self.0.take() {
            Some(mut child) => child.wait(),
            None => Err(std::io::Error::other("already waited for")),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[test]
fn control_quit_ends_the_session_and_removes_the_socket() -> Result<(), Box<dyn Error>> {
    let runtime = tempfile::tempdir()?;
    let mut child = Command::new(env!("CARGO_BIN_EXE_wmonad-compositor"))
        .args(["--headless", "1"])
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("WMONAD_LOG", "info")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let stderr = child.stderr.take().ok_or("no stderr pipe")?;
    let mut running = Running(Some(child));
    let mut log = BufReader::new(stderr);

    // Wait for the readiness line, then take the path from it.
    let mut line = String::new();
    while !line.contains(LISTENING) {
        line.clear();
        let read = log.read_line(&mut line)?;
        assert_ne!(read, 0, "the compositor stopped before it listened");
    }
    let path: PathBuf = line
        .split("path=")
        .nth(1)
        .ok_or("the line names no path")?
        .trim()
        .into();
    assert!(path.starts_with(runtime.path().join("wmonad")), "{line}");

    let mut control = UnixStream::connect(&path)?;
    control.write_all(b"{\"request\":\"quit\"}\n")?;
    let mut reply = String::new();
    BufReader::new(&control).read_line(&mut reply)?;
    assert_eq!(reply.trim(), r#"{"reply":"quit"}"#);

    let status = running.wait()?;
    assert!(status.success(), "{status}");
    assert!(!path.exists(), "the socket is removed on exit");
    Ok(())
}
