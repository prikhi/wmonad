//! The two line forms a record is written in: text for stderr and JSON
//! for the session file.
//!
//! A record can hold anything a client sends, such as a window title. So
//! both forms escape every control character and every character that
//! reorders text on a terminal (bidi controls), plus the Unicode line and
//! paragraph separators.

use std::fmt::Write as _;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::record::{Level, LogRecord, Value};

/// Whether `c` must be escaped in either form.
const fn needs_escape(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{2028}'
                | '\u{2029}'
        )
}

/// How the text form looks.
#[derive(Clone, Debug)]
pub struct TextStyle {
    /// Color the level and dim the time, with ANSI escapes.
    pub color: bool,
    /// The time zone the time of day is shown in.
    pub zone: TimeZone,
}

/// The text form, ending in a newline:
/// `12:01:02.345 DEBUG comp.input ev=1234 win=42 key press k=v`.
pub fn text_line(out: &mut String, record: &LogRecord, wall: Timestamp, style: &TextStyle) {
    let d = record.draft();
    let time = style.zone.to_datetime(wall);
    if style.color {
        out.push_str("\x1b[2m");
    }
    write!(out, "{}", time.strftime("%H:%M:%S%.3f")).unwrap_or_default();
    if style.color {
        write!(
            out,
            "\x1b[0m \x1b[{}m{:<5}\x1b[0m ",
            color(d.level),
            d.level.upper()
        )
        .unwrap_or_default();
    } else {
        write!(out, " {:<5} ", d.level.upper()).unwrap_or_default();
    }
    out.push_str(d.target.as_str());
    if let Some(event) = d.event {
        write!(out, " ev={event}").unwrap_or_default();
    }
    for (i, win) in d.windows.iter().enumerate() {
        out.push_str(if i == 0 { " win=" } else { "," });
        write!(out, "{win}").unwrap_or_default();
    }
    out.push(' ');
    push_text(out, &d.message);
    for (key, value) in &d.fields {
        out.push(' ');
        push_text_token(out, key);
        out.push('=');
        match value {
            Value::Text(text) => push_text_token(out, text),
            Value::Int(n) => {
                write!(out, "{n}").unwrap_or_default();
            }
            Value::Uint(n) => {
                write!(out, "{n}").unwrap_or_default();
            }
            Value::Bool(b) => {
                write!(out, "{b}").unwrap_or_default();
            }
        }
    }
    out.push('\n');
}

/// The ANSI color code of a level.
const fn color(level: Level) -> u8 {
    match level {
        Level::Error => 31,
        Level::Warn => 33,
        Level::Info => 32,
        Level::Debug => 34,
        Level::Trace => 35,
    }
}

/// Text with backslashes doubled and unsafe characters as `\u{…}`.
fn push_text(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if needs_escape(c) => {
                write!(out, "\\u{{{:04x}}}", u32::from(c)).unwrap_or_default();
            }
            c => out.push(c),
        }
    }
}

/// A key or a text value: quoted when it is empty or holds a space, `=`
/// or `"`, so a reader can split the line on spaces.
fn push_text_token(out: &mut String, text: &str) {
    let quote = text.is_empty() || text.contains([' ', '=', '"']);
    if quote {
        out.push('"');
        for c in text.chars() {
            if c == '"' {
                out.push_str("\\\"");
            } else {
                let mut one = [0; 4];
                push_text(out, c.encode_utf8(&mut one));
            }
        }
        out.push('"');
    } else {
        push_text(out, text);
    }
}

/// The JSON form, one object ending in a newline. `wall` is left out when
/// it is `None`, as the goldens do.
pub fn json_line(out: &mut String, record: &LogRecord, wall: Option<Timestamp>) {
    let d = record.draft();
    write!(
        out,
        "{{\"seq\":{},\"mono_ns\":{}",
        record.seq(),
        record.mono().as_nanos()
    )
    .unwrap_or_default();
    if let Some(wall) = wall {
        write!(out, ",\"wall\":\"{wall}\"").unwrap_or_default();
    }
    write!(
        out,
        ",\"process\":\"{}\",\"level\":\"{}\",\"target\":",
        record.process().name(),
        d.level.lower()
    )
    .unwrap_or_default();
    push_json_string(out, d.target.as_str());
    out.push_str(",\"msg\":");
    push_json_string(out, &d.message);
    if !d.fields.is_empty() {
        out.push_str(",\"fields\":{");
        for (i, (key, value)) in d.fields.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_string(out, key);
            out.push(':');
            match value {
                Value::Text(text) => push_json_string(out, text),
                Value::Int(n) => {
                    write!(out, "{n}").unwrap_or_default();
                }
                Value::Uint(n) => {
                    write!(out, "{n}").unwrap_or_default();
                }
                Value::Bool(b) => {
                    write!(out, "{b}").unwrap_or_default();
                }
            }
        }
        out.push('}');
    }
    if let Some(event) = d.event {
        write!(out, ",\"event\":{event}").unwrap_or_default();
    }
    if !d.windows.is_empty() {
        out.push_str(",\"windows\":[");
        for (i, win) in d.windows.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write!(out, "{win}").unwrap_or_default();
        }
        out.push(']');
    }
    if let Some(generation) = d.generation {
        write!(out, ",\"gen\":{generation}").unwrap_or_default();
    }
    if let Some(location) = &d.location {
        out.push_str(",\"file\":");
        push_json_string(out, &location.file);
        write!(out, ",\"line\":{}", location.line).unwrap_or_default();
    }
    out.push_str("}\n");
}

/// A JSON string with every unsafe character as `\uXXXX`.
fn push_json_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if needs_escape(c) => {
                write!(out, "\\u{:04x}", u32::from(c)).unwrap_or_default();
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
