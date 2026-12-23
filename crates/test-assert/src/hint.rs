//! The texts an assertion takes: what the value is, and what is expected.

use std::fmt::{self, Display};

/// The most characters a hint literal may have. Rust needs no limit. The
/// Haskell library beside this crate, `wmonad:test-assert`, needs one,
/// and the two share one rule while they live in one repository. Drop the
/// limit when this crate leaves the repository.
const MAX_LENGTH: usize = 80;

/// What a value is, in the words of the test: the start of a failure's
/// message.
///
/// Make one from a string literal with [`hint!`](crate::hint), which checks
/// the literal while the test compiles. Add what only the running test
/// knows with [`Hint::with`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint(String);

impl Hint {
    /// The hint of a literal that [`checked`] passed. The `hint!` macro
    /// calls this. Call the macro, not this function.
    #[doc(hidden)]
    #[must_use]
    pub fn from_checked(text: &'static str) -> Self {
        Self(text.to_owned())
    }

    /// The hint with a detail after it, such as the input of this turn of
    /// a loop. The detail loses the spaces at its ends. A detail of only
    /// spaces adds nothing.
    ///
    /// ```
    /// use test_assert::hint;
    ///
    /// let turn = hint!("the reply to request").with(3);
    /// assert_eq!(turn.to_string(), "the reply to request 3");
    /// ```
    #[must_use]
    pub fn with(mut self, detail: impl Display) -> Self {
        let shown = detail.to_string();
        let shown = shown.trim_matches(is_space_char);
        if !shown.is_empty() {
            self.0.push(' ');
            self.0.push_str(shown);
        }
        self
    }
}

impl Display for Hint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The literal itself when it says something. In a `const`, a literal that
/// is empty, starts or ends with a space, or is too long stops the build
/// with a message that says which. The `hint!` macro calls this.
///
/// # Panics
///
/// When the text breaks one of the rules.
#[doc(hidden)]
#[must_use]
pub const fn checked(text: &'static str) -> &'static str {
    let bytes = text.as_bytes();
    let (Some(&first), Some(&last)) = (bytes.first(), bytes.last()) else {
        panic!("This hint is empty. Say what the value is, such as \"the parsed reply\".");
    };
    assert!(
        has_ink(bytes),
        "This hint is only spaces. Say what the value is, such as \"the parsed reply\"."
    );
    assert!(
        !is_space(first) && !starts_with_no_break_space(bytes),
        "This hint starts with a space. Take the space away."
    );
    assert!(
        !is_space(last) && !ends_with_no_break_space(bytes),
        "This hint ends with a space. Take the space away."
    );
    assert!(
        char_count(bytes) <= MAX_LENGTH,
        "This hint is longer than 80 characters. Say what the value is in fewer words, and add the rest with `Hint::with`."
    );
    text
}

/// A space, a tab, a line break, a vertical tab or a form feed.
const fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// The same characters as [`is_space`], and the no-break space, for a
/// detail that is trimmed while the test runs.
const fn is_space_char(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{a0}')
}

/// Whether a byte that is no space is in the text. The two bytes of a
/// no-break space count as a space.
const fn has_ink(bytes: &[u8]) -> bool {
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == 0xc2 && at + 1 < bytes.len() && bytes[at + 1] == 0xa0 {
            at += 2;
        } else if is_space(bytes[at]) {
            at += 1;
        } else {
            return true;
        }
    }
    false
}

/// Whether the text starts with a no-break space, which is two bytes.
const fn starts_with_no_break_space(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == 0xc2 && bytes[1] == 0xa0
}

/// Whether the text ends with a no-break space, which is two bytes.
const fn ends_with_no_break_space(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[bytes.len() - 2] == 0xc2 && bytes[bytes.len() - 1] == 0xa0
}

/// How many characters the text has: every byte that starts one.
const fn char_count(bytes: &[u8]) -> usize {
    let mut count = 0;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] & 0xc0 != 0x80 {
            count += 1;
        }
        at += 1;
    }
    count
}

/// A [`Hint`](crate::Hint) from a string literal, checked while the test
/// compiles.
///
/// A literal that is empty, only spaces, longer than 80 characters, or
/// has a space at either end does not compile. A space here is one of
/// seven characters: the space, the tab, the line feed, the carriage
/// return, the vertical tab, the form feed and the no-break space.
/// [`Hint::with`] trims a detail by the same seven.
///
/// ```
/// use test_assert::hint;
///
/// assert_eq!(hint!("the parsed reply").to_string(), "the parsed reply");
/// ```
///
/// ```compile_fail
/// let empty = test_assert::hint!("");
/// ```
///
/// ```compile_fail
/// let spaced = test_assert::hint!(" the parsed reply");
/// ```
///
/// ```compile_fail
/// let spaced = test_assert::hint!("the parsed reply\n");
/// ```
///
/// ```compile_fail
/// let blank = test_assert::hint!(" \t ");
/// ```
///
/// ```compile_fail
/// let long = test_assert::hint!(
///     "the reply that the compositor sends back once the first session start has passed!"
/// );
/// ```
#[macro_export]
macro_rules! hint {
    ($text:literal) => {
        $crate::Hint::from_checked(const { $crate::checked($text) })
    };
}
