//! The log capture: what a test logged, as typed records.

use std::sync::Arc;

use jiff::Timestamp;
use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt;
use wmonad_comp::log::{Directives, Draft, Hub, HubLayer, LiveFilter, LogRecord, Value};

use crate::clock::FakeClock;

/// Run `body` on this thread under `filter` and return the records it
/// logged.
///
/// `filter` holds directives such as `info,comp.input=debug`, as the
/// compositor's own filter reads them. The records are as the log hub
/// keeps them: typed, with their level, target, message and fields. Tests
/// read logs this way, never as rendered text. The hub's clock stands
/// still at the Unix epoch.
///
/// tracing caches whether a log line is wanted across all threads, so a
/// line that another test of the same binary reaches at the same moment,
/// with no subscriber, can be missed: keep such a test in a binary of its
/// own, as `wmonad-comp`'s `control_log.rs` is.
///
/// # Panics
///
/// If `filter` does not parse.
#[track_caller]
pub fn capture(filter: &str, body: impl FnOnce()) -> Vec<Arc<LogRecord>> {
    let hub = Hub::new(FakeClock::at(Timestamp::UNIX_EPOCH));
    let directives: Directives = filter.parse().expect("the capture's directives parse");
    let subscriber = tracing_subscriber::registry()
        .with(HubLayer::new(Arc::clone(&hub)).with_filter(LiveFilter::new(directives)));
    tracing::subscriber::with_default(subscriber, body);
    hub.ring()
}

/// The drafts of the records among `records` whose target is `target`,
/// oldest first.
#[must_use]
pub fn of_target<'a>(records: &'a [Arc<LogRecord>], target: &str) -> Vec<&'a Draft> {
    records
        .iter()
        .map(|record| record.draft())
        .filter(|draft| draft.target.as_str() == target)
        .collect()
}

/// The value of `draft`'s field `name`, if it has one.
#[must_use]
pub fn field<'a>(draft: &'a Draft, name: &str) -> Option<&'a Value> {
    draft
        .fields
        .iter()
        .find(|(known, _)| known == name)
        .map(|(_, value)| value)
}
