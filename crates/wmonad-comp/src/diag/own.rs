//! The diagnostics the compositor raises itself, each with its code from
//! the schema.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::process::ExitStatus;

use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Severity};
use wmonad_proto::generated::log::LogLocation;

use super::{CUT_MARKER, TEXT_CAP, cut_escaped, escaped, escaped_len, start_that_fits};
use crate::wm::hello::refusal_advice;
use crate::wm::rebuild::BuildFailure;
use crate::wm::supervisor::{NotStarted, RestartPolicy};

/// The error diagnostic for a joined WM that exited when neither a
/// restart nor the compositor ended it, with how it exited.
///
/// `policy` is the supervisor's, whose next step the diagnostic names,
/// and `restart` is the session's restart chord, if it has one to show.
#[must_use]
pub fn wm_exited(status: ExitStatus, policy: RestartPolicy, restart: Option<&str>) -> Diagnostic {
    failed(
        Code::WmExited,
        format!("The WM exited while it ran ({status})."),
        restart_next(policy, restart),
    )
}

/// The error diagnostic for a WM that failed before it joined, naming its
/// program and why, with the supervisor's `policy` and the session's
/// `restart` chord.
#[must_use]
pub fn wm_did_not_start(
    failed_start: &NotStarted,
    policy: RestartPolicy,
    restart: Option<&str>,
) -> Diagnostic {
    failed(
        Code::WmDidNotStart,
        format!(
            "The WM {} did not start: {}.",
            failed_start.program, failed_start.why
        ),
        restart_next(policy, restart),
    )
}

/// The error diagnostic for a joined WM that the compositor ended because
/// of what it saw in the WM's session, with what it saw, the
/// supervisor's `policy` and the session's `restart` chord.
#[must_use]
pub fn wm_ended(saw: &str, policy: RestartPolicy, restart: Option<&str>) -> Diagnostic {
    failed(
        Code::WmEnded,
        format!("The compositor stopped the WM, because {saw}."),
        restart_next(policy, restart),
    )
}

/// The error diagnostic for a WM whose hello the compositor refused, with
/// what the two sides speak.
///
/// Its next step is the refusal's own advice to the WM, which names
/// `restart`, the session's restart chord, when it has one to show.
#[must_use]
pub fn hello_refused(mismatch: &str, restart: Option<&str>) -> Diagnostic {
    failed(
        Code::HelloRefused,
        format!("The compositor refused the WM: {mismatch}"),
        refusal_advice(restart),
    )
}

/// An error diagnostic of `code` for a WM that failed, saying `what`,
/// with the next step `next`.
const fn failed(code: Code, what: String, next: String) -> Diagnostic {
    Diagnostic {
        code,
        severity: Severity::Error,
        what,
        next,
        location: None,
        subject: None,
        output: None,
    }
}

/// What the supervisor does after a WM fails, read from its `policy`, and
/// what the user does next: press `restart`, the session's restart
/// chord, or restart the session when it has none to show.
#[must_use]
pub fn restart_next(policy: RestartPolicy, restart: Option<&str>) -> String {
    format!(
        "wmonad starts the WM again until it fails {} times within {} s, then stops starting it. Run wmonad log --last 300 to see why, fix the cause, then {}.",
        policy.failures,
        policy.within.as_secs(),
        restart_step(restart)
    )
}

/// The step that rebuilds the config and restarts the WM: press
/// `restart`, the session's restart chord, or restart the session when
/// it has none to show.
fn restart_step(restart: Option<&str>) -> String {
    restart.map_or_else(
        || "restart the session".to_owned(),
        |chord| format!("press {chord}"),
    )
}

/// When a build that failed is reported: the rebuild on mod+q, or the
/// session's start, where no WM was running yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildAt {
    /// A rebuild on mod+q: the WM that runs keeps running.
    Rebuild,
    /// The session's start: the last WM that built starts.
    Start,
}

/// The error diagnostic for a build that failed, of the code of its
/// `failure`, with the front door's `message`.
///
/// Its next step names `restart`, the session's restart chord, if it
/// has one to show. At the session's start, `what` says the last WM
/// that built starts, since no WM was running yet; on mod+q it says
/// the WM that runs keeps running.
///
/// A build keeps its log when its step failed, its steps left no WM
/// binary or the new WM's check failed. Then `log` is the kept log's path as the user reads it, and
/// `output` is what was read of the log. The diagnostic names the path. It
/// carries the excerpt that [`BuildOutput::excerpt`] gives, at the place of
/// the first GHC error.
#[must_use]
pub fn build_failed(
    failure: BuildFailure,
    message: &str,
    log: Option<&str>,
    output: Option<&BuildOutput>,
    restart: Option<&str>,
    at: BuildAt,
) -> Diagnostic {
    let (code, beginning, fix) = match failure {
        BuildFailure::StepFailed => (
            Code::BuildStepFailed,
            "The config's build failed",
            "Fix the first error in the build's output",
        ),
        BuildFailure::LeftNoWm => (
            Code::BuildLeftNoWm,
            "The config's build made no WM",
            "Make the build leave the WM where the message says",
        ),
        BuildFailure::ToolMissing => (
            Code::BuildToolMissing,
            "The config could not build",
            "Install the tool the message names, or change how the config folder builds as it says",
        ),
        BuildFailure::CannotWrite => (
            Code::BuildCannotWrite,
            "The config could not build",
            "Make room on the disk, or let wmonad write the folder the message names",
        ),
        BuildFailure::CheckFoundErrors => (
            Code::BuildCheckFailed,
            "The new WM's check of its config found errors, but the compositor could not read them",
            "Run wmonad build in a terminal to see each error, and fix them",
        ),
        BuildFailure::CheckUnreadable => (
            Code::BuildCheckFailed,
            "The new WM's check of its config wrote a report that wmonad could not read",
            "Build the config with the same wmonad version as the wmonad command, since another version's report may not read",
        ),
        BuildFailure::CheckGaveNoReport => (
            Code::BuildCheckFailed,
            "The new WM's check of its config ended without a report",
            "Run wmonad build in a terminal to see how the check ends, and fix the cause",
        ),
        BuildFailure::CheckTimedOut => (
            Code::BuildCheckTimedOut,
            "The new WM's check of its config did not finish in time, so wmonad stopped it",
            "Look for a config value that never ends, such as a list without end, or a main that waits before it calls wmonad, and fix it",
        ),
    };
    let ending = match at {
        BuildAt::Rebuild => "the WM that runs keeps running",
        BuildAt::Start => "the last WM that built starts",
    };
    // A check that ran out of time says already what wmonad did to it.
    let what = match failure {
        BuildFailure::CheckTimedOut => format!("{beginning}, and {ending}"),
        _ => format!("{beginning}, so {ending}"),
    };
    let again = build_again(fix, restart);
    let next = match log {
        Some(log) => format!("{again} The build's whole output is in {log}."),
        None => again,
    };
    let (excerpt, location) = output.map_or((None, None), |output| {
        let (excerpt, location) = output.excerpt();
        (
            Some(excerpt).filter(|excerpt| !excerpt.is_empty()),
            location,
        )
    });
    Diagnostic {
        code,
        severity: Severity::Error,
        what: format!("{what}: {message}"),
        next,
        location,
        subject: None,
        output: excerpt,
    }
}

/// The step that builds the config again after `fix`: press `restart`,
/// the session's restart chord, or restart the session when it has none
/// to show.
fn build_again(fix: &str, restart: Option<&str>) -> String {
    format!("{fix}, then {} to build again.", restart_step(restart))
}

/// The error diagnostic for a build on mod+q that ended without saying how
/// it went, with how it exited, if it was reaped, and the session's
/// `restart` chord.
#[must_use]
pub fn build_no_result(status: Option<ExitStatus>, restart: Option<&str>) -> Diagnostic {
    let ended = status.map_or_else(
        || "and it could not be reaped".to_owned(),
        |status| format!("and it ended with {status}"),
    );
    Diagnostic {
        code: Code::BuildNoResult,
        severity: Severity::Error,
        what: format!(
            "The config's build said nothing of how it went, {ended}, so the WM that runs keeps running."
        ),
        next: format!(
            "{} Run wmonad log --last 300 to see what it printed here.",
            build_again(
                "Run wmonad build in a terminal to see what it says",
                restart
            )
        ),
        location: None,
        subject: None,
        output: None,
    }
}

/// The error diagnostic for a build on mod+q that could not start, for
/// the reason `why`, with the session's `restart` chord.
#[must_use]
pub fn build_did_not_start(why: &str, restart: Option<&str>) -> Diagnostic {
    Diagnostic {
        code: Code::BuildDidNotStart,
        severity: Severity::Error,
        what: format!(
            "The config's build could not start, so the WM that runs keeps running: {why}."
        ),
        next: build_again(
            "Check that the wmonad program that started this session is still installed",
            restart,
        ),
        location: None,
        subject: None,
        output: None,
    }
}

/// `path` as a user reads it: under the `home` folder, with `~` for it
/// (`docs/agents/ui.md`, `paths.home`).
#[must_use]
pub fn shown_path(path: &str, home: Option<&OsStr>) -> String {
    let home = home
        .map(OsStr::as_bytes)
        .filter(|home| !home.is_empty())
        .and_then(|home| std::str::from_utf8(home).ok())
        .map(|home| home.trim_end_matches('/'));
    match home {
        Some(home) if path == home => "~".to_owned(),
        Some(home) => path
            .strip_prefix(home)
            .filter(|rest| rest.starts_with('/'))
            .map_or_else(|| path.to_owned(), |rest| format!("~{rest}")),
        None => path.to_owned(),
    }
}

/// What marks a line where GHC begins an error: `FILE:LINE:COL: error:`.
const GHC_ERROR: &str = ": error:";

/// What the compositor read of a failed build's log: its start, and its
/// end when the log is longer than two reads of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildOutput {
    /// The log's first bytes, the whole log when it is short.
    pub head: String,
    /// The log's last bytes, from a whole line, when the log is longer
    /// than the head.
    pub tail: Option<String>,
}

impl BuildOutput {
    /// A log read whole.
    #[must_use]
    pub const fn whole(text: String) -> Self {
        Self {
            head: text,
            tail: None,
        }
    }

    /// The excerpt of the output that a diagnostic carries, and the place
    /// of its first GHC error, as [`build_excerpt`] gives them. The first
    /// error is looked for in the head, then in the tail, and a log with no
    /// GHC error gives the tail's last lines.
    #[must_use]
    pub fn excerpt(&self) -> (String, Option<LogLocation>) {
        let head: Vec<&str> = self.head.lines().collect();
        // A head with a tail after it stops at its read's end.
        let cut = self.tail.is_some();
        if let Some(excerpt) = from_first_error(&head, cut) {
            return excerpt;
        }
        let tail: Vec<&str> = self
            .tail
            .as_deref()
            .map_or_default(|tail| tail.lines().collect());
        let last = if self.tail.is_some() { &tail } else { &head };
        from_first_error(last, false)
            .unwrap_or_else(|| (lines_that_fit(last, End::Head, cut), None))
    }
}

/// The excerpt from the first GHC error of `lines`, and its place, if
/// the lines hold one. With `more`, the log goes on past the last line.
fn from_first_error(lines: &[&str], more: bool) -> Option<(String, Option<LogLocation>)> {
    let first = lines.iter().position(|line| is_ghc_error(line))?;
    Some((
        lines_that_fit(lines.get(first..).unwrap_or_default(), End::Tail, more),
        lines.get(first).and_then(|line| error_place(line)),
    ))
}

/// The excerpt of a build's `output` that a diagnostic carries, and the
/// place of its first GHC error, if GHC named one.
///
/// The excerpt takes at most [`TEXT_CAP`] bytes once JSON escapes it. It
/// starts at the first error, and
/// keeps whole lines: the first error stays whole where it fits. Output
/// with no GHC error keeps its last lines, since a tool says why it failed
/// last. A cut excerpt shows [`CUT_MARKER`] on a line of its own where its
/// lines were cut. A last line longer than the cut keeps its end, with the
/// marker at its front.
#[must_use]
pub fn build_excerpt(output: &str) -> (String, Option<LogLocation>) {
    BuildOutput::whole(output.to_owned()).excerpt()
}

/// Which end of the lines an excerpt cuts.
#[derive(Clone, Copy)]
enum End {
    /// The first lines go.
    Head,
    /// The last lines go.
    Tail,
}

/// Whether `line` starts a GHC error: not indented, with its mark.
fn is_ghc_error(line: &str) -> bool {
    !line.starts_with(char::is_whitespace) && line.contains(GHC_ERROR)
}

/// The file and line that GHC's error line names, as in
/// `wmonad.hs:3:17: error:` or `wmonad.hs:(3,17)-(4,2): error:`.
fn error_place(error: &str) -> Option<LogLocation> {
    let (head, _) = error.split_once(GHC_ERROR)?;
    let (file, rest) = head.split_once(':')?;
    let digits: String = rest
        .trim_start_matches('(')
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let line = digits.parse().ok()?;
    (!file.is_empty()).then(|| LogLocation {
        file: file.to_owned(),
        line,
    })
}

/// `lines` joined by newlines when they fit [`TEXT_CAP`] escaped bytes,
/// without the blank lines at their end. Else the whole lines from the end
/// that is kept that fit with [`CUT_MARKER`] on a line of its own at
/// `cut`. With `more`, the log goes on past `cut`'s end of the lines, so
/// the marker is there even when every line fits. When not even one line
/// fits, the one line next to the cut is cut at a character: the first
/// line keeps its start, the last its end.
fn lines_that_fit(lines: &[&str], cut: End, more: bool) -> String {
    let shown = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(0, |last| last + 1);
    let lines = lines.get(..shown).unwrap_or_default();
    let whole = lines.join("\n");
    if !more && escaped(&whole) <= TEXT_CAP {
        return whole;
    }
    // Each kept line takes the two escaped bytes of one newline: the
    // newlines between the lines, and the one beside the marker.
    let room = TEXT_CAP - escaped(CUT_MARKER);
    let mut taken = 0;
    let mut kept = 0;
    let ordered: Box<dyn Iterator<Item = &&str>> = match cut {
        End::Tail => Box::new(lines.iter()),
        End::Head => Box::new(lines.iter().rev()),
    };
    for line in ordered {
        let len = escaped(line) + 2;
        if taken + len > room {
            break;
        }
        taken += len;
        kept += 1;
    }
    if kept == 0 {
        return match cut {
            End::Tail if more => start_that_fits(&whole),
            End::Tail => {
                let mut text = whole;
                cut_escaped(&mut text);
                text
            }
            End::Head => end_that_fits(lines.last().copied().unwrap_or_default()),
        };
    }
    match cut {
        End::Tail => format!("{}\n{CUT_MARKER}", lines[..kept].join("\n")),
        End::Head => format!("{CUT_MARKER}\n{}", lines[lines.len() - kept..].join("\n")),
    }
}

/// The end of `text` that fits [`TEXT_CAP`] escaped bytes, whole
/// characters, after [`CUT_MARKER`].
fn end_that_fits(text: &str) -> String {
    let room = TEXT_CAP - escaped(CUT_MARKER);
    let mut taken = 0;
    let mut start = text.len();
    for (at, c) in text.char_indices().rev() {
        let len = escaped_len(c);
        if taken + len > room {
            break;
        }
        taken += len;
        start = at;
    }
    format!("{CUT_MARKER}{}", text.get(start..).unwrap_or_default())
}
