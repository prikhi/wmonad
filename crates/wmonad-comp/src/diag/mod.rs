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
//! first one bumps that one's count instead of adding another, and the
//! entry shows the repeat's texts, the newest. Each
//! diagnostic, a repeat included, also writes one log record at its
//! severity, with the rendered code in its `code` field
//! (`docs/agents/logging.md`).
//!
//! The ring cuts each text of a diagnostic it keeps to [`TEXT_CAP`] bytes
//! as JSON escapes them, ending a cut one in `...`. So the `errors` reply
//! of a full ring always fits the control socket's backlog.

mod own;

use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use tracing::{error, warn};
use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Severity};

pub use own::{
    BuildAt, BuildOutput, build_did_not_start, build_excerpt, build_failed, build_no_result,
    hello_refused, restart_next, shown_path, wm_did_not_start, wm_ended, wm_exited,
};

use crate::clock::Clock;

/// The most diagnostics the ring keeps (ADR 0044).
pub const RING_DIAGNOSTICS: NonZeroUsize = NonZeroUsize::MIN.saturating_add(255);

/// How long after a diagnostic first came a repeat of it bumps its count
/// instead of adding another (ADR 0044, `docs/architecture.md` section 2.4).
pub const REPEAT_WINDOW: Duration = Duration::from_secs(30);

/// The marker that ends a cut text: `docs/agents/ui.md`'s
/// `truncate.marker` default.
pub const CUT_MARKER: &str = "...";

/// The bytes of one kept diagnostic's `errors` entry that are not its
/// five texts: the keys, the code, the severity, the count and the line,
/// with room to spare.
const ENTRY_FIXED: usize = 256;

/// The most bytes each of a kept diagnostic's five texts takes once JSON
/// escapes it: what, next, subject, output and file. A full ring's
/// `errors` reply then fits the control socket's backlog.
pub const TEXT_CAP: usize =
    (crate::control::MAX_BACKLOG / RING_DIAGNOSTICS.get() - ENTRY_FIXED) / 5;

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
    /// The diagnostic: its code, place and subject as it first came, and
    /// the texts of its newest repeat.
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

    /// Raise each of `diagnostics`, in its order, as [`Self::raise`]
    /// raises one.
    pub fn raise_each(&mut self, diagnostics: impl IntoIterator<Item = Diagnostic>) {
        for diagnostic in diagnostics {
            self.raise(diagnostic);
        }
    }

    /// Keep `diagnostic`, and write its log record. A repeat within
    /// [`REPEAT_WINDOW`] of the same diagnostic's first coming bumps that
    /// one's count, and that one's texts become the repeat's: what went
    /// wrong, what to do next and the tool's output. Any other is kept as
    /// the newest, and a full ring drops its oldest to make room.
    pub fn raise(&mut self, mut diagnostic: Diagnostic) {
        cap_texts(&mut diagnostic);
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
            // The entry keeps its place and its first time, and says what
            // the newest repeat says.
            kept.diagnostic.what = diagnostic.what;
            kept.diagnostic.next = diagnostic.next;
            kept.diagnostic.output = diagnostic.output;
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

/// Cut each text of `diagnostic` to [`TEXT_CAP`] escaped bytes.
fn cap_texts(diagnostic: &mut Diagnostic) {
    cut_escaped(&mut diagnostic.what);
    cut_escaped(&mut diagnostic.next);
    for text in [
        diagnostic.subject.as_mut(),
        diagnostic.output.as_mut(),
        diagnostic.location.as_mut().map(|at| &mut at.file),
    ]
    .into_iter()
    .flatten()
    {
        cut_escaped(text);
    }
}

/// The bytes `c` takes in a JSON string: two for a quote, a backslash or
/// a control character with a short escape, six for any other control
/// character, and its UTF-8 bytes for the rest.
pub(crate) const fn escaped_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\0'..='\u{1f}' => 6,
        _ => c.len_utf8(),
    }
}

/// The bytes `text` takes once JSON escapes it.
pub(crate) fn escaped(text: &str) -> usize {
    text.chars().map(escaped_len).sum()
}

/// Cut `text` to whole characters, so that it takes at most [`TEXT_CAP`]
/// bytes once JSON escapes it, [`CUT_MARKER`] included when it is cut.
pub fn cut_escaped(text: &mut String) {
    if escaped(text) > TEXT_CAP {
        *text = start_that_fits(text);
    }
}

/// The start of `text` that fits [`TEXT_CAP`] escaped bytes, whole
/// characters, before [`CUT_MARKER`], which it always ends in: the text
/// goes on past it.
pub(crate) fn start_that_fits(text: &str) -> String {
    let room = TEXT_CAP - escaped(CUT_MARKER);
    let mut taken = 0;
    let mut end = 0;
    for (at, c) in text.char_indices() {
        let len = escaped_len(c);
        if taken + len > room {
            break;
        }
        taken += len;
        end = at + c.len_utf8();
    }
    format!("{}{CUT_MARKER}", text.get(..end).unwrap_or_default())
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
