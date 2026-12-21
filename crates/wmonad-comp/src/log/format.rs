//! The text and JSON forms of a record, which the sinks write.
//!
//! Both are pure, so tests can pin them with fixed records and a fixed
//! wall-clock time.

use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use super::record::{Level, LogRecord, Value};

/// The ANSI code that resets every style.
const RESET: &str = "\x1b[0m";
/// The ANSI code for dim text, for the time.
const DIM: &str = "\x1b[2m";

/// The ANSI code for a level's color.
const fn level_color(level: Level) -> &'static str {
    match level {
        Level::Error => "\x1b[1;31m",
        Level::Warn => "\x1b[1;33m",
        Level::Info => "\x1b[1;32m",
        Level::Debug => "\x1b[1;34m",
        Level::Trace => "\x1b[1;35m",
    }
}

/// The text form of a record, without a newline.
///
/// It looks like `12:01:02.345 DEBUG comp.input ev=1234 win=42 key press`,
/// followed by the fields as `name=value`. The time is the UTC time of
/// day of `wall`. With `color`, the time is dim and the level has its
/// color.
#[must_use]
pub fn format_text(record: &LogRecord, wall: SystemTime, color: bool) -> String {
    let mut line = String::new();
    let (hours, minutes, seconds, nanos) = time_of_day(wall);
    let millis = nanos / 1_000_000;
    let time = format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}");
    let level = record.level.upper();
    if color {
        let level_color = level_color(record.level);
        write!(line, "{DIM}{time}{RESET} {level_color}{level}{RESET}").ok();
    } else {
        write!(line, "{time} {level}").ok();
    }
    write!(line, " {}", record.target).ok();
    if let Some(event) = record.event {
        write!(line, " ev={event}").ok();
    }
    if !record.windows.is_empty() {
        let windows: Vec<String> = record.windows.iter().map(u64::to_string).collect();
        write!(line, " win={}", windows.join(",")).ok();
    }
    line.push(' ');
    push_one_line(&mut line, &record.message);
    for field in &record.fields {
        write!(line, " {}=", field.name).ok();
        match &field.value {
            Value::Text(text) if needs_quotes(text) => {
                write!(line, "{text:?}").ok();
            }
            value => {
                write!(line, "{value}").ok();
            }
        }
    }
    line
}

/// The JSON form of a record: one object, without a newline.
///
/// The keys come in a fixed order. `wall` is the UTC time in RFC 3339
/// form, and it is left out when `wall` is `None`. A missing event,
/// generation or location is `null`.
#[must_use]
pub fn format_json(record: &LogRecord, wall: Option<SystemTime>) -> String {
    let mut line = String::new();
    write!(
        line,
        "{{\"seq\":{},\"mono_ns\":{}",
        record.seq,
        record.mono.as_nanos()
    )
    .ok();
    if let Some(wall) = wall {
        line.push_str(",\"wall\":\"");
        line.push_str(&rfc3339(wall));
        line.push('"');
    }
    write!(
        line,
        ",\"process\":\"{}\",\"level\":\"{}\",\"target\":\"{}\",\"msg\":",
        record.process.name(),
        record.level.lower(),
        record.target
    )
    .ok();
    push_json_string(&mut line, &record.message);
    line.push_str(",\"event\":");
    push_json_option(&mut line, record.event);
    line.push_str(",\"windows\":[");
    let windows: Vec<String> = record.windows.iter().map(u64::to_string).collect();
    line.push_str(&windows.join(","));
    line.push_str("],\"generation\":");
    push_json_option(&mut line, record.generation);
    line.push_str(",\"file\":");
    match &record.location {
        Some(location) => {
            push_json_string(&mut line, &location.file);
            write!(line, ",\"line\":{}", location.line).ok();
        }
        None => line.push_str("null,\"line\":null"),
    }
    line.push_str(",\"fields\":{");
    for (index, field) in record.fields.iter().enumerate() {
        if index > 0 {
            line.push(',');
        }
        push_json_string(&mut line, &field.name);
        line.push(':');
        match &field.value {
            Value::Text(text) => push_json_string(&mut line, text),
            value => {
                write!(line, "{value}").ok();
            }
        }
    }
    line.push_str("}}");
    line
}

/// The UTC time in RFC 3339 form with microseconds, such as
/// `2026-12-21T06:40:44.123456Z`. A time before 1970 counts as 1970.
#[must_use]
pub fn rfc3339(wall: SystemTime) -> String {
    let since = wall.duration_since(UNIX_EPOCH).unwrap_or_default();
    let (year, month, day) = civil_from_days(since.as_secs() / 86_400);
    let (hours, minutes, seconds, nanos) = time_of_day(wall);
    let micros = nanos / 1_000;
    format!("{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}.{micros:06}Z")
}

/// The UTC hours, minutes, seconds and nanoseconds of `wall`.
fn time_of_day(wall: SystemTime) -> (u64, u64, u64, u32) {
    let since = wall.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs() % 86_400;
    (
        secs / 3_600,
        secs / 60 % 60,
        secs % 60,
        since.subsec_nanos(),
    )
}

/// The year, month and day of a day count since 1970-01-01, in the
/// proleptic Gregorian calendar. This is Howard Hinnant's
/// `civil_from_days`, for days on or after 1970.
const fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, day)
}

/// True when a text value needs quotes to stay one `name=value` token.
fn needs_quotes(text: &str) -> bool {
    text.is_empty()
        || text
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '=')
}

/// Add `text` with its line breaks escaped, so a record stays one line.
fn push_one_line(line: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '\n' => line.push_str("\\n"),
            '\r' => line.push_str("\\r"),
            c => line.push(c),
        }
    }
}

/// Add `text` as a JSON string.
fn push_json_string(line: &mut String, text: &str) {
    line.push('"');
    for c in text.chars() {
        match c {
            '"' => line.push_str("\\\""),
            '\\' => line.push_str("\\\\"),
            '\n' => line.push_str("\\n"),
            '\r' => line.push_str("\\r"),
            '\t' => line.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                write!(line, "\\u{:04x}", u32::from(c)).ok();
            }
            c => line.push(c),
        }
    }
    line.push('"');
}

/// Add a number, or `null` for `None`.
fn push_json_option(line: &mut String, value: Option<u64>) {
    match value {
        Some(n) => {
            write!(line, "{n}").ok();
        }
        None => line.push_str("null"),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn at(secs: u64, nanos: u32) -> SystemTime {
        UNIX_EPOCH + Duration::new(secs, nanos)
    }

    #[test]
    fn the_epoch() {
        assert_eq!(rfc3339(at(0, 0)), "1970-01-01T00:00:00.000000Z");
    }

    #[test]
    fn a_leap_day() {
        // 2024-02-29T12:34:56.789012Z
        assert_eq!(
            rfc3339(at(1_709_210_096, 789_012_345)),
            "2024-02-29T12:34:56.789012Z"
        );
    }

    #[test]
    fn the_last_second_of_a_year() {
        assert_eq!(rfc3339(at(1_798_761_599, 0)), "2026-12-31T23:59:59.000000Z");
    }

    #[test]
    fn a_time_before_the_epoch_counts_as_the_epoch() {
        let before = UNIX_EPOCH - Duration::from_secs(5);
        assert_eq!(rfc3339(before), "1970-01-01T00:00:00.000000Z");
    }

    #[test]
    fn quotes_only_where_a_token_would_break() {
        assert!(!needs_quotes("/run/user/1000/wmonad"));
        assert!(needs_quotes("two words"));
        assert!(needs_quotes("a=b"));
        assert!(needs_quotes(""));
    }
}
