//! Benchmarks of the log path (`docs/agents/testing.md`, "Measuring"): a
//! record entering the hub, a tracing event that passes or fails the
//! filter, both line forms, a WM's full batch through the compositor, and
//! a record entering the hub while another thread floods it.
//!
//! A benchmark that cannot run fails loudly, never measures nothing: its
//! setup and each measured call go through `test-assert`. A hint that a
//! measured call uses is made once, before the measuring, so that no
//! measured call allocates one.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use divan::counter::ItemsCount;
use divan::{Bencher, black_box};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use test_assert::{assert_ok, hint};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt;
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{
    Directives, Draft, FloodPolicy, Hub, HubLayer, Level, LiveFilter, LogRecord, Process, Sink,
    SystemClock, Target, TextStyle, Value, json_line, text_line,
};
use wmonad_proto::frame;
use wmonad_proto::generated::log::{
    Level as WireLevel, LogBatch, LogField, LogRecord as WireRecord, LogValue,
};
use wmonad_test_support::wm::FakeWm;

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
    assert_ok!(
        "the discarding sink's attach",
        hub.attach(vec![Box::new(Discard)])
    );
    hub
}

#[divan::bench]
fn hub_record(bencher: Bencher<'_, '_>) {
    let hub = hub();
    bencher.bench_local(|| hub.record(Process::Wm, black_box(draft())));
}

/// The gap between two lines of a [`Flood`], which with the record's own
/// cost of about half a microsecond gives its rate.
const LINE_GAP: Duration = Duration::from_micros(1);

/// A thread that records into the hub at about 650,000 lines a second,
/// the most a GHC program's stderr reached through a pipe (ADR 0038),
/// until it ends.
struct Flood {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Flood {
    fn start(hub: &Arc<Hub>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let target = assert_ok!("the stderr target", Target::new("wm.stderr"));
        let thread = thread::spawn({
            let hub = Arc::clone(hub);
            let stop = Arc::clone(&stop);
            move || {
                while !stop.load(Ordering::Relaxed) {
                    // A spin, not a sleep: a sleep wakes far too late.
                    let next = Instant::now() + LINE_GAP;
                    while Instant::now() < next {}
                    let line = Draft::new(Level::Info, target.clone(), "a line".to_owned());
                    hub.record(Process::Wm, line);
                }
            }
        });
        Self { stop, thread }
    }

    fn end(self) {
        self.stop.store(true, Ordering::Relaxed);
        assert_ok!("the flooding thread's join", self.thread.join());
    }
}

/// One record per sample, so the slowest sample is the longest one call
/// waited for the hub's lock.
#[divan::bench(sample_size = 1, sample_count = 100_000)]
fn hub_record_beside_a_flood(bencher: Bencher<'_, '_>) {
    let hub = hub();
    let flood = Flood::start(&hub);
    bencher.bench_local(|| hub.record(Process::Comp, black_box(draft())));
    flood.end();
}

/// The same samples as [`hub_record_beside_a_flood`], with no flood: the
/// baseline it is read against.
#[divan::bench(sample_size = 1, sample_count = 100_000)]
fn hub_record_one_at_a_time(bencher: Bencher<'_, '_>) {
    let hub = hub();
    bencher.bench_local(|| hub.record(Process::Comp, black_box(draft())));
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

/// The WM's cap on one batch's frame (`docs/agents/logging.md`).
const BATCH_CAP: usize = 16 * 1024;

/// The frame of the largest batch of one debug record, repeated, that stays
/// under [`BATCH_CAP`], as a flooding WM sends, and its record count.
#[track_caller]
fn full_batch_frame() -> (Vec<u8>, usize) {
    let mut batch = wm_batch();
    let encoded = hint!("the encoded batch");
    let mut frame = assert_ok(&encoded, frame::encode_frame(&batch));
    loop {
        batch.records.push(batch.records[0].clone());
        let next = assert_ok(&encoded, frame::encode_frame(&batch));
        if next.len() > BATCH_CAP {
            return (frame, batch.records.len() - 1);
        }
        frame = next;
    }
}

/// A batch of one debug record.
fn wm_batch() -> LogBatch {
    let record = WireRecord {
        level: WireLevel::Debug,
        target: "wm.layout".to_owned(),
        message: "laid out".to_owned(),
        fields: vec![LogField {
            name: "windows".to_owned(),
            value: LogValue::Uint(3),
        }],
        event: Some(7),
        windows: vec![1, 2],
        location: None,
    };
    LogBatch {
        records: vec![record],
        dropped: 0,
        filter_generation: 1,
    }
}

/// One full WM batch, encoded once beforehand: written to the compositor's
/// socket, read, decoded, merged into the hub and counted by the flood
/// guard, under a live filter of 64 targets. The guard never floods here,
/// so each batch takes its counting path.
#[divan::bench]
fn wm_batch_through_the_compositor(bencher: Bencher<'_, '_>) {
    let mut headless = assert_ok!("the headless compositor", Headless::new(1));
    let targets: Vec<String> = (0..64).map(|n| format!("comp.t{n}=debug")).collect();
    let directives = assert_ok!(
        "the live filter's directives",
        format!("info,wm=debug,{}", targets.join(",")).parse::<Directives>()
    );
    headless.set_log_filter(LiveFilter::new(directives));
    headless.set_log_hub(hub());
    headless.set_flood_policy(FloodPolicy {
        per_second: u64::MAX,
        ..FloodPolicy::default()
    });
    let (agreed, mut wm) = FakeWm::agreed(Vec::new());
    headless.join_wm(agreed, SystemClock::new());
    let (frame, records) = full_batch_frame();
    let dispatched = hint!("the compositor's turn that reads the batch");
    bencher.counter(ItemsCount::new(records)).bench_local(|| {
        wm.send(black_box(&frame));
        assert_ok(&dispatched, headless.dispatch());
    });
}
