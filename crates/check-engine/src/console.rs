//! What the engine shows a person: the report on stderr, and clap's help
//! or its refusal of a command line. Only this module writes to them.

use std::io::{self, Write};

/// Write a run's report to stderr. Nothing is left to do when stderr
/// itself is gone, so a failed write is dropped.
#[expect(
    clippy::disallowed_methods,
    reason = "console output: a run's report is the engine's output"
)]
pub(crate) fn report(text: &str) {
    io::stderr().write_all(text.as_bytes()).unwrap_or_default();
}

/// Show what clap says about a command line: the help or version on
/// stdout, or its refusal on stderr. A failed write is dropped, as for the
/// report.
pub(crate) fn command_line(err: &clap::Error) {
    err.print().unwrap_or_default();
}
