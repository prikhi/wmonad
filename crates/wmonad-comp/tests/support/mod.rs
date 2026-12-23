//! Test helpers shared by the compositor's test crates. Each crate that
//! includes this file must use every helper here, or dead code fails its
//! build; a helper only one crate needs lives in that crate.

use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt;
use wmonad_comp::log::{Clock, Directives, Hub, HubLayer, LiveFilter, LogRecord};

/// A clock that never moves, so a capture reads no real time.
struct Stopped;

impl Clock for Stopped {
    fn mono(&self) -> Duration {
        Duration::ZERO
    }

    fn wall(&self) -> Timestamp {
        Timestamp::UNIX_EPOCH
    }
}

/// Run `body` on this thread under `filter`, directives such as
/// `info,comp.input=debug` that the compositor's own filter reads, and
/// return the records it logged, as the log hub keeps them: typed, with
/// their level, target, message and fields. Tests read logs this way, never as rendered text.
/// tracing caches whether a log line is wanted across all threads, so a
/// line that another test of the same binary reaches at the same moment,
/// with no subscriber, can be missed: keep such a test in a binary of its
/// own, as `control_log.rs` is.
#[expect(
    clippy::expect_used,
    reason = "a capture's directives are the test's own, and a bad one should fail it loudly"
)]
pub(crate) fn capture(filter: &str, body: impl FnOnce()) -> Vec<Arc<LogRecord>> {
    let hub = Hub::new(Stopped);
    let directives: Directives = filter.parse().expect("the capture's directives parse");
    let subscriber = tracing_subscriber::registry()
        .with(HubLayer::new(Arc::clone(&hub)).with_filter(LiveFilter::new(directives)));
    tracing::subscriber::with_default(subscriber, body);
    hub.ring()
}
