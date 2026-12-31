//! Each diagnostic writes one log record at its severity with a `code`
//! field (`docs/agents/logging.md`). A binary of its own, since tracing
//! caches whether a line is wanted across the threads of one binary.

use std::sync::Arc;

use jiff::Timestamp;
use wmonad_comp::clock::Clock;
use wmonad_comp::diag::DiagnosticRing;
use wmonad_comp::log::{Level, Value};
use wmonad_proto::generated::diagnostics::{Code, Diagnostic, Severity};
use wmonad_proto::generated::log::LogLocation as Location;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::log::{capture, field, of_target};

#[test]
fn each_diagnostic_writes_one_record_at_its_severity_with_its_code() {
    let clock: Arc<dyn Clock> = Arc::new(FakeClock::at(Timestamp::UNIX_EPOCH));
    let mut ring = DiagnosticRing::new(clock);
    let error = Diagnostic {
        code: Code::WmExited,
        severity: Severity::Error,
        what: "The WM exited.".to_owned(),
        next: "Fix it.".to_owned(),
        location: Some(Location {
            file: "Config.hs".to_owned(),
            line: 7,
        }),
        subject: Some("keys".to_owned()),
        output: None,
    };
    let warning = Diagnostic {
        code: Code::StepThrew,
        severity: Severity::Warning,
        location: None,
        subject: None,
        ..error.clone()
    };
    let records = capture("warn", || {
        ring.raise(error.clone());
        ring.raise(warning);
        // A repeat bumps a count in the ring, and still writes its record.
        ring.raise(error);
    });
    let drafts = of_target(&records, "comp.diag");
    let seen: Vec<(Level, Option<&Value>)> = drafts
        .iter()
        .map(|draft| (draft.level, field(draft, "code")))
        .collect();
    let code = |text: &str| Value::Text(text.to_owned());
    assert_eq!(
        seen,
        vec![
            (Level::Error, Some(&code("WMONAD-0001"))),
            (Level::Warn, Some(&code("WMONAD-0000"))),
            (Level::Error, Some(&code("WMONAD-0001"))),
        ]
    );
    let first = drafts.first().copied();
    let named = |name: &str| first.and_then(|draft| field(draft, name)).cloned();
    assert_eq!(named("what"), Some(code("The WM exited.")));
    assert_eq!(named("next"), Some(code("Fix it.")));
    assert_eq!(named("subject"), Some(code("keys")));
    assert_eq!(named("file"), Some(code("Config.hs")));
    assert_eq!(named("line"), Some(Value::Uint(7)));
}
