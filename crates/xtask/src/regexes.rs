//! Regular expressions written in xtask's own source.

use regex::Regex;

/// The regex for `text`, a pattern fixed in xtask's source. Every such
/// pattern runs in a test, so a pattern that does not compile fails there
/// first, and this cannot fail in a check run.
pub(crate) fn pattern(text: &str) -> Regex {
    Regex::new(text).unwrap_or_else(|err| unreachable!("a fixed pattern compiles: {err}"))
}
