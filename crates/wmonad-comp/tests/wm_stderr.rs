//! The WM's stdout and stderr in the log hub, one `wm.stderr` record of
//! the WM per line (ADR 0038; `just test-rust wm_stderr`).

#![expect(
    clippy::expect_used,
    reason = "the tests' helpers are test code and should fail loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use test_assert::{assert_one, assert_that, hint};
use wmonad_comp::log::{Hub, Level, LiveFilter, LogRecord, MESSAGE_MAX, Process, Value};
use wmonad_comp::wm::output::read_lines;
use wmonad_comp::wm::{Wm, WmOutput};
use wmonad_test_support::bytes::Chunks;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::log::Probe;
use wmonad_test_support::wm::FakeWmProgram;

/// How long a test waits for a line of a real WM process.
const LINE_WAIT: Duration = Duration::from_secs(5);

/// A live filter of `directives`.
#[track_caller]
fn filter(directives: &str) -> LiveFilter {
    LiveFilter::new(directives.parse().expect("the directives parse"))
}

/// `record` is a `wm.stderr` record of the WM at `info`.
#[track_caller]
fn assert_stderr_line(record: &LogRecord) {
    assert_eq!(record.process(), Process::Wm);
    assert_eq!(record.draft().level, Level::Info);
    assert_eq!(record.draft().target.as_str(), "wm.stderr");
}

/// The records the hub keeps once `pipe` is read to its end under
/// `filter`, each checked to be a line of the WM.
#[track_caller]
fn read(pipe: Chunks, filter: &LiveFilter) -> Vec<Arc<LogRecord>> {
    let hub = Hub::new(FakeClock::at(Timestamp::UNIX_EPOCH));
    read_lines(pipe, &hub, filter);
    let ring = hub.ring();
    for record in &ring {
        assert_stderr_line(record);
    }
    ring
}

/// The message of each record of `bytes`, read `step` bytes at a time
/// under `info`.
#[track_caller]
fn messages(bytes: &[u8], step: usize) -> Vec<String> {
    read(Chunks::split(bytes, step), &filter("info"))
        .iter()
        .map(|record| record.draft().message.clone())
        .collect()
}

/// The one record of `bytes`, read `step` bytes at a time under `info`.
#[track_caller]
fn one(bytes: &[u8], step: usize) -> Arc<LogRecord> {
    let ring = read(Chunks::split(bytes, step), &filter("info"));
    Arc::clone(assert_one(&hint!("the records of the line"), &ring))
}

/// `count` bytes of `byte`, then a newline.
fn line_of(byte: u8, count: usize) -> Vec<u8> {
    let mut line = vec![byte; count];
    line.push(b'\n');
    line
}

/// The `message_bytes` field alone, with `bytes`.
fn cut_at(bytes: u64) -> Vec<(String, Value)> {
    vec![("message_bytes".to_owned(), Value::Uint(bytes))]
}

#[test]
fn each_line_is_a_record_in_order() {
    assert_eq!(messages(b"one\ntwo\n", 4096), ["one", "two"]);
}

#[test]
fn a_line_split_across_reads_is_one_record() {
    assert_eq!(
        messages(b"first line\nsecond\n", 3),
        ["first line", "second"]
    );
}

#[test]
fn a_last_line_with_no_newline_is_a_record() {
    assert_eq!(messages(b"one\nthe last wo", 4096), ["one", "the last wo"]);
}

#[test]
fn a_blank_line_is_a_record() {
    assert_eq!(messages(b"one\n\ntwo\n", 4096), ["one", "", "two"]);
}

#[test]
fn a_byte_that_is_not_utf8_shows_as_a_replacement() {
    assert_eq!(messages(b"a\xffb\n", 4096), ["a\u{fffd}b"]);
}

#[test]
fn a_line_at_the_cap_is_whole() {
    let record = one(&line_of(b'x', MESSAGE_MAX), 4096);
    assert_eq!(record.draft().message, "x".repeat(MESSAGE_MAX));
    assert_eq!(record.draft().fields, []);
}

#[test]
fn a_long_line_is_cut_and_says_how_long_it_was() {
    let mut bytes = line_of(b'x', 20_000);
    bytes.extend_from_slice(b"next\n");
    let ring = read(Chunks::split(&bytes, 1000), &filter("info"));
    assert_eq!(ring.len(), 2);
    assert_eq!(ring[0].draft().message, "x".repeat(MESSAGE_MAX));
    assert_eq!(ring[0].draft().fields, cut_at(20_000));
    assert_eq!(ring[1].draft().message, "next");
    assert_eq!(ring[1].draft().fields, []);
}

#[test]
fn a_cut_line_holds_no_more_memory_than_the_cap() {
    let record = one(&line_of(b'x', 20_000), 1000);
    assert_that!(
        "the capacity of the cut line",
        "no more than the cap",
        &record.draft().message.capacity(),
        |capacity| *capacity <= MESSAGE_MAX
    );
}

#[test]
fn a_cut_line_ends_before_a_character_it_would_split() {
    // The cap keeps three of the emoji's four bytes.
    let line = format!("{}\u{1f600}\n", "x".repeat(MESSAGE_MAX - 3));
    let record = one(line.as_bytes(), 4096);
    assert_eq!(record.draft().message, "x".repeat(MESSAGE_MAX - 3));
    assert_eq!(record.draft().fields, cut_at(16_385));
}

#[test]
fn bytes_that_are_not_utf8_are_cut_to_the_cap_once_shown() {
    // Each byte shows as a three-byte replacement, past the cap.
    let record = one(&line_of(0xff, 6000), 4096);
    assert_eq!(record.draft().message, "\u{fffd}".repeat(MESSAGE_MAX / 3));
    assert_eq!(record.draft().fields, cut_at(6000));
    assert_that!(
        "the capacity of the cut line",
        "no more than the cap",
        &record.draft().message.capacity(),
        |capacity| *capacity <= MESSAGE_MAX
    );
}

#[test]
fn the_live_filter_mutes_the_lines() {
    assert_eq!(
        read(
            Chunks::split(b"one\ntwo\n", 4096),
            &filter("info,wm.stderr=off")
        ),
        []
    );
    assert_eq!(
        read(
            Chunks::split(b"one\n", 4096),
            &filter("info,wm.stderr=info")
        )
        .len(),
        1
    );
}

#[test]
fn a_change_to_the_live_filter_mutes_the_lines_after_it() {
    let live = filter("info");
    let changer = live.clone();
    let pipe = Chunks::new(vec![b"before\n".to_vec(), b"after\n".to_vec()]).before_each(move |n| {
        if n == 1 {
            changer
                .change(&"wm.stderr=off".parse().expect("the change parses"))
                .expect("the change applies");
        }
    });
    let ring = read(pipe, &live);
    let record = assert_one(&hint!("the records before the change"), &ring);
    assert_eq!(record.draft().message, "before");
}

#[test]
fn waits_each_line_a_crashed_wm_wrote_reaches_the_hub() {
    let hub = Hub::new(FakeClock::at(Timestamp::UNIX_EPOCH));
    let (probe, seen) = Probe::new("probe");
    hub.attach(vec![Box::new(probe)]).expect("attach the probe");
    let output = WmOutput::Logged {
        hub: Arc::clone(&hub),
        filter: filter("info"),
    };
    // Its stdout, then its stderr, whose last line has no newline: only
    // end of file ends that line, so it arrives only once the WM exits and
    // no write end is left open.
    let command = FakeWmProgram::writes("out\n", "err\nthe last wo", 3).command();
    let mut wm = Wm::spawn(&command.program, &command.args, &output).expect("spawn the WM");
    let status = wm.child_mut().wait().expect("wait for the WM");
    assert_eq!(status.code(), Some(3));
    let mut lines = Vec::new();
    for _ in 0..3 {
        let record = seen
            .recv_timeout(LINE_WAIT)
            .expect("a line of the WM")
            .record;
        assert_stderr_line(&record);
        lines.push(record.draft().message.clone());
    }
    assert_eq!(lines, ["out", "err", "the last wo"]);
}
