//! What `wmonad-compositor` shows a person outside a session: its
//! versions, its help, a refused command line, and the session log that
//! `wmonad log` reads. Everything else
//! it says goes through the log. Only this module writes to stdout, and to
//! stderr outside the log.

use std::io::{self, IsTerminal as _, Write};

/// Write `text` and a newline to stdout.
///
/// # Errors
///
/// Fails when stdout cannot be written.
#[expect(
    clippy::disallowed_methods,
    reason = "the version line and the help are the compositor's output"
)]
pub(crate) fn show_line(text: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.write_all(b"\n")
}

/// Run `write` on stdout, and whether stdout is a terminal, which decides
/// the color of `wmonad log`'s text.
#[expect(
    clippy::disallowed_methods,
    reason = "the session log is the output of wmonad log"
)]
pub(crate) fn with_stdout<T>(write: impl FnOnce(&mut io::StdoutLock<'static>, bool) -> T) -> T {
    let stdout = io::stdout();
    let is_terminal = stdout.is_terminal();
    write(&mut stdout.lock(), is_terminal)
}

/// Write `text` and a newline to stderr, for what the compositor says
/// before or without a log of its own: a refused command line, and
/// `wmonad log`'s errors and notes. Each control character in `text`
/// other than a newline or a tab shows as an escape (see [`escaped`]).
#[expect(
    clippy::disallowed_methods,
    reason = "a refused command line and wmonad log's errors and notes are their output"
)]
pub(crate) fn show_error(text: &str) {
    let mut err = io::stderr().lock();
    match err
        .write_all(escaped(text).as_bytes())
        .and_then(|()| err.write_all(b"\n"))
    {
        // Nothing is left to tell a person whose stderr cannot be written.
        Ok(()) | Err(_) => {}
    }
}

/// `text` with each control character other than a newline or a tab
/// shown as `\u{XXXX}`, its code point in hex with at least four digits,
/// as the front door shows its own errors (`docs/architecture.md`, "Text
/// on stderr"). A file or session name can hold such a character, and
/// written raw it would act on the terminal.
fn escaped(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() && c != '\n' && c != '\t' {
            // A control character is at most U+009F, so four digits hold it.
            shown.push_str("\\u{");
            for shift in [12, 8, 4, 0] {
                let digit = (u32::from(c) >> shift) & 0xf;
                shown.push(char::from_digit(digit, 16).unwrap_or('0'));
            }
            shown.push('}');
        } else {
            shown.push(c);
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::escaped;

    #[test]
    fn a_control_character_shows_as_its_escape_and_a_newline_or_tab_as_written() {
        assert_eq!(
            escaped("a\u{1b}[31m\tb\nc\u{7f}\u{9b}é"),
            "a\\u{001b}[31m\tb\nc\\u{007f}\\u{009b}é"
        );
    }
}
