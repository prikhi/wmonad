//! The text and JSON line forms.

use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::{Offset, TimeZone};
use test_assert::{
    assert_ends_with, assert_ok, assert_one, assert_some, assert_starts_with, assert_that, hint,
};
use wmonad_comp::log::{
    Draft, Hub, Level, Location, LogRecord, Process, Target, TextStyle, Value, json_line, text_line,
};

use wmonad_test_support::clock::FakeClock;

use crate::wall0;

/// A record with every part filled in.
#[track_caller]
pub(crate) fn full() -> Arc<LogRecord> {
    let clock = FakeClock::at(wall0());
    let hub = Hub::new(clock.clone());
    clock.advance(Duration::from_millis(1500));
    let mut draft = Draft::new(
        Level::Debug,
        Target::new("comp.input").unwrap(),
        "key press".to_owned(),
    );
    draft.fields = vec![
        ("key".to_owned(), Value::Uint(38)),
        ("delta".to_owned(), Value::Int(-2)),
        ("repeat".to_owned(), Value::Bool(false)),
        ("title".to_owned(), Value::Text("a b=\"c\"".to_owned())),
        ("empty".to_owned(), Value::Text(String::new())),
    ];
    draft.event = Some(1234);
    draft.windows = vec![42, 43];
    draft.generation = Some(3);
    draft.location = Some(Location {
        file: "crates/wmonad-comp/src/input.rs".into(),
        line: 77,
    });
    hub.record(Process::Comp, draft);
    assert_one!("the ring after one record", hub.ring())
}

/// A record with only a level, target and message.
#[track_caller]
pub(crate) fn bare(level: Level, message: &str) -> Arc<LogRecord> {
    let hub = Hub::new(FakeClock::at(wall0()));
    let draft = Draft::new(level, Target::new("wm.layout").unwrap(), message.to_owned());
    hub.record(Process::Wm, draft);
    assert_one!("the ring after one record", hub.ring())
}

fn text(record: &LogRecord, wall: Timestamp, color: bool, zone: TimeZone) -> String {
    let mut out = String::new();
    text_line(&mut out, record, wall, &TextStyle { color, zone });
    out
}

/// The JSON form of `record`.
pub(crate) fn json(record: &LogRecord, wall: Option<Timestamp>) -> String {
    let mut out = String::new();
    json_line(&mut out, record, wall);
    out
}

/// 08:00:01.500 UTC, the full record's wall time.
#[track_caller]
pub(crate) fn wall1() -> Timestamp {
    wall0().checked_add(Duration::from_millis(1500)).unwrap()
}

#[test]
fn text_line_snapshot() {
    insta::assert_snapshot!(text(&full(), wall1(), false, TimeZone::UTC));
}

#[test]
fn text_line_in_color_snapshot() {
    insta::assert_snapshot!(text(&full(), wall1(), true, TimeZone::UTC));
}

#[test]
fn bare_text_lines_snapshot() {
    let lines: String = [Level::Error, Level::Warn, Level::Info, Level::Trace]
        .into_iter()
        .map(|level| text(&bare(level, "laid out"), wall0(), false, TimeZone::UTC))
        .collect();
    insta::assert_snapshot!(lines);
}

#[test]
fn json_line_snapshot() {
    insta::assert_snapshot!(json(&full(), Some(wall1())));
}

#[test]
fn bare_json_line_snapshot() {
    insta::assert_snapshot!(json(&bare(Level::Warn, "laid out"), None));
}

#[test]
fn the_text_time_is_in_the_given_zone() {
    let zone = TimeZone::fixed(Offset::from_hours(-5).unwrap());
    let line = text(&bare(Level::Info, "m"), wall0(), false, zone);
    assert_starts_with!(
        "the text line in a zone five hours behind",
        "03:00:00.000 INFO  wm.layout m",
        &line
    );
}

#[test]
fn json_lines_parse_and_keep_the_message() {
    let tricky = "quote \" backslash \\ tab \t newline \n bell \u{7} del \u{7f} c1 \u{85} rlo \u{202e} ok é 😀";
    let line = json(&bare(Level::Info, tricky), Some(wall0()));
    let value: serde_json::Value = assert_ok(
        &hint!("the JSON read from the line").with(format_args!("{line:?}")),
        serde_json::from_str(&line),
    );
    assert_eq!(value["msg"], tricky);
    assert_eq!(value["wall"], "2026-12-21T08:00:00Z");
    assert_eq!(line.matches('\n').count(), 1);
    assert_ends_with!("the JSON line", "\n", &line);
}

/// Every character a client could use to forge or reorder a line.
pub(crate) const UNSAFE: [char; 22] = [
    '\u{0}', '\u{1b}', '\u{7f}', '\u{85}', '\u{9b}', '\u{061c}', '\u{200e}', '\u{200f}',
    '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}',
    '\u{2069}', '\u{2028}', '\u{2029}', '\n', '\r', '\t',
];

#[test]
fn unsafe_characters_are_escaped_in_both_forms() {
    for c in UNSAFE {
        let message = format!("a{c}b");
        let record = bare(Level::Info, &message);
        let mut field_record = Draft::new(Level::Info, Target::new("wm").unwrap(), "m".to_owned());
        field_record
            .fields
            .push((format!("k{c}"), Value::Text(message)));
        let hub = Hub::new(FakeClock::at(wall0()));
        hub.record(Process::Wm, field_record);
        let with_field = assert_one!("the ring after one record", hub.ring());
        for line in [
            text(&record, wall0(), true, TimeZone::UTC),
            text(&with_field, wall0(), false, TimeZone::UTC),
            json(&record, Some(wall0())),
            json(&with_field, None),
        ] {
            // The color escapes are the sink's own; nothing else may be raw.
            let whole = assert_some(
                &hint!("the line without its line break, from").with(format_args!("{line:?}")),
                line.strip_suffix('\n'),
            );
            let body = without_colors(whole);
            assert_that(
                &hint!("the line's body for the character").with(format_args!("{c:?}")),
                &hint!("no unsafe character written raw"),
                body.as_str(),
                |body| !body.contains(UNSAFE),
            );
        }
    }
}

fn without_colors(line: &str) -> String {
    [
        "\x1b[2m", "\x1b[0m", "\x1b[31m", "\x1b[32m", "\x1b[33m", "\x1b[34m", "\x1b[35m",
    ]
    .iter()
    .fold(line.to_owned(), |acc, code| acc.replace(code, ""))
}

#[test]
fn safe_text_is_written_as_is() {
    let line = text(
        &bare(Level::Info, "é 😀 [x]"),
        wall0(),
        false,
        TimeZone::UTC,
    );
    assert_ends_with!("the text line of safe text", " é 😀 [x]\n", &line);
}
