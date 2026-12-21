//! The `tracing` layer that turns the compositor's events into records.

use std::fmt;

use tracing::field::{Field as TracingField, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

use super::LogHub;
use super::record::{Draft, Field, Location, Process, Value};
use super::target::Target;

/// A `tracing` layer that sends every event it sees to a hub.
///
/// The target comes from the event's module path, never from a
/// hand-written `target:`. Put it after the filter, so that a filtered
/// event costs nothing here.
#[derive(Debug, Clone)]
pub struct HubLayer {
    hub: LogHub,
}

impl HubLayer {
    /// A layer that sends events to `hub`.
    #[must_use]
    pub const fn new(hub: LogHub) -> Self {
        Self { hub }
    }
}

impl<S: Subscriber> Layer<S> for HubLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut visitor = Collect::default();
        event.record(&mut visitor);
        // An event from the `log` crate carries its real origin in `log.*`
        // fields, and its metadata names only the bridge.
        let path = visitor
            .log_module_path
            .as_deref()
            .or_else(|| meta.module_path())
            .unwrap_or_else(|| meta.target());
        let mut draft = Draft::new(
            (*meta.level()).into(),
            Target::from_module_path(path),
            visitor.message,
        );
        draft.fields = visitor.fields;
        draft.location = match (visitor.log_file, visitor.log_line) {
            (Some(file), Some(line)) => Some(Location { file, line }),
            _ => meta.file().zip(meta.line()).map(|(file, line)| Location {
                file: file.to_owned(),
                line,
            }),
        };
        self.hub.record(Process::Comp, draft);
    }
}

/// Collects an event's message and fields.
#[derive(Debug, Default)]
struct Collect {
    message: String,
    fields: Vec<Field>,
    /// The module path of an event from the `log` crate.
    log_module_path: Option<String>,
    /// The source file of an event from the `log` crate.
    log_file: Option<String>,
    /// The source line of an event from the `log` crate.
    log_line: Option<u32>,
}

impl Collect {
    /// Keep a value under its field name. The `message` field is the
    /// message text. The `log.*` fields of an event from the `log` crate
    /// give its origin, and `log.target` repeats it.
    fn keep(&mut self, field: &TracingField, value: Value) {
        match (field.name(), value) {
            ("message", value) => self.message = value.to_string(),
            ("log.module_path", value) => self.log_module_path = Some(value.to_string()),
            ("log.file", value) => self.log_file = Some(value.to_string()),
            ("log.line", Value::Uint(line)) => self.log_line = u32::try_from(line).ok(),
            ("log.target", _) => {}
            (name, value) => self.fields.push(Field::new(name, value)),
        }
    }
}

impl Visit for Collect {
    fn record_debug(&mut self, field: &TracingField, value: &dyn fmt::Debug) {
        self.keep(field, Value::Text(format!("{value:?}")));
    }

    fn record_str(&mut self, field: &TracingField, value: &str) {
        self.keep(field, Value::Text(value.to_owned()));
    }

    fn record_i64(&mut self, field: &TracingField, value: i64) {
        self.keep(field, Value::Int(value));
    }

    fn record_u64(&mut self, field: &TracingField, value: u64) {
        self.keep(field, Value::Uint(value));
    }

    fn record_bool(&mut self, field: &TracingField, value: bool) {
        self.keep(field, Value::Bool(value));
    }
}
