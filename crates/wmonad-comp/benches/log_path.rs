//! Benchmarks of the log path (`docs/agents/benchmarks.md`): a
//! record entering the hub, alone, while another thread floods it and
//! beside a log follower that has stopped reading, a tracing event that
//! passes or fails the filter, both line forms, and a WM's full batch
//! through the compositor.
//!
//! tango may build a benchmark more than once, so each build makes its own
//! state, and drops it when the benchmark is done.
//!
//! A benchmark that cannot run fails loudly, never measures nothing: its
//! setup and each measured call go through `test-assert`. A hint that a
//! measured call uses is made once, before the measuring, so that no
//! measured call allocates one.

use std::hint::black_box;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use tango_bench::{IntoBenchmarks, benchmark_fn, tango_benchmarks};
use test_assert::{assert_ok, hint};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt;
use wmonad_comp::clock::{Clock, SystemClock};
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{
    Caps, Change, Directives, Draft, FloodPolicy, Follow, Follower, FollowerId, Hub, HubLayer,
    Level, LiveFilter, LogRecord, Process, Sink, Target, TextStyle, Value, json_line, text_line,
};
use wmonad_proto::frame;
use wmonad_proto::generated::log::{
    Level as WireLevel, LogBatch, LogField, LogRecord as WireRecord, LogValue,
};
use wmonad_test_support::wm::FakeWm;
use wmonad_test_support::wm::log::record;

tango_benchmarks!(benchmarks());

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

/// A hub that keeps to a `debug` filter, as the compositor's keeps to
/// its live filter, so a record of [`draft`] passes it.
fn hub(clock: impl Clock) -> Arc<Hub> {
    let debug = LiveFilter::new(Directives::new(LevelFilter::DEBUG));
    let hub = Hub::filtered(clock, Caps::default(), debug);
    assert_ok!(
        "the discarding sink's attach",
        hub.attach(vec![Box::new(Discard)])
    );
    hub
}

/// The gap between two lines of a [`Flood`], which with the record's own
/// cost of about half a microsecond gives its rate.
const LINE_GAP: Duration = Duration::from_micros(1);

/// A thread that records into the hub at about 650,000 lines a second,
/// the most a GHC program's stderr reached through a pipe (ADR 0038),
/// until it is dropped.
struct Flood {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Flood {
    fn start(hub: &Arc<Hub>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let target = assert_ok!("the stderr target", Target::new("wm.stderr"));
        let thread = thread::spawn({
            let hub = Arc::clone(hub);
            let stop = Arc::clone(&stop);
            move || {
                let clock = SystemClock::new();
                while !stop.load(Ordering::Relaxed) {
                    // A spin, not a sleep: a sleep wakes far too late.
                    let next = clock.mono() + LINE_GAP;
                    while clock.mono() < next {}
                    let line = Draft::new(Level::Info, target.clone(), "a line".to_owned());
                    hub.record(Process::Wm, line);
                }
            }
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Flood {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            assert_ok!("the flooding thread's join", thread.join());
        }
    }
}

/// A log follower with a filter of its own that has stopped reading: it
/// holds its first record until it is dropped, so its queue stays full and
/// drops its oldest records.
struct Stuck {
    hub: Arc<Hub>,
    id: FollowerId,
    release: Option<Sender<()>>,
}

impl Stuck {
    fn start(hub: &Arc<Hub>) -> Self {
        let (release, held) = mpsc::channel();
        let change: Change = assert_ok!("the follower's directives", "wm.layout=trace".parse());
        let id = assert_ok!(
            "the stuck follower's start",
            hub.follow(
                Box::new(Holding(held)),
                Follow::Live,
                Some(change.interest())
            )
        );
        Self {
            hub: Arc::clone(hub),
            id,
            release: Some(release),
        }
    }
}

impl Drop for Stuck {
    fn drop(&mut self) {
        self.hub.unfollow(self.id);
        // Its thread wakes and ends: its record's write fails.
        self.release.take();
    }
}

/// A follower whose first write waits until its sender goes, then fails.
struct Holding(Receiver<()>);

impl Follower for Holding {
    fn record(&mut self, _: &LogRecord, _: Timestamp) -> io::Result<()> {
        self.0.recv().ok();
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn dropped(&mut self, _: u64) -> io::Result<()> {
        Ok(())
    }

    fn caught_up(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn notice(&mut self, _: &str) -> io::Result<()> {
        Ok(())
    }
}

/// A tracing event recorded through the hub's layer under an info filter,
/// with the layer as the thread's default for as long as the benchmark
/// lives.
fn with_subscriber(name: &str, run: fn()) -> tango_bench::Benchmark {
    benchmark_fn(name, move |bencher| {
        let info = LiveFilter::new(Directives::new(LevelFilter::INFO));
        let subscriber = tracing_subscriber::registry()
            .with(HubLayer::new(hub(SystemClock::new())).with_filter(info));
        let default = tracing::subscriber::set_default(subscriber);
        bencher.iter(move || {
            let _default = &default;
            run();
        })
    })
}

fn one_record() -> Arc<LogRecord> {
    let hub = Hub::new(SystemClock::new());
    hub.record(Process::Comp, draft());
    hub.ring().remove(0)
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
    LogBatch {
        records: vec![WireRecord {
            fields: vec![LogField {
                name: "windows".to_owned(),
                value: LogValue::Uint(3),
            }],
            event: Some(7),
            windows: vec![1, 2],
            ..record(WireLevel::Debug, "wm.layout", "laid out")
        }],
        dropped: 0,
        filter_generation: 1,
    }
}

/// One full WM batch, encoded once beforehand: written to the compositor's
/// socket, read, decoded, merged into the hub and counted by the flood
/// guard, under a live filter of 64 targets. The guard never floods here,
/// so each batch takes its counting path.
fn wm_batch_through_the_compositor() -> tango_bench::Benchmark {
    benchmark_fn("wm_batch_through_the_compositor", |bencher| {
        let clock = SystemClock::new();
        let mut headless = assert_ok!("the headless compositor", Headless::with_clock(1, clock));
        let targets: Vec<String> = (0..64).map(|n| format!("comp.t{n}=debug")).collect();
        let directives = assert_ok!(
            "the live filter's directives",
            format!("info,wm=debug,{}", targets.join(",")).parse::<Directives>()
        );
        headless.set_log_filter(LiveFilter::new(directives));
        headless.set_log_hub(hub(clock));
        headless.set_flood_policy(FloodPolicy {
            per_second: u64::MAX,
            ..FloodPolicy::default()
        });
        let mut wm = FakeWm::join(&mut headless);
        let (frame, _) = full_batch_frame();
        let dispatched = hint!("the compositor's turn that reads the batch");
        bencher.iter(move || {
            wm.send(black_box(&frame));
            assert_ok(&dispatched, headless.dispatch());
        })
    })
}

/// Every benchmark of the log path.
fn benchmarks() -> impl IntoBenchmarks {
    [
        benchmark_fn("hub_record", |bencher| {
            let hub = hub(SystemClock::new());
            bencher.iter(move || hub.record(Process::Wm, black_box(draft())))
        }),
        benchmark_fn("hub_record_beside_a_flood", |bencher| {
            let hub = hub(SystemClock::new());
            let flood = Flood::start(&hub);
            bencher.iter(move || {
                let _flood = &flood;
                hub.record(Process::Comp, black_box(draft()))
            })
        }),
        benchmark_fn("hub_record_beside_a_stuck_follower", |bencher| {
            let hub = hub(SystemClock::new());
            let stuck = Stuck::start(&hub);
            bencher.iter(move || {
                let _stuck = &stuck;
                hub.record(Process::Comp, black_box(draft()))
            })
        }),
        benchmark_fn("hub_record_one_at_a_time", |bencher| {
            let hub = hub(SystemClock::new());
            bencher.iter(move || hub.record(Process::Comp, black_box(draft())))
        }),
        with_subscriber("tracing_event_on", || {
            tracing::info!(win = black_box(42_u64), "mapped");
        }),
        with_subscriber("tracing_event_filtered_out", || {
            tracing::trace!(win = black_box(42_u64), "mapped");
        }),
        benchmark_fn("text_form", |bencher| {
            let record = one_record();
            let style = TextStyle {
                color: true,
                zone: TimeZone::UTC,
            };
            let mut line = String::new();
            bencher.iter(move || {
                line.clear();
                text_line(&mut line, black_box(&record), Timestamp::UNIX_EPOCH, &style);
            })
        }),
        benchmark_fn("json_form", |bencher| {
            let record = one_record();
            let mut line = String::new();
            bencher.iter(move || {
                line.clear();
                json_line(&mut line, black_box(&record), Some(Timestamp::UNIX_EPOCH));
            })
        }),
        wm_batch_through_the_compositor(),
    ]
}
