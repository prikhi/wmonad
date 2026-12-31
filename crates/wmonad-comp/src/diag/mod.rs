//! The compositor's diagnostic ring (`docs/adr/0044-diagnostics-carry-a-code-from-the-schema-and-live-in-a-compositor-ring.md`;
//! `docs/architecture.md`, section 9).
//!
//! A diagnostic is a failure a user must see: a stable code from the
//! schema, what went wrong and what to do next. The WM sends its own in its
//! cycles' answers, and the compositor raises its own, such as a WM that
//! exits or a hello it refuses. Both land in one ring, which the compositor
//! keeps beside the log hub's ring and across WM restarts, and which
//! `wmonad msg errors` lists.
//!
//! The ring keeps at most [`RING_DIAGNOSTICS`]. It drops the oldest and
//! counts each drop. Two diagnostics are the same when their code,
//! location and subject agree: a repeat within [`REPEAT_WINDOW`] of the
//! first one bumps that one's count instead of adding another. Each
//! diagnostic, a repeat included, also writes one log record at its
//! severity, with the rendered code in its `code` field
//! (`docs/agents/logging.md`).

mod own;

use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use tracing::{error, warn};
use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Severity};

pub use own::{hello_refused, wm_exited};

use crate::clock::Clock;

/// The most diagnostics the ring keeps (ADR 0044).
pub const RING_DIAGNOSTICS: NonZeroUsize = NonZeroUsize::MIN.saturating_add(255);

/// How long after a diagnostic first came a repeat of it bumps its count
/// instead of adding another (ADR 0044, `docs/architecture.md` section 2.4).
pub const REPEAT_WINDOW: Duration = Duration::from_secs(30);

/// A code as a user sees it: `WMONAD-` and its number, padded to four
/// digits, such as `WMONAD-0002`. A number of five digits or more shows
/// whole.
#[must_use]
pub fn render_code(code: Code) -> String {
    format!("WMONAD-{:04}", code.number())
}

/// One diagnostic the ring keeps, and how many times it came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// The diagnostic, as it first came.
    pub diagnostic: Diagnostic,
    /// How many times it came, its repeats within [`REPEAT_WINDOW`]
    /// included: 1 or more.
    pub count: u64,
    /// When it first came, on the compositor's monotonic clock.
    pub first: Duration,
}

/// The diagnostics the compositor keeps, oldest first, and how many it
/// dropped.
pub struct DiagnosticRing {
    kept: VecDeque<Kept>,
    dropped: u64,
    cap: NonZeroUsize,
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for DiagnosticRing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiagnosticRing")
            .field("kept", &self.kept)
            .field("dropped", &self.dropped)
            .field("cap", &self.cap)
            .finish_non_exhaustive()
    }
}

impl DiagnosticRing {
    /// An empty ring of [`RING_DIAGNOSTICS`], timed on `clock`, the
    /// compositor's one clock.
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self::with_cap(clock, RING_DIAGNOSTICS)
    }

    /// An empty ring that keeps at most `cap` diagnostics.
    #[must_use]
    pub fn with_cap(clock: Arc<dyn Clock>, cap: NonZeroUsize) -> Self {
        Self {
            kept: VecDeque::new(),
            dropped: 0,
            cap,
            clock,
        }
    }

    /// Keep `diagnostic`, and write its log record. A repeat within
    /// [`REPEAT_WINDOW`] of the same diagnostic's first coming bumps that
    /// one's count. Any other is kept as the newest, and a full ring drops
    /// its oldest to make room.
    pub fn raise(&mut self, diagnostic: Diagnostic) {
        log_record(&diagnostic);
        let now = self.clock.mono();
        let repeat = self
            .kept
            .iter_mut()
            .rev()
            .find(|kept| same(&kept.diagnostic, &diagnostic))
            .filter(|kept| now.saturating_sub(kept.first) < REPEAT_WINDOW);
        if let Some(kept) = repeat {
            kept.count = kept.count.saturating_add(1);
            return;
        }
        if self.kept.len() >= self.cap.get() {
            self.kept.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.kept.push_back(Kept {
            diagnostic,
            count: 1,
            first: now,
        });
    }

    /// The diagnostics kept, oldest first.
    pub fn kept(&self) -> impl Iterator<Item = &Kept> {
        self.kept.iter()
    }

    /// How many diagnostics the ring dropped to make room.
    #[must_use]
    pub const fn dropped(&self) -> u64 {
        self.dropped
    }
}

/// Whether two diagnostics are the same one: their code, location and
/// subject agree.
fn same(a: &Diagnostic, b: &Diagnostic) -> bool {
    a.code == b.code && a.location == b.location && a.subject == b.subject
}

/// Write the one log record of `diagnostic`, at its severity, with its
/// code, what went wrong and what to do next as fields.
fn log_record(diagnostic: &Diagnostic) {
    let code = render_code(diagnostic.code);
    let what = diagnostic.what.as_str();
    let next = diagnostic.next.as_str();
    let subject = diagnostic.subject.as_deref();
    let file = diagnostic.location.as_ref().map(|at| at.file.as_str());
    let line = diagnostic.location.as_ref().map(|at| at.line);
    match diagnostic.severity {
        Severity::Error => error!(code, what, next, subject, file, line, "a diagnostic"),
        Severity::Warning => warn!(code, what, next, subject, file, line, "a diagnostic"),
    }
}
