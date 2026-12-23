//! What `wmonad-compositor` shows a person outside a session: its
//! versions. Everything else it says goes through the log. Only this module
//! writes to stdout.

use std::io::{self, Write};

/// Write `text` and a newline to stdout.
///
/// # Errors
///
/// Fails when stdout cannot be written.
#[expect(
    clippy::disallowed_methods,
    reason = "the version line is the compositor's output"
)]
pub(crate) fn show_line(text: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.write_all(b"\n")
}
