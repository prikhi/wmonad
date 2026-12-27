//! What `wmonad-compositor` shows a person outside a session: its
//! versions, its help, a refused command line, and the session log that
//! `wmonad log` reads. Everything else
//! it says goes through the log. Only this module writes to stdout, and to
//! stderr outside the log.

use std::io::{self, IsTerminal as _, Write};

/// Write `text` and a newline to stdout.
///
/// # Errors
///
/// Fails when stdout cannot be written.
#[expect(
    clippy::disallowed_methods,
    reason = "the version line and the help are the compositor's output"
)]
pub(crate) fn show_line(text: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.write_all(b"\n")
}

/// Run `write` on stdout, and whether stdout is a terminal, which decides
/// the color of `wmonad log`'s text.
#[expect(
    clippy::disallowed_methods,
    reason = "the session log is the output of wmonad log"
)]
pub(crate) fn with_stdout<T>(write: impl FnOnce(&mut io::StdoutLock<'static>, bool) -> T) -> T {
    let stdout = io::stdout();
    let is_terminal = stdout.is_terminal();
    write(&mut stdout.lock(), is_terminal)
}

/// Write `text` and a newline to stderr, for what the compositor says
/// before or without a log of its own: a refused command line, and
/// `wmonad log`'s errors and notes.
#[expect(
    clippy::disallowed_methods,
    reason = "a refused command line and wmonad log's errors and notes are their output"
)]
pub(crate) fn show_error(text: &str) {
    let mut err = io::stderr().lock();
    match err
        .write_all(text.as_bytes())
        .and_then(|()| err.write_all(b"\n"))
    {
        // Nothing is left to tell a person whose stderr cannot be written.
        Ok(()) | Err(_) => {}
    }
}
