//! Benchmarks of the log path (`docs/agents/testing.md`, "Measuring"): a
//! record entering the hub, a tracing event that passes or fails the
//! filter, and both line forms.

use std::io;
use std::sync::Arc;

use divan::{Bencher, black_box};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt;
use wmonad_comp::log::{
    Directives, Draft, Hub, HubLayer, Level, LiveFilter, LogRecord, Process, Sink, SystemClock,
    Target, TextStyle, Value, json_line, text_line,
};

fn main() {
    divan::main();
}

/// A sink that writes nowhere, so the benchmarks measure the hub.
struct Discard;

impl Sink for Discard {
    fn name(&self) -> &'static str {
        "discard"
    }

    fn write(&mut self, _: &LogRecord, _: Timestamp) -> io::Result<()> {
        Ok(())
    }
}

fn draft() -> Draft {
    let mut draft = Draft::new(
        Level::Debug,
        Target::from_module_path("wmonad_comp::input::keyboard"),
        "key press".to_owned(),
    );
    draft.fields.push(("key".to_owned(), Value::Uint(38)));
    draft.windows.push(42);
    draft
}

fn hub() -> Arc<Hub> {
    let hub = Hub::new(SystemClock::new());
    hub.attach(vec![Box::new(Discard)]).unwrap_or_default();
    hub
}

#[divan::bench]
fn hub_record(bencher: Bencher<'_, '_>) {
    let hub = hub();
    bencher.bench_local(|| hub.record(Process::Wm, black_box(draft())));
}

fn with_subscriber(bencher: Bencher<'_, '_>, run: fn()) {
    let hub = hub();
    let info = LiveFilter::new(Directives::new(LevelFilter::INFO));
    let subscriber = tracing_subscriber::registry().with(HubLayer::new(hub).with_filter(info));
    tracing::subscriber::with_default(subscriber, || bencher.bench_local(run));
}

#[divan::bench]
fn tracing_event_on(bencher: Bencher<'_, '_>) {
    with_subscriber(bencher, || {
        tracing::info!(win = black_box(42_u64), "mapped");
    });
}

#[divan::bench]
fn tracing_event_filtered_out(bencher: Bencher<'_, '_>) {
    with_subscriber(bencher, || {
        tracing::trace!(win = black_box(42_u64), "mapped");
    });
}

fn one_record() -> Arc<LogRecord> {
    let hub = Hub::new(SystemClock::new());
    hub.record(Process::Comp, draft());
    hub.ring().remove(0)
}

#[divan::bench]
fn text_form(bencher: Bencher<'_, '_>) {
    let record = one_record();
    let style = TextStyle {
        color: true,
        zone: TimeZone::UTC,
    };
    let mut line = String::new();
    bencher.bench_local(|| {
        line.clear();
        text_line(&mut line, black_box(&record), Timestamp::UNIX_EPOCH, &style);
    });
}

#[divan::bench]
fn json_form(bencher: Bencher<'_, '_>) {
    let record = one_record();
    let mut line = String::new();
    bencher.bench_local(|| {
        line.clear();
        json_line(&mut line, black_box(&record), Some(Timestamp::UNIX_EPOCH));
    });
}
