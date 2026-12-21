//! The `tracing` layer that turns the compositor's events into records.

use std::fmt::{self, Write as _};
use std::sync::Arc;

use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_log::NormalizeEvent;
use tracing_subscriber::layer::{Context, Layer};

use super::hub::Hub;
use super::record::{Draft, Location, Process, Target, Value};

/// Feeds every event that passes the subscriber's filter to the hub. A
/// filtered-out event never reaches the layer, so it costs nothing here.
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

impl<S: Subscriber> Layer<S> for HubLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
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
        self.hub.record(Process::Comp, draft);
    }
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
