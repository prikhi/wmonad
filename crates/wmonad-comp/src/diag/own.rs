//! The diagnostics the compositor raises itself, each with its code from
//! the schema.

use std::process::ExitStatus;

use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Severity};

use crate::wm::hello::refusal_advice;
use crate::wm::supervisor::{NotStarted, RestartPolicy};

/// The error diagnostic for a joined WM that exited when neither a
/// restart nor the compositor ended it, with how it exited. `policy` is
/// the supervisor's, whose next step the diagnostic names.
#[must_use]
pub fn wm_exited(status: ExitStatus, policy: RestartPolicy) -> Diagnostic {
    failed(
        Code::WmExited,
        format!("The WM exited while it ran ({status})."),
        policy,
    )
}

/// The error diagnostic for a WM that failed before it joined, naming its
/// program and why, with the supervisor's `policy`.
#[must_use]
pub fn wm_did_not_start(failed_start: &NotStarted, policy: RestartPolicy) -> Diagnostic {
    failed(
        Code::WmDidNotStart,
        format!(
            "The WM {} did not start: {}.",
            failed_start.program, failed_start.why
        ),
        policy,
    )
}

/// The error diagnostic for a joined WM that the compositor ended because
/// of what it saw in the WM's session, with what it saw, and the
/// supervisor's `policy`.
#[must_use]
pub fn wm_ended(saw: &str, policy: RestartPolicy) -> Diagnostic {
    failed(
        Code::WmEnded,
        format!("The compositor stopped the WM, because {saw}."),
        policy,
    )
}

/// The error diagnostic for a WM whose hello the compositor refused, with
/// what the two sides speak.
///
/// Its next step is the refusal's own advice to the WM, which names
/// `restart`, this session's restart chord, when one is reserved.
#[must_use]
pub fn hello_refused(mismatch: &str, restart: Option<&str>) -> Diagnostic {
    Diagnostic {
        code: Code::HelloRefused,
        severity: Severity::Error,
        what: format!("The compositor refused the WM: {mismatch}"),
        next: refusal_advice(restart),
        location: None,
        subject: None,
        output: None,
    }
}

/// An error diagnostic of `code` for a WM that failed, saying `what`,
/// whose next step is what the supervisor does under `policy`.
fn failed(code: Code, what: String, policy: RestartPolicy) -> Diagnostic {
    Diagnostic {
        code,
        severity: Severity::Error,
        what,
        next: restart_next(policy),
        location: None,
        subject: None,
        output: None,
    }
}

/// What the supervisor does after a WM fails, read from its `policy`, and
/// what the user does next.
#[must_use]
pub fn restart_next(policy: RestartPolicy) -> String {
    format!(
        "wmonad starts the WM again until it fails {} times within {} s, then stops starting it. Run wmonad log --last 300 to see why, fix the cause, then press mod+q.",
        policy.failures,
        policy.within.as_secs()
    )
}
