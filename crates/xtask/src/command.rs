//! Running the programs a check calls.

use std::io;
use std::process::Command;

use thiserror::Error;

/// A program could not start, or it exited with a failure. Either way the
/// message is the reason alone: the caller says which program it ran.
#[derive(Debug, Error)]
pub(crate) enum RunError {
    /// The program could not start.
    #[error("{0}")]
    Start(io::Error),
    /// The program exited with a failure; what it printed on stderr,
    /// trimmed.
    #[error("{0}")]
    Failed(String),
}

/// Run `command` and return what it printed on stdout.
///
/// # Errors
///
/// Fails when the program cannot start or exits with a failure.
pub(crate) fn stdout(command: &mut Command) -> Result<String, RunError> {
    let out = command.output().map_err(RunError::Start)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(RunError::Failed(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Result<String, RunError> {
        stdout(Command::new("sh").args(["-c", script]))
    }

    #[test]
    fn a_success_gives_what_it_printed_on_stdout() {
        assert_eq!(sh("echo out; echo err >&2").unwrap(), "out\n");
    }

    #[test]
    fn a_failure_gives_its_trimmed_stderr() {
        let err = sh("echo out; echo '  why  ' >&2; exit 3").unwrap_err();
        assert!(
            matches!(&err, RunError::Failed(why) if why == "why"),
            "{err:?}"
        );
        assert_eq!(err.to_string(), "why");
    }

    #[test]
    fn a_program_that_cannot_start_is_an_error() {
        let err = stdout(&mut Command::new("/nonexistent/program")).unwrap_err();
        assert!(matches!(&err, RunError::Start(e) if e.kind() == io::ErrorKind::NotFound));
    }
}
