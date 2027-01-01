//! A log capture for this crate's unit tests: run `body` under a
//! subscriber fed by a fresh hub, and hand `body` the hub so it can
//! read what it logged as it comes.
//!
//! The shared test-support crate cannot serve here: a unit test in
//! this crate sees a second copy of its types. This module is the
//! one copy of the hub, layer and subscriber shape for unit tests.

use std::sync::Arc;

use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt as _;

use super::{Directives, Hub, HubLayer, LiveFilter};
use crate::clock::Clock;

/// Run `body` under a subscriber whose hub reads `clock`, filtered
/// by `filter`, and return `body`'s value. `body` takes the hub, so
/// it can read the records it logged before the subscriber ends.
///
/// # Panics
///
/// If `filter` does not parse.
#[track_caller]
pub(crate) fn capturing<T>(filter: &str, clock: impl Clock, body: impl FnOnce(&Hub) -> T) -> T {
    capturing_live(filter, clock, |hub, _| body(hub))
}

/// [`capturing`], with the live filter handed to `body` too, so a
/// test can change it while the subscriber runs.
///
/// # Panics
///
/// If `filter` does not parse.
#[track_caller]
pub(crate) fn capturing_live<T>(
    filter: &str,
    clock: impl Clock,
    body: impl FnOnce(&Hub, &LiveFilter) -> T,
) -> T {
    let hub = Hub::new(clock);
    let directives: Directives = filter.parse().expect("the capture's directives parse");
    let live = LiveFilter::new(directives);
    let subscriber = tracing_subscriber::registry()
        .with(HubLayer::new(Arc::clone(&hub)).with_filter(live.clone()));
    tracing::subscriber::with_default(subscriber, || body(&hub, &live))
}
