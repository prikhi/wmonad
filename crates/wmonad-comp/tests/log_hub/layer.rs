//! The tracing layer.

use test_assert::{assert_ends_with, assert_len, assert_one, assert_some, assert_that};
use wmonad_comp::log::{Level, Process, Value};

use wmonad_test_support::log::capture;

#[test]
fn an_event_becomes_a_record() {
    let ring = capture("debug", || {
        tracing::debug!(win = 42_u64, delta = -1_i64, ok = true, name = "x y", shown = ?Some(3), "mapped");
    });
    let record = assert_one!("the records of one event", &ring);
    let d = record.draft();
    assert_eq!(record.process(), Process::Comp);
    assert_eq!(d.level, Level::Debug);
    assert_eq!(d.message, "mapped");
    // This test crate is not a wmonad crate, so it maps like any other.
    assert_eq!(d.target.as_str(), "smithay.log_hub.layer");
    assert_eq!(
        d.fields,
        [
            ("win".to_owned(), Value::Uint(42)),
            ("delta".to_owned(), Value::Int(-1)),
            ("ok".to_owned(), Value::Bool(true)),
            ("name".to_owned(), Value::Text("x y".to_owned())),
            ("shown".to_owned(), Value::Text("Some(3)".to_owned())),
        ]
    );
    let location = assert_some!("the record's location", d.location.as_ref());
    assert_ends_with!(
        "the file of the record's location",
        "layer.rs",
        &location.file
    );
    assert_that!(
        "the line of the record's location",
        "a line above 0",
        &location.line,
        |line| *line > 0
    );
}

#[test]
fn a_filtered_event_never_reaches_the_hub() {
    let ring = capture("info", || {
        tracing::debug!("hidden");
        tracing::info!("shown");
    });
    let shown = assert_one!("the records the filter let through", &ring);
    assert_eq!(shown.draft().message, "shown");
}

#[test]
fn a_log_crate_event_keeps_its_origin() {
    tracing_log::LogTracer::init().unwrap();
    let ring = capture("debug", || {
        log::warn!(target: "calloop::sources", "slow source {}", 7);
    });
    let d = assert_one!("the records of one event of the log crate", &ring).draft();
    assert_eq!(d.level, Level::Warn);
    assert_eq!(d.message, "slow source 7");
    // The module path of the code that logged, not the `log` target.
    assert_eq!(d.target.as_str(), "smithay.log_hub.layer");
    assert_len!("the record's fields", 0, &d.fields);
    let location = assert_some!("the record's location", d.location.as_ref());
    assert_ends_with!(
        "the file of the record's location",
        "layer.rs",
        &location.file
    );
}

/// The event id and the windows of the one record `body` makes.
#[track_caller]
fn ids_of(body: impl FnOnce()) -> (Option<u64>, Vec<u64>) {
    let ring = capture("debug", body);
    let d = assert_one!("the records of one event", &ring).draft();
    (d.event, d.windows.clone())
}

#[test]
fn a_record_gets_its_cycle_and_windows_from_its_spans() {
    let ids = ids_of(|| {
        let _cycle = tracing::info_span!("manage", event = 7_u64).entered();
        let _outer = tracing::info_span!("window", win = 3_u64).entered();
        let _inner = tracing::info_span!("window", win = 4_u64).entered();
        tracing::debug!("laid out");
    });
    assert_eq!(ids, (Some(7), vec![3, 4]));
}

#[test]
fn the_innermost_cycle_wins_and_a_window_counts_once() {
    let ids = ids_of(|| {
        let _outer = tracing::info_span!("manage", event = 7_u64).entered();
        let _window = tracing::info_span!("window", win = 3_u64).entered();
        let _inner = tracing::info_span!("manage", event = 8_u64).entered();
        let _again = tracing::info_span!("window", win = 3_u64).entered();
        tracing::debug!("laid out");
    });
    assert_eq!(ids, (Some(8), vec![3]));
}

#[test]
fn a_record_outside_any_span_has_no_cycle_or_window() {
    let ids = ids_of(|| {
        {
            let _cycle = tracing::info_span!("manage", event = 7_u64).entered();
        }
        tracing::debug!("after the cycle");
    });
    assert_eq!(ids, (None, vec![]));
}

#[test]
fn an_id_recorded_after_the_span_opened_counts() {
    let ids = ids_of(|| {
        let cycle = tracing::info_span!("manage", event = tracing::field::Empty);
        cycle.record("event", 9_u64);
        let _cycle = cycle.entered();
        tracing::debug!("decided");
    });
    assert_eq!(ids, (Some(9), vec![]));
}

#[test]
fn a_span_id_is_no_field_of_the_record() {
    let ring = capture("debug", || {
        let _cycle = tracing::info_span!("manage", event = 7_u64).entered();
        tracing::debug!("laid out");
    });
    assert_eq!(
        assert_one!("the records of one event", &ring)
            .draft()
            .fields,
        []
    );
}
