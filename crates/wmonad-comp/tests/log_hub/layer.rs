//! The tracing layer.

use wmonad_comp::log::{Level, Process, Value};

use wmonad_test_support::log::capture;

#[test]
fn an_event_becomes_a_record() {
    let ring = capture("debug", || {
        tracing::debug!(win = 42_u64, delta = -1_i64, ok = true, name = "x y", shown = ?Some(3), "mapped");
    });
    assert_eq!(ring.len(), 1);
    let record = &ring[0];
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
    let location = d.location.as_ref().unwrap();
    assert!(location.file.ends_with("layer.rs"), "{location:?}");
    assert!(location.line > 0);
}

#[test]
fn a_filtered_event_never_reaches_the_hub() {
    let ring = capture("info", || {
        tracing::debug!("hidden");
        tracing::info!("shown");
    });
    assert_eq!(ring.len(), 1);
    assert_eq!(ring[0].draft().message, "shown");
}

#[test]
fn a_log_crate_event_keeps_its_origin() {
    tracing_log::LogTracer::init().unwrap();
    let ring = capture("debug", || {
        log::warn!(target: "calloop::sources", "slow source {}", 7);
    });
    assert_eq!(ring.len(), 1);
    let d = ring[0].draft();
    assert_eq!(d.level, Level::Warn);
    assert_eq!(d.message, "slow source 7");
    // The module path of the code that logged, not the `log` target.
    assert_eq!(d.target.as_str(), "smithay.log_hub.layer");
    assert!(d.fields.is_empty(), "{:?}", d.fields);
    assert!(d.location.as_ref().unwrap().file.ends_with("layer.rs"));
}
