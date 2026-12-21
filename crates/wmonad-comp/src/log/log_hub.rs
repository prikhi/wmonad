//! Tests of the log hub, its formats and its sinks
//! (`just test-rust log_hub`).

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tracing::{debug, info, warn};
use tracing_subscriber::layer::SubscriberExt;

use super::*;

/// A clock that moves one millisecond each time it is read.
struct Steps(Duration);

impl Clock for Steps {
    fn now(&mut self) -> Duration {
        self.0 += Duration::from_millis(1);
        self.0
    }
}

/// A hub with a stepping clock and the given caps.
fn hub_with(caps: RingCaps) -> LogHub {
    LogHub::with(caps, Box::new(Steps(Duration::ZERO)))
}

/// A fixed wall-clock time: 2026-12-21T06:40:44.123456789Z.
fn fixed_wall() -> SystemTime {
    UNIX_EPOCH + Duration::new(1_797_835_244, 123_456_789)
}

fn target(name: &str) -> Target {
    Target::new(name).unwrap_or_else(|err| panic!("{name}: {err}"))
}

/// A record with every part filled in.
fn full_record() -> LogRecord {
    let mut draft = Draft::new(Level::Debug, target("comp.input"), "key press");
    draft.fields = vec![
        Field::new("key", Value::Text("q".to_owned())),
        Field::new("title", Value::Text("two words \"quoted\"".to_owned())),
        Field::new("count", Value::Uint(3)),
        Field::new("delta", Value::Int(-2)),
        Field::new("repeat", Value::Bool(false)),
    ];
    draft.event = Some(1234);
    draft.windows = vec![42, 43];
    draft.generation = Some(7);
    draft.location = Some(Location {
        file: "crates/wmonad-comp/src/input.rs".to_owned(),
        line: 78,
    });
    LogRecord::stamp(draft, 5, Duration::from_micros(1_500), Process::Comp)
}

/// A record with only the parts every record has.
fn bare_record() -> LogRecord {
    let draft = Draft::new(Level::Warn, target("user"), "line one\nline two");
    LogRecord::stamp(draft, 1, Duration::ZERO, Process::Wm)
}

// Formats.

#[test]
fn text_format_of_a_full_record() {
    insta::assert_snapshot!(format_text(&full_record(), fixed_wall(), false));
}

#[test]
fn text_format_of_a_full_record_in_color() {
    insta::assert_snapshot!(format_text(&full_record(), fixed_wall(), true));
}

#[test]
fn text_format_of_a_bare_record() {
    insta::assert_snapshot!(format_text(&bare_record(), fixed_wall(), false));
}

#[test]
fn json_format_of_a_full_record() {
    insta::assert_snapshot!(format_json(&full_record(), Some(fixed_wall())));
}

#[test]
fn json_format_of_a_bare_record_without_wall_time() {
    insta::assert_snapshot!(format_json(&bare_record(), None));
}

#[test]
fn json_format_is_valid_json_with_the_record_values() {
    let line = format_json(&full_record(), Some(fixed_wall()));
    let value: serde_json::Value =
        serde_json::from_str(&line).unwrap_or_else(|err| panic!("{err}: {line}"));
    assert_eq!(value["seq"], 5);
    assert_eq!(value["mono_ns"], 1_500_000);
    assert_eq!(value["wall"], "2026-12-21T06:40:44.123456Z");
    assert_eq!(value["windows"], serde_json::json!([42, 43]));
    assert_eq!(value["fields"]["title"], "two words \"quoted\"");
    assert_eq!(value["fields"]["delta"], -2);
}

#[test]
fn json_format_without_wall_time_has_no_wall_key() {
    let with = format_json(&bare_record(), Some(fixed_wall()));
    let without = format_json(&bare_record(), None);
    assert!(with.contains("\"wall\":"), "{with}");
    assert!(!without.contains("\"wall\":"), "{without}");
}

// Targets.

#[test]
fn module_paths_map_to_dotted_targets() {
    let cases = [
        ("wmonad_comp::input::keyboard", "comp.input.keyboard"),
        ("wmonad_comp", "comp"),
        ("wmonad_compositor", "comp"),
        ("wmonad_backend::drm", "comp.backend.drm"),
        ("smithay::backend::winit", "smithay.backend.winit"),
        ("calloop::loop_logic", "smithay.calloop.loop_logic"),
        ("wmonad_comp::Weird::Path-1", "comp.weird.path_1"),
    ];
    for (path, expected) in cases {
        assert_eq!(
            Target::from_module_path(path).as_str(),
            expected,
            "for {path}"
        );
    }
}

#[test]
fn a_long_module_path_keeps_whole_segments_within_the_limit() {
    let path = format!("wmonad_comp::{}::{}", "a".repeat(40), "b".repeat(40));
    let mapped = Target::from_module_path(&path);
    assert_eq!(mapped.as_str(), format!("comp.{}", "a".repeat(40)));
    assert!(valid(mapped.as_str()));
}

#[test]
fn every_mapped_module_path_is_a_valid_target() {
    for path in ["wmonad_comp::x", "Z::y", "x::-::y", "", "::", "a::b::"] {
        let mapped = Target::from_module_path(path);
        assert_eq!(
            Target::new(mapped.as_str()),
            Ok(mapped.clone()),
            "for {path:?}"
        );
    }
}

/// True when `name` is a valid target that keeps its text.
fn valid(name: &str) -> bool {
    Target::new(name).as_ref().map(Target::as_str) == Ok(name)
}

#[test]
fn target_syntax() {
    assert!(valid("comp.input"));
    assert!(valid("wm.layout_2.x9"));
    assert!(valid(&"a".repeat(MAX_TARGET_BYTES)));
    assert_eq!(Target::new(""), Err(TargetError::Empty));
    assert_eq!(
        Target::new(&"a".repeat(MAX_TARGET_BYTES + 1)),
        Err(TargetError::TooLong)
    );
    assert_eq!(Target::new("Comp"), Err(TargetError::BadStart));
    assert_eq!(Target::new("_comp"), Err(TargetError::BadStart));
    assert_eq!(Target::new("comp..in"), Err(TargetError::EmptySegment));
    assert_eq!(Target::new("comp."), Err(TargetError::EmptySegment));
    assert_eq!(Target::new("comp.In"), Err(TargetError::BadCharacter));
    assert_eq!(Target::new("comp::in"), Err(TargetError::BadCharacter));
}

// The hub and its ring.

#[test]
fn the_session_ring_caps() {
    assert_eq!(RingCaps::default().records, 10_000);
    assert_eq!(RingCaps::default().bytes, 4 * 1024 * 1024);
}

#[test]
fn the_hub_numbers_and_times_records() {
    let hub = hub_with(RingCaps::SESSION);
    hub.record(Process::Comp, Draft::new(Level::Info, target("comp"), "a"));
    hub.record(Process::Wm, Draft::new(Level::Info, target("wm"), "b"));
    let records = hub.last(10);
    assert_eq!(
        records
            .iter()
            .map(|r| (r.seq, r.mono, r.process))
            .collect::<Vec<_>>(),
        vec![
            (1, Duration::from_millis(1), Process::Comp),
            (2, Duration::from_millis(2), Process::Wm),
        ]
    );
}

#[test]
fn the_ring_drops_the_oldest_records_past_the_record_cap() {
    let hub = hub_with(RingCaps {
        records: 3,
        bytes: usize::MAX,
    });
    for n in 0..5 {
        hub.record(
            Process::Comp,
            Draft::new(Level::Info, target("comp"), n.to_string()),
        );
    }
    let messages: Vec<String> = hub.last(10).into_iter().map(|r| r.message).collect();
    assert_eq!(messages, ["2", "3", "4"]);
    assert_eq!(hub.ring_len(), 3);
}

#[test]
fn the_ring_keeps_every_record_under_both_caps() {
    let hub = hub_with(RingCaps {
        records: 5,
        bytes: usize::MAX,
    });
    for n in 0..5 {
        hub.record(
            Process::Comp,
            Draft::new(Level::Info, target("comp"), n.to_string()),
        );
    }
    assert_eq!(hub.ring_len(), 5);
}

#[test]
fn the_ring_drops_the_oldest_records_past_the_byte_cap() {
    let one = LogRecord::stamp(
        Draft::new(Level::Info, target("comp"), "x".repeat(100)),
        1,
        Duration::ZERO,
        Process::Comp,
    )
    .approx_bytes();
    let hub = hub_with(RingCaps {
        records: usize::MAX,
        bytes: one * 2,
    });
    for _ in 0..4 {
        hub.record(
            Process::Comp,
            Draft::new(Level::Info, target("comp"), "x".repeat(100)),
        );
    }
    assert_eq!(hub.ring_len(), 2);
    assert_eq!(hub.ring_bytes(), one * 2);
    let seqs: Vec<u64> = hub.last(10).iter().map(|r| r.seq).collect();
    assert_eq!(seqs, [3, 4]);
}

#[test]
fn the_ring_keeps_the_newest_record_even_over_the_byte_cap() {
    let hub = hub_with(RingCaps {
        records: 10,
        bytes: 1,
    });
    hub.record(
        Process::Comp,
        Draft::new(Level::Info, target("comp"), "old"),
    );
    hub.record(
        Process::Comp,
        Draft::new(Level::Info, target("comp"), "new"),
    );
    let messages: Vec<String> = hub.last(10).into_iter().map(|r| r.message).collect();
    assert_eq!(messages, ["new"]);
}

// The merged stream.

/// A record as the golden shows it: no source line, so that editing this
/// file does not change the golden.
#[derive(Debug)]
#[expect(
    dead_code,
    reason = "the fields are read through Debug, by the snapshot"
)]
struct Golden {
    seq: u64,
    mono: Duration,
    process: Process,
    level: Level,
    target: String,
    message: String,
    fields: Vec<Field>,
    event: Option<u64>,
    windows: Vec<u64>,
    generation: Option<u64>,
    file: Option<String>,
}

impl From<LogRecord> for Golden {
    fn from(record: LogRecord) -> Self {
        Self {
            seq: record.seq,
            mono: record.mono,
            process: record.process,
            level: record.level,
            target: record.target.to_string(),
            message: record.message,
            fields: record.fields,
            event: record.event,
            windows: record.windows,
            generation: record.generation,
            file: record.location.map(|loc| loc.file),
        }
    }
}

/// A WM record, as a decoded `LogBatch` would give it.
fn wm_draft(level: Level, name: &str, message: &str, event: u64) -> Draft {
    let mut draft = Draft::new(level, target(name), message);
    draft.event = Some(event);
    draft.generation = Some(1);
    draft
}

#[test]
fn the_merged_stream_of_a_fixture_scenario() {
    let hub = hub_with(RingCaps::SESSION);
    let subscriber = tracing_subscriber::registry().with(HubLayer::new(hub.clone()));
    tracing::subscriber::with_default(subscriber, || {
        info!(output = "HEADLESS-1", "output added");
        info!(socket = "wayland-1", "headless compositor listening");
        let mut tiled = wm_draft(Level::Debug, "wm.layout", "tiled the tag", 7);
        tiled.windows = vec![3, 4];
        tiled.fields = vec![Field::new("layout", Value::Text("tall".to_owned()))];
        hub.record(Process::Wm, tiled);
        hub.record(
            Process::Wm,
            wm_draft(Level::Info, "user", "hello from the config", 7),
        );
        debug!(win = 4_u64, focused = true, "mapped");
        warn!(delta = -1_i64, "the WM answered late");
    });
    let stream: Vec<Golden> = hub.last(100).into_iter().map(Golden::from).collect();
    insta::assert_debug_snapshot!(stream);
}

#[test]
fn an_event_from_the_log_crate_keeps_its_real_origin() {
    let hub = hub_with(RingCaps::SESSION);
    let subscriber = tracing_subscriber::registry().with(HubLayer::new(hub.clone()));
    tracing::subscriber::with_default(subscriber, || {
        // The fields that the `log` bridge adds to each record it forwards.
        info!(
            log.target = "xkbcommon_dl",
            log.module_path = "xkbcommon_dl::x11",
            log.file = "src/x11.rs",
            log.line = 59_u64,
            lib = "x11",
            "loading failed"
        );
        info!(lib = "x11", "a plain event");
    });
    let records = hub.last(2);
    let summary: Vec<(String, Option<Location>, Vec<Field>)> = records
        .into_iter()
        .map(|r| (r.target.to_string(), r.location, r.fields))
        .collect();
    let lib = vec![Field::new("lib", Value::Text("x11".to_owned()))];
    assert_eq!(
        summary[0],
        (
            "smithay.xkbcommon_dl.x11".to_owned(),
            Some(Location {
                file: "src/x11.rs".to_owned(),
                line: 59
            }),
            lib.clone()
        )
    );
    assert_eq!(summary[1].0, "comp.log.log_hub");
    assert_eq!(summary[1].2, lib);
}

// Sinks.

/// A sink that keeps what it is given, for tests.
struct Keep(Arc<Mutex<Vec<(SystemTime, u64)>>>);

impl Sink for Keep {
    fn write(&mut self, wall: SystemTime, record: &LogRecord) -> io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((wall, record.seq));
        Ok(())
    }

    fn name(&self) -> &'static str {
        "keep"
    }
}

/// A sink that fails every write.
struct Broken;

impl Sink for Broken {
    fn write(&mut self, _wall: SystemTime, _record: &LogRecord) -> io::Result<()> {
        Err(io::Error::other("broken on purpose"))
    }

    fn name(&self) -> &'static str {
        "broken"
    }
}

/// A sink that says when a write starts, then waits for leave to finish.
struct Gate {
    started: Sender<u64>,
    release: Receiver<()>,
    seen: Arc<Mutex<Vec<u64>>>,
}

impl Sink for Gate {
    fn write(&mut self, _wall: SystemTime, record: &LogRecord) -> io::Result<()> {
        self.started.send(record.seq).ok();
        self.release.recv().ok();
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(record.seq);
        Ok(())
    }

    fn name(&self) -> &'static str {
        "gate"
    }
}

fn spawn(sinks: Vec<Box<dyn Sink>>, capacity: usize) -> SinkThread {
    SinkThread::spawn(sinks, capacity, fixed_wall).unwrap_or_else(|err| panic!("{err}"))
}

#[test]
fn the_sink_thread_writes_every_record_in_order_with_wall_time() {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let hub = hub_with(RingCaps::SESSION);
    hub.attach(spawn(vec![Box::new(Keep(Arc::clone(&kept)))], SINK_QUEUE));
    for n in 0..20 {
        hub.record(
            Process::Comp,
            Draft::new(Level::Info, target("comp"), n.to_string()),
        );
    }
    hub.close();
    let kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
    let expected: Vec<(SystemTime, u64)> = (1..=20).map(|seq| (fixed_wall(), seq)).collect();
    assert_eq!(*kept, expected);
    assert_eq!(hub.sink_drops(), 0);
}

#[test]
fn a_full_sink_queue_drops_records_and_counts_them() {
    // The hub comes first, so that on a failed assert `release` drops
    // before it, and closing the hub cannot wait on the gate forever.
    let hub = hub_with(RingCaps::SESSION);
    let (started_tx, started) = channel();
    let (release, release_rx) = channel();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let gate = Gate {
        started: started_tx,
        release: release_rx,
        seen: Arc::clone(&seen),
    };
    hub.attach(spawn(vec![Box::new(gate)], 1));
    let draft = || Draft::new(Level::Info, target("comp"), "m");
    hub.record(Process::Comp, draft());
    // The thread holds record 1 in the sink, and the queue is empty.
    assert_eq!(started.recv().ok(), Some(1));
    hub.record(Process::Comp, draft());
    hub.record(Process::Comp, draft());
    hub.record(Process::Comp, draft());
    assert_eq!(hub.sink_drops(), 2);
    for _ in 0..2 {
        release.send(()).ok();
    }
    hub.close();
    assert_eq!(*seen.lock().unwrap_or_else(PoisonError::into_inner), [1, 2]);
    assert_eq!(hub.ring_len(), 4, "the ring keeps what the sinks dropped");
}

#[test]
fn a_failed_sink_stops_and_the_others_go_on() {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let hub = hub_with(RingCaps::SESSION);
    hub.attach(spawn(
        vec![Box::new(Broken), Box::new(Keep(Arc::clone(&kept)))],
        SINK_QUEUE,
    ));
    for _ in 0..3 {
        hub.record(Process::Comp, Draft::new(Level::Info, target("comp"), "m"));
    }
    hub.close();
    let seqs: Vec<u64> = kept
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(_, seq)| *seq)
        .collect();
    assert_eq!(seqs, [1, 2, 3]);
}

/// The numbered files in `dir`, sorted, and where `latest.jsonl` points.
fn listing(dir: &Path) -> (Vec<String>, String) {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("{err}"))
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != LATEST)
        .collect();
    names.sort();
    let latest = fs::read_link(dir.join(LATEST))
        .unwrap_or_else(|err| panic!("{err}"))
        .to_string_lossy()
        .into_owned();
    (names, latest)
}

fn record(seq: u64) -> LogRecord {
    LogRecord::stamp(
        Draft::new(Level::Info, target("comp"), "m"),
        seq,
        Duration::ZERO,
        Process::Comp,
    )
}

fn open(dir: &Path, rotation: Rotation) -> JsonlSink {
    JsonlSink::open(dir, rotation).unwrap_or_else(|err| panic!("{err}"))
}

fn write(sink: &mut JsonlSink, seq: u64) {
    sink.write(fixed_wall(), &record(seq))
        .unwrap_or_else(|err| panic!("{err}"));
}

#[test]
fn the_session_rotation() {
    assert_eq!(Rotation::default().max_bytes, 20 * 1024 * 1024);
    assert_eq!(Rotation::default().keep, 5);
}

#[test]
fn the_jsonl_sink_writes_one_json_line_per_record() {
    let tmp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let dir = tmp.path().join("wmonad").join("logs");
    let mut sink = open(&dir, Rotation::SESSION);
    write(&mut sink, 1);
    write(&mut sink, 2);
    let text = fs::read_to_string(dir.join(LATEST)).unwrap_or_else(|err| panic!("{err}"));
    let expected: Vec<String> = [1, 2]
        .into_iter()
        .map(|seq| format_json(&record(seq), Some(fixed_wall())))
        .collect();
    assert_eq!(text.lines().collect::<Vec<_>>(), expected);
    let mode = |path: &Path| {
        fs::metadata(path)
            .unwrap_or_else(|err| panic!("{err}"))
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&sink.current()), 0o600);
}

#[test]
fn the_jsonl_sink_rotates_and_keeps_the_newest_files() {
    let tmp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let dir = tmp.path();
    let line = format_json(&record(1), Some(fixed_wall())).len() as u64 + 1;
    // Two lines fit in a file, and a third starts the next one.
    let rotation = Rotation {
        max_bytes: line * 2,
        keep: 3,
    };
    let mut sink = open(dir, rotation);
    for seq in 1..=4 {
        write(&mut sink, seq);
    }
    assert_eq!(
        listing(dir),
        (
            vec!["wmonad-1.jsonl".to_owned(), "wmonad-2.jsonl".to_owned()],
            "wmonad-2.jsonl".to_owned()
        )
    );
    for seq in 5..=8 {
        write(&mut sink, seq);
    }
    assert_eq!(
        listing(dir),
        (
            vec![
                "wmonad-2.jsonl".to_owned(),
                "wmonad-3.jsonl".to_owned(),
                "wmonad-4.jsonl".to_owned()
            ],
            "wmonad-4.jsonl".to_owned()
        )
    );
    let newest = fs::read_to_string(dir.join(LATEST)).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(newest.lines().count(), 2);
}

#[test]
fn a_new_run_starts_the_next_file() {
    let tmp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let dir = tmp.path();
    let mut first = open(dir, Rotation::SESSION);
    write(&mut first, 1);
    drop(first);
    let second = open(dir, Rotation::SESSION);
    assert_eq!(second.current(), dir.join("wmonad-2.jsonl"));
    assert_eq!(listing(dir).1, "wmonad-2.jsonl");
    let old = fs::read_to_string(dir.join("wmonad-1.jsonl")).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(old.lines().count(), 1, "the old run's file stays");
}

#[test]
fn the_log_dir_is_under_the_xdg_state_dir() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    };
    assert_eq!(
        state_log_dir(env(&[("XDG_STATE_HOME", "/s"), ("HOME", "/h")])),
        Some("/s/wmonad/logs".into())
    );
    assert_eq!(
        state_log_dir(env(&[("XDG_STATE_HOME", "relative"), ("HOME", "/h")])),
        Some("/h/.local/state/wmonad/logs".into())
    );
    assert_eq!(
        state_log_dir(env(&[("HOME", "/h")])),
        Some("/h/.local/state/wmonad/logs".into())
    );
    assert_eq!(state_log_dir(env(&[])), None);
}
