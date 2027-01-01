//! What `xtask` shows a person on stdout: the mutation run's tally and a
//! question's answer. The engine shows the reports and the command line's
//! errors. Only this module writes to stdout.

use std::io::{self, Write};

/// Write a tally to stdout.
///
/// # Errors
///
/// Fails when stdout cannot be written.
#[expect(
    clippy::disallowed_methods,
    reason = "console output: the mutation tally is xtask's output"
)]
pub(crate) fn tally(text: &str) -> io::Result<()> {
    io::stdout().write_all(text.as_bytes())
}

/// Write the answer to a question, such as `yes`, to stdout, for a script
/// to read.
///
/// # Errors
///
/// Fails when stdout cannot be written.
#[expect(
    clippy::disallowed_methods,
    reason = "console output: a question's answer is xtask's output"
)]
pub(crate) fn answer(text: &str) -> io::Result<()> {
    io::stdout().write_all(text.as_bytes())
}
