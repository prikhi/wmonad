//! The session file read back: a line reads as the record it was written
//! from, and anything else is refused.

use proptest::prelude::*;
use test_assert::{assert_contains, assert_err, assert_matches, assert_ok};
use wmonad_comp::log::{Draft, Hub, Level, Location, Process, ReadError, Target, Value, read_line};
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::log::{bare, json_text};

use crate::format::{UNSAFE, full, wall1};
use crate::wall0;

#[test]
fn a_full_line_reads_back_to_its_record() {
    let record = full();
    let line = json_text(&record, Some(wall1()));
    let stored = assert_ok!("the full line read back", read_line(&line));
    assert_eq!(stored.record, *record);
    assert_eq!(stored.wall, Some(wall1()));
    assert_eq!(json_text(&stored.record, stored.wall), line);
}

#[test]
fn a_line_with_no_wall_time_reads_back_without_one() {
    let record = bare(Level::Warn, "laid out");
    let stored = assert_ok!(
        "the bare line read back",
        read_line(&json_text(&record, None))
    );
    assert_eq!(stored.record, *record);
    assert_eq!(stored.wall, None);
}

#[test]
fn every_level_reads_back() {
    for level in [
        Level::Error,
        Level::Warn,
        Level::Info,
        Level::Debug,
        Level::Trace,
    ] {
        let record = bare(level, "m");
        let stored = assert_ok!(
            "a line of each level, read back",
            read_line(&json_text(&record, None))
        );
        assert_eq!(stored.record, *record, "{level:?}");
    }
}

#[test]
fn a_line_with_fields_of_a_wrong_shape_is_refused_saying_what_they_must_be() {
    let line = json_text(&bare(Level::Info, "m"), Some(wall0()));
    let not_an_object = line.replace("}\n", ",\"fields\":[1]}\n");
    let list = assert_err!(
        "a line whose fields are a list, read",
        read_line(&not_an_object)
    );
    assert_contains!(
        "why a line whose fields are a list is refused",
        "an object of text, integer and boolean fields",
        &list.to_string()
    );
    let nested = line.replace("}\n", ",\"fields\":{\"a\":[1]}}\n");
    let field = assert_err!("a line with a list as a field, read", read_line(&nested));
    assert_contains!(
        "why a line with a list as a field is refused",
        "a string, an integer or a boolean",
        &field.to_string()
    );
}

#[test]
fn every_unsafe_character_reads_back() {
    for c in UNSAFE {
        let record = bare(Level::Info, &format!("a{c}b"));
        let line = json_text(&record, Some(wall0()));
        let stored = assert_ok!(
            "a line with an escaped character, read back",
            read_line(&line)
        );
        assert_eq!(stored.record, *record, "{c:?}");
    }
}

#[test]
fn a_half_written_line_is_refused() {
    let line = json_text(&full(), Some(wall1()));
    let half = line.get(..line.len() / 2).unwrap();
    assert_matches!(
        "the first half of a line, read",
        read_line(half),
        Err(ReadError::Shape(_))
    );
}

#[test]
fn a_line_with_a_wrong_part_is_refused() {
    let line = json_text(&bare(Level::Info, "m"), Some(wall0()));
    assert_matches!(
        "a line from an unknown process",
        read_line(&line.replace("\"wm\"", "\"bar\"")),
        Err(ReadError::Process(_))
    );
    assert_matches!(
        "a line with an unknown level",
        read_line(&line.replace("\"info\"", "\"loud\"")),
        Err(ReadError::Level(_))
    );
    assert_matches!(
        "a line whose target is not dotted",
        read_line(&line.replace("\"wm.layout\"", "\"Wm Layout\"")),
        Err(ReadError::Target(_))
    );
    assert_matches!(
        "a line whose wall time is not a time",
        read_line(&line.replace("2026-12-21T08:00:00Z", "yesterday")),
        Err(ReadError::Wall(_))
    );
    assert_matches!(
        "a line with a source file and no line number",
        read_line(&line.replace("}\n", ",\"file\":\"a.rs\"}\n")),
        Err(ReadError::Location)
    );
    assert_err!("a JSON array read as a line", read_line("[1, 2]"));
}

#[test]
fn a_key_a_newer_writer_adds_is_skipped() {
    let record = bare(Level::Info, "m");
    let line = json_text(&record, Some(wall0())).replace("}\n", ",\"span\":\"x\"}\n");
    let stored = assert_ok!("a line with an extra key, read", read_line(&line));
    assert_eq!(stored.record, *record);
}

#[test]
fn a_non_negative_signed_field_reads_as_unsigned_and_writes_the_same() {
    let hub = Hub::new(FakeClock::at(wall0()));
    let mut draft = Draft::new(
        Level::Info,
        Target::new("wm.layout").unwrap(),
        "m".to_owned(),
    );
    draft.fields = vec![("delta".to_owned(), Value::Int(4))];
    hub.record(Process::Wm, draft);
    let record = hub.ring().pop().unwrap();
    let line = json_text(&record, Some(wall0()));
    let stored = assert_ok!("a line with a signed field, read", read_line(&line));
    assert_eq!(
        stored.record.draft().fields,
        vec![("delta".to_owned(), Value::Uint(4))]
    );
    assert_eq!(json_text(&stored.record, stored.wall), line);
}

/// Any text, control and bidi characters included, which `any::<String>`
/// leaves out.
fn text() -> impl Strategy<Value = String> {
    proptest::collection::vec(any::<char>(), 0..12).prop_map(String::from_iter)
}

/// Any field value.
fn value() -> impl Strategy<Value = Value> {
    prop_oneof![
        text().prop_map(Value::Text),
        any::<i64>().prop_map(Value::Int),
        any::<u64>().prop_map(Value::Uint),
        any::<bool>().prop_map(Value::Bool),
    ]
}

proptest! {
    #[test]
    fn any_line_reads_back_and_writes_the_same_line(
        message in text(),
        fields in proptest::collection::vec((text(), value()), 0..4),
        event in any::<Option<u64>>(),
        windows in proptest::collection::vec(any::<u64>(), 0..3),
        generation in any::<Option<u64>>(),
        location in proptest::option::of((text(), any::<u32>())),
    ) {
        let hub = Hub::new(FakeClock::at(wall0()));
        let mut draft = Draft::new(Level::Debug, Target::new("comp.input").unwrap(), message);
        draft.fields = fields;
        draft.event = event;
        draft.windows = windows;
        draft.generation = generation;
        draft.location = location.map(|(file, line)| Location { file: file.into(), line });
        hub.record(Process::Comp, draft);
        let record = hub.ring().pop().unwrap();
        let line = json_text(&record, Some(wall0()));
        let stored = assert_ok!("a generated line, read back", read_line(&line));
        prop_assert_eq!(json_text(&stored.record, stored.wall), line);
    }
}
