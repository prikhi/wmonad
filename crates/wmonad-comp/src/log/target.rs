//! Targets: the dotted names that say where a record comes from.
//!
//! Rust targets come from module paths, so nobody writes one by hand:
//! `wmonad_comp::input::keyboard` becomes `comp.input.keyboard`.

use std::fmt;

/// The most bytes a target may have.
pub const MAX_TARGET_BYTES: usize = 64;

/// A dotted, lower-case name such as `comp.input`.
///
/// It matches `[a-z][a-z0-9_]*(\.[a-z0-9_]+)*` and has
/// [`MAX_TARGET_BYTES`] bytes or fewer.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Target(String);

/// Why a string is not a valid target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetError {
    /// The string is empty.
    Empty,
    /// The string has more than [`MAX_TARGET_BYTES`] bytes.
    TooLong,
    /// The string does not start with a lower-case letter.
    BadStart,
    /// A segment between two dots is empty.
    EmptySegment,
    /// The string holds a character other than `a-z`, `0-9`, `_` or `.`.
    BadCharacter,
}

impl fmt::Display for TargetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "a log target cannot be empty",
            Self::TooLong => "a log target has 64 bytes or fewer",
            Self::BadStart => "a log target starts with a lower-case letter",
            Self::EmptySegment => "a log target has no empty segment between dots",
            Self::BadCharacter => "a log target holds only a-z, 0-9, _ and dots",
        })
    }
}

impl std::error::Error for TargetError {}

impl Target {
    /// Check `name` and make it a target.
    ///
    /// # Errors
    ///
    /// Returns why `name` does not match the target syntax.
    pub fn new(name: &str) -> Result<Self, TargetError> {
        let first = name.bytes().next().ok_or(TargetError::Empty)?;
        if name.len() > MAX_TARGET_BYTES {
            return Err(TargetError::TooLong);
        }
        if !first.is_ascii_lowercase() {
            return Err(TargetError::BadStart);
        }
        for segment in name.split('.') {
            if segment.is_empty() {
                return Err(TargetError::EmptySegment);
            }
            if !segment.bytes().all(is_target_byte) {
                return Err(TargetError::BadCharacter);
            }
        }
        Ok(Self(name.to_owned()))
    }

    /// The target for a Rust module path.
    ///
    /// - `wmonad_comp` and `wmonad_compositor` become `comp`.
    /// - Any other `wmonad_<name>` crate becomes `comp.<name>`.
    /// - `smithay` stays `smithay`.
    /// - Any other crate is part of Smithay's stack and becomes
    ///   `smithay.<crate>`.
    ///
    /// The rest of the path follows, with `::` as `.`. Characters that a
    /// target cannot hold become `_`. A path too long for a target keeps
    /// as many whole segments as fit.
    #[must_use]
    pub fn from_module_path(path: &str) -> Self {
        let mut segments = path.split("::").map(clean_segment);
        let root = segments.next().unwrap_or_default();
        let mut name = match root.as_str() {
            "wmonad_comp" | "wmonad_compositor" | "" => "comp".to_owned(),
            "smithay" => "smithay".to_owned(),
            other => other
                .strip_prefix("wmonad_")
                .map_or_else(|| format!("smithay.{other}"), |rest| format!("comp.{rest}")),
        };
        if name.len() > MAX_TARGET_BYTES {
            "smithay".clone_into(&mut name);
        }
        for segment in segments {
            if segment.is_empty() || name.len() + 1 + segment.len() > MAX_TARGET_BYTES {
                break;
            }
            name.push('.');
            name.push_str(&segment);
        }
        Self(name)
    }

    /// The target as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// True for a byte that a target segment may hold.
const fn is_target_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
}

/// A module path segment in the target alphabet: lower case, with every
/// other character as `_`.
fn clean_segment(segment: &str) -> String {
    segment
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}
