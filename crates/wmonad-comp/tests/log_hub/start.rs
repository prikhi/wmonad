//! Picking the sinks for a run, and color.

use std::ffi::{OsStr, OsString};
use std::fs;

use jiff::tz::TimeZone;
use wmonad_comp::log::{LogEnv, LogTo, session_sinks, use_color, zone_or_utc};

#[test]
fn color_only_on_a_terminal_without_no_color() {
    let cases: [(bool, Option<&OsStr>, bool); 6] = [
        (true, None, true),
        (true, Some(OsStr::new("")), true),
        (true, Some(OsStr::new("1")), false),
        (true, Some(OsStr::new("0")), false),
        (false, None, false),
        (false, Some(OsStr::new("1")), false),
    ];
    for (terminal, no_color, want) in cases {
        assert_eq!(
            use_color(terminal, no_color),
            want,
            "{terminal} {no_color:?}"
        );
    }
}

fn env_with_state(state: &std::path::Path) -> LogEnv {
    LogEnv {
        xdg_state_home: Some(state.as_os_str().to_owned()),
        home: Some(OsString::from("/nonexistent")),
        ..LogEnv::default()
    }
}

fn sink_names(to: LogTo, env: &LogEnv) -> (Vec<String>, Vec<String>) {
    let sinks = session_sinks(to, env);
    let names = sinks.sinks.iter().map(|s| s.name().to_owned()).collect();
    (names, sinks.notes)
}

#[test]
fn a_headless_run_logs_to_stderr_and_leaves_the_state_dir_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let (names, notes) = sink_names(LogTo::Stderr, &env_with_state(tmp.path()));
    assert_eq!(names, ["stderr"]);
    assert_eq!(notes, Vec::<String>::new());
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
}

#[test]
fn a_nested_run_logs_to_stderr_and_the_session_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (names, notes) = sink_names(LogTo::StderrAndFile, &env_with_state(tmp.path()));
    assert_eq!(names, ["stderr", "file"]);
    assert_eq!(notes, Vec::<String>::new());
    assert!(tmp.path().join("wmonad/logs/wmonad-1.jsonl").exists());
}

#[test]
fn an_unusable_log_dir_leaves_stderr_only_and_says_why() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("not-a-dir");
    fs::write(&file, "").unwrap();
    let (names, notes) = sink_names(LogTo::StderrAndFile, &env_with_state(&file));
    assert_eq!(names, ["stderr"]);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with("no log file: "), "{notes:?}");
}

#[test]
fn no_usable_state_path_leaves_stderr_only_and_says_why() {
    let env = LogEnv {
        xdg_state_home: Some(OsString::from("relative")),
        ..LogEnv::default()
    };
    let (names, notes) = sink_names(LogTo::StderrAndFile, &env);
    assert_eq!(names, ["stderr"]);
    assert_eq!(notes.len(), 1);
}

#[test]
fn a_missing_time_zone_falls_back_to_utc_and_says_so() {
    let (zone, note) = zone_or_utc(TimeZone::get("Nowhere/Never"));
    assert_eq!(zone, TimeZone::UTC);
    let note = note.unwrap();
    assert!(note.starts_with("stderr shows UTC: "), "{note}");
}

#[test]
fn a_found_time_zone_is_used_without_a_note() {
    let fixed = TimeZone::fixed(jiff::tz::Offset::from_hours(2).unwrap());
    let (zone, note) = zone_or_utc(Ok(fixed.clone()));
    assert_eq!(zone, fixed);
    assert_eq!(note, None);
}

#[test]
fn a_zone_note_is_passed_on() {
    let env = LogEnv {
        zone_note: Some("stderr shows UTC: no zone".to_owned()),
        ..LogEnv::default()
    };
    let (names, notes) = sink_names(LogTo::Stderr, &env);
    assert_eq!(names, ["stderr"]);
    assert_eq!(notes, ["stderr shows UTC: no zone"]);
}
