//! The `tracing` layer that turns the compositor's events into records.

use std::fmt::{self, Write as _};
use std::sync::Arc;

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Subscriber};
use tracing_log::NormalizeEvent;
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::registry::LookupSpan;

use super::hub::Hub;
use super::record::{Draft, Location, Process, Target, Value};

/// Feeds every event that passes the subscriber's filter to the hub. A
/// filtered-out event never reaches the layer, so it costs nothing here.
///
/// A record made inside a span with an `event` field gets that event id,
/// the innermost span's, and one made inside spans with a `win` field gets
/// each of their windows, the outermost first (`docs/agents/logging.md`:
/// the `manage` span carries `event = seq`, the `window` span `win = id`).
#[derive(Debug)]
pub struct HubLayer {
    hub: Arc<Hub>,
}

impl HubLayer {
    /// A layer feeding `hub`.
    #[must_use]
    pub const fn new(hub: Arc<Hub>) -> Self {
        Self { hub }
    }
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for HubLayer {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let mut ids = SpanIds::default();
        attrs.record(&mut ids);
        if ids.carries_any()
            && let Some(span) = ctx.span(id)
        {
            span.extensions_mut().insert(ids);
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else {
            return;
        };
        let mut extensions = span.extensions_mut();
        let mut ids = extensions.remove::<SpanIds>().unwrap_or_default();
        values.record(&mut ids);
        if ids.carries_any() {
            extensions.insert(ids);
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        // An event from the `log` crate carries its real origin in `log.*`
        // fields; the normalized metadata puts it back.
        let normalized = event.normalized_metadata();
        let meta = normalized.as_ref().unwrap_or_else(|| event.metadata());
        let target = Target::from_module_path(meta.module_path().unwrap_or_else(|| meta.target()));
        let mut visitor = Fields {
            message: String::new(),
            fields: Vec::new(),
        };
        event.record(&mut visitor);
        let mut draft = Draft::new((*meta.level()).into(), target, visitor.message);
        draft.fields = visitor.fields;
        draft.location = meta.file().zip(meta.line()).map(|(file, line)| Location {
            file: file.to_owned().into(),
            line,
        });
        if let Some(scope) = ctx.event_scope(event) {
            for span in scope.from_root() {
                if let Some(ids) = span.extensions().get::<SpanIds>() {
                    if ids.event.is_some() {
                        draft.event = ids.event;
                    }
                    if let Some(window) = ids.window
                        && !draft.windows.contains(&window)
                    {
                        draft.windows.push(window);
                    }
                }
            }
        }
        self.hub.record(Process::Comp, draft);
    }
}

/// The ids a span gives the records made inside it.
#[derive(Debug, Default)]
struct SpanIds {
    /// Its `event` field: the manage cycle.
    event: Option<u64>,
    /// Its `win` field: the window.
    window: Option<u64>,
}

impl SpanIds {
    const fn carries_any(&self) -> bool {
        self.event.is_some() || self.window.is_some()
    }
}

impl Visit for SpanIds {
    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "event" => self.event = Some(value),
            "win" => self.window = Some(value),
            _ => {}
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        if let Ok(value) = u64::try_from(value) {
            self.record_u64(field, value);
        }
    }

    fn record_debug(&mut self, _field: &Field, _value: &dyn fmt::Debug) {}
}

/// Collects an event's message and fields.
struct Fields {
    message: String,
    fields: Vec<(String, Value)>,
}

impl Fields {
    fn push(&mut self, field: &Field, value: Value) {
        let name = field.name();
        if name.starts_with("log.") {
            return;
        }
        if name == "message" {
            match value {
                Value::Text(text) => self.message = text,
                Value::Int(n) => self.message = n.to_string(),
                Value::Uint(n) => self.message = n.to_string(),
                Value::Bool(b) => self.message = b.to_string(),
            }
        } else {
            self.fields.push((name.to_owned(), value));
        }
    }
}

impl Visit for Fields {
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.push(field, Value::Int(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.push(field, Value::Uint(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.push(field, Value::Bool(value));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.push(field, Value::Text(value.to_owned()));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let mut text = String::new();
        write!(text, "{value:?}").unwrap_or_default();
        self.push(field, Value::Text(text));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use jiff::Timestamp;
    use tracing_subscriber::Layer as _;
    use tracing_subscriber::layer::SubscriberExt as _;

    use super::HubLayer;
    use crate::clock::Clock;
    use crate::log::{Directives, Hub, LiveFilter};

    /// A clock that stands still.
    #[derive(Debug)]
    struct Still;

    impl Clock for Still {
        fn mono(&self) -> Duration {
            Duration::ZERO
        }

        fn wall(&self) -> Timestamp {
            Timestamp::UNIX_EPOCH
        }
    }

    /// The event id of each record `body` makes under the filter `warn`,
    /// which holds back every info span but the ones that carry ids.
    fn events_under_warn(body: impl FnOnce()) -> Vec<Option<u64>> {
        let hub = Hub::new(Still);
        let filter = LiveFilter::new("warn".parse::<Directives>().unwrap());
        let subscriber = tracing_subscriber::registry()
            .with(HubLayer::new(Arc::clone(&hub)).with_filter(filter));
        tracing::subscriber::with_default(subscriber, body);
        hub.ring()
            .iter()
            .map(|record| record.draft().event)
            .collect()
    }

    #[test]
    fn only_the_manage_and_window_spans_stay_on_under_any_filter() {
        let events = events_under_warn(|| {
            {
                let _cycle = tracing::info_span!("manage", event = 5_u64).entered();
                tracing::warn!("in the cycle");
            }
            {
                // Positive control: the same field on another span name is
                // held back, so the record gets no id.
                let _other = tracing::info_span!("other", event = 6_u64).entered();
                tracing::warn!("in another span");
            }
        });
        assert_eq!(events, [Some(5), None]);
    }
}
