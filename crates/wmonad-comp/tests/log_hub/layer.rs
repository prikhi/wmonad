//! The tracing layer.

use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use wmonad_comp::log::{Hub, HubLayer, Level, Process, Value};

use crate::{FakeClock, wall0};

/// Run `body` under a subscriber with `filter` and a layer feeding a new
/// hub, and return the hub.
fn with_layer(filter: &str, body: impl FnOnce()) -> std::sync::Arc<Hub> {
    let hub = Hub::new(FakeClock::at(wall0()));
    let subscriber = tracing_subscriber::registry()
        .with(EnvFilter::new(filter))
        .with(HubLayer::new(std::sync::Arc::clone(&hub)));
    tracing::subscriber::with_default(subscriber, body);
    hub
}

#[test]
fn an_event_becomes_a_record() {
    let hub = with_layer("debug", || {
        tracing::debug!(win = 42_u64, delta = -1_i64, ok = true, name = "x y", shown = ?Some(3), "mapped");
    });
    let ring = hub.ring();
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
    let hub = with_layer("info", || {
        tracing::debug!("hidden");
        tracing::info!("shown");
    });
    let ring = hub.ring();
    assert_eq!(ring.len(), 1);
    assert_eq!(ring[0].draft().message, "shown");
}

#[test]
fn a_log_crate_event_keeps_its_origin() {
    tracing_log::LogTracer::init().unwrap();
    let hub = with_layer("debug", || {
        log::warn!(target: "calloop::sources", "slow source {}", 7);
    });
    let ring = hub.ring();
    assert_eq!(ring.len(), 1);
    let d = ring[0].draft();
    assert_eq!(d.level, Level::Warn);
    assert_eq!(d.message, "slow source 7");
    // The module path of the code that logged, not the `log` target.
    assert_eq!(d.target.as_str(), "smithay.log_hub.layer");
    assert!(d.fields.is_empty(), "{:?}", d.fields);
    assert!(d.location.as_ref().unwrap().file.ends_with("layer.rs"));
}
