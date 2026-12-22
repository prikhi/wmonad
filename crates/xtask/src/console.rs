//! What `xtask` shows a person: each check's report on stderr, and the
//! mutation run's tally and a question's answer on stdout. Only this
//! module writes to them.

use std::io::{self, Write};

/// Write a check's report to stderr. Nothing is left to do when stderr
/// itself is gone, so a failed write is dropped.
#[expect(
    clippy::disallowed_methods,
    reason = "a check's report is xtask's output"
)]
pub(crate) fn report(text: &str) {
    io::stderr().write_all(text.as_bytes()).unwrap_or_default();
}

/// Write a tally to stdout.
///
/// # Errors
///
/// Fails when stdout cannot be written.
#[expect(
    clippy::disallowed_methods,
    reason = "the mutation tally is xtask's output"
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
    reason = "a question's answer is xtask's output"
)]
pub(crate) fn answer(text: &str) -> io::Result<()> {
    io::stdout().write_all(text.as_bytes())
}
