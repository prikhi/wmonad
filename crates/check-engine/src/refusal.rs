//! What a check finds: a refusal, or the reason it could not run.

use std::error::Error;
use std::fmt;
use std::path::PathBuf;

/// Where a refusal points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// No one place, such as a missing file that the check needs.
    Nowhere,
    /// A whole file, as a path from the root.
    File(PathBuf),
    /// A line of a file, from 1.
    Line(PathBuf, usize),
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nowhere => Ok(()),
            Self::File(path) => write!(f, "{}", path.display()),
            Self::Line(path, line) => write!(f, "{}:{line}", path.display()),
        }
    }
}

/// A typed part of a refusal, shown between what is wrong and the fix.
/// Each kind has one renderer in the report, so no check lays out its
/// own output. A check that needs a new kind adds a variant here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    /// The text that the check refuses, quoted.
    Quote(String),
    /// What an outside tool, such as a compiler or a linter, printed.
    ToolOutput(String),
}

/// One thing a check refuses: where it is, what is wrong, the details,
/// and how to fix it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    place: Place,
    what: String,
    details: Vec<Detail>,
    fix: String,
}

impl Refusal {
    /// A refusal at `place`, with `what` is wrong and how to `fix` it,
    /// each one sentence, and no details.
    #[must_use]
    pub fn new(place: Place, what: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            place,
            what: what.into(),
            details: Vec::new(),
            fix: fix.into(),
        }
    }

    /// This refusal with `detail` added after the ones it has.
    #[must_use]
    pub fn with(mut self, detail: Detail) -> Self {
        self.details.push(detail);
        self
    }

    /// Where the refusal points.
    #[must_use]
    pub const fn place(&self) -> &Place {
        &self.place
    }

    /// What is wrong, as a sentence.
    #[must_use]
    pub fn what(&self) -> &str {
        &self.what
    }

    /// The details, in order.
    #[must_use]
    pub fn details(&self) -> &[Detail] {
        &self.details
    }

    /// How to fix it, as a sentence.
    #[must_use]
    pub fn fix(&self) -> &str {
        &self.fix
    }
}

/// Why a check could not run, such as a file it cannot read or a program
/// that does not start.
///
/// Each check keeps its own error type, and the
/// registry boxes it here, because one report holds the errors of every
/// check.
#[derive(Debug)]
pub struct CouldNotRun(Box<dyn Error + Send + Sync>);

impl<E: Error + Send + Sync + 'static> From<E> for CouldNotRun {
    fn from(err: E) -> Self {
        Self(Box::new(err))
    }
}

impl fmt::Display for CouldNotRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A check's own result in the engine's terms: each of its typed refusals
/// as a [`Refusal`], and its error as [`CouldNotRun`].
///
/// # Errors
///
/// Fails with the check's own error when it has one.
pub fn refusals<R, E>(found: Result<Vec<R>, E>) -> Result<Vec<Refusal>, CouldNotRun>
where
    R: Into<Refusal>,
    E: Error + Send + Sync + 'static,
{
    Ok(found?.into_iter().map(Into::into).collect())
}

#[cfg(test)]
mod tests {
    use std::io;

    use test_assert::{assert_err, assert_ok};

    use super::*;

    #[test]
    fn a_place_shows_as_a_path_with_its_line() {
        assert_eq!(Place::Nowhere.to_string(), "");
        assert_eq!(Place::File("a/b.md".into()).to_string(), "a/b.md");
        assert_eq!(Place::Line("a/b.md".into(), 7).to_string(), "a/b.md:7");
    }

    #[test]
    fn details_keep_their_order() {
        let refusal = Refusal::new(Place::Nowhere, "what", "fix")
            .with(Detail::Quote("one".to_owned()))
            .with(Detail::ToolOutput("two".to_owned()));
        assert_eq!(
            refusal.details(),
            [
                Detail::Quote("one".to_owned()),
                Detail::ToolOutput("two".to_owned())
            ]
        );
        assert_eq!((refusal.what(), refusal.fix()), ("what", "fix"));
        assert_eq!(refusal.place(), &Place::Nowhere);
    }

    struct Typed(usize);

    impl From<Typed> for Refusal {
        fn from(typed: Typed) -> Self {
            Self::new(Place::Line("f".into(), typed.0), "typed", "fix")
        }
    }

    #[test]
    fn refusals_converts_each_typed_refusal() {
        let found = assert_ok!(
            "the converted refusals",
            refusals(Ok::<_, io::Error>(vec![Typed(1), Typed(2)]))
        );
        let places: Vec<_> = found.iter().map(Refusal::place).cloned().collect();
        assert_eq!(
            places,
            [Place::Line("f".into(), 1), Place::Line("f".into(), 2)]
        );
    }

    #[test]
    fn refusals_keeps_the_check_s_error_as_its_reason() {
        let err = assert_err!(
            "the converted error",
            refusals::<Typed, _>(Err(io::Error::other("no such file")))
        );
        assert_eq!(err.to_string(), "no such file");
    }
}
