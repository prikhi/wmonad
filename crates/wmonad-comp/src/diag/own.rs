//! The diagnostics the compositor raises itself, each with its code from
//! the schema.

use std::process::ExitStatus;

use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Severity};
use wmonad_proto::generated::session::HelloRefused;

/// The error diagnostic for a joined WM that exited when the supervisor
/// did not ask it to, with how it exited.
#[must_use]
pub fn wm_exited(status: ExitStatus) -> Diagnostic {
    Diagnostic {
        code: Code::WmExited,
        severity: Severity::Error,
        what: format!("The WM exited while it ran ({status})."),
        next: "wmonad starts it again, up to three times in 30 s. Run wmonad log --last 300 to see why it exited, fix the cause, then press mod+q.".to_owned(),
        location: None,
        subject: None,
        output: None,
    }
}

/// The error diagnostic for a WM whose hello the compositor refused, with
/// the reason the refusal gave the WM.
#[must_use]
pub fn hello_refused(refused: &HelloRefused) -> Diagnostic {
    Diagnostic {
        code: Code::HelloRefused,
        severity: Severity::Error,
        what: format!("The compositor refused the WM: {}", refused.reason),
        next: "Rebuild the config with the wmonad library that came with this compositor, then press mod+q.".to_owned(),
        location: None,
        subject: None,
        output: None,
    }
}
