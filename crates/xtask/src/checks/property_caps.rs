//! `property-caps`: refuse a property that sets more cases in its source
//! than the limit (`docs/agents/testing.md`, "Time budgets").
//!
//! The limit is `[properties] max-cases` in `checks/test-budgets.toml`. It
//! keeps the pre-push and CI tiers fast. Longer runs raise the count from
//! outside the source.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use crate::files::{self, ListError, ReadError, TomlError};
use crate::refusal::Refusal;
use crate::regexes::pattern;

/// proptest: `with_cases(N)` or `cases: N`; hedgehog: `withTests N`.
static PATTERNS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [
        r"\bwith_cases\s*\(\s*(\d[\d_]*)",
        r"\bcases\s*:\s*(\d[\d_]*)",
        r"\bwithTests\s*\(?\s*(\d[\d_]*)",
    ]
    .map(pattern)
});

/// A case count written in source: digits with any `_` and leading zeros
/// taken out, so counts of any size compare exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Count(String);

impl Count {
    fn new(written: &str) -> Self {
        let digits: String = written.chars().filter(|c| *c != '_').collect();
        let trimmed = digits.trim_start_matches('0');
        Self(if trimmed.is_empty() {
            "0".to_owned()
        } else {
            trimmed.to_owned()
        })
    }
}

impl Ord for Count {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0
            .chars()
            .count()
            .cmp(&other.0.chars().count())
            .then_with(|| self.0.cmp(&other.0))
    }
}

impl PartialOrd for Count {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A property that sets more cases than the limit.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TooManyCases {
    /// The file.
    pub(crate) path: PathBuf,
    /// The line, from 1.
    pub(crate) line: usize,
    /// The cases it sets.
    pub(crate) cases: Count,
    /// The limit.
    pub(crate) limit: Count,
}

impl Refusal for TooManyCases {
    const CHECK: &'static str = "property-caps";
    const TRAILER: &'static str = "\nRules: docs/agents/testing.md\n";

    fn place(&self) -> String {
        format!("{}:{}", self.path.display(), self.line)
    }

    fn what(&self) -> String {
        format!(
            "a property sets {} cases; the limit is {}.",
            self.cases.0, self.limit.0
        )
    }

    fn fix(&self) -> String {
        "Lower the count. Raise it for long runs from outside, with PROPTEST_CASES or --hedgehog-tests.".to_owned()
    }
}

/// Why `property-caps` could not run.
#[derive(Debug, Error)]
pub(crate) enum PropertyCapsError {
    /// The source files could not be listed.
    #[error(transparent)]
    List(#[from] ListError),
    /// A file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// The budgets file could not be read, or is not TOML.
    #[error(transparent)]
    Toml(#[from] TomlError),
    /// The budgets file has no whole number of 0 or more at
    /// `[properties] max-cases`.
    #[error("{0} has no whole number at [properties] max-cases")]
    NoLimit(PathBuf),
}

/// Check `paths`, or every Rust and Haskell file git knows about when
/// there are none, against the limit in `budgets`.
///
/// # Errors
///
/// Fails when the budgets file has no limit, or the files cannot be listed
/// or read.
pub(crate) fn run(
    budgets: &Path,
    paths: &[PathBuf],
) -> Result<Vec<TooManyCases>, PropertyCapsError> {
    let limit = limit(budgets)?;
    let paths = files::given_or_listed(Path::new("."), paths, &["*.rs", "*.hs"])?;
    let mut refusals = Vec::new();
    for path in paths.iter() {
        refusals.extend(check(path, &files::read(path)?, &limit));
    }
    Ok(refusals)
}

/// `[properties] max-cases` in the budgets file.
fn limit(budgets: &Path) -> Result<Count, PropertyCapsError> {
    let table = files::read_toml(budgets)?;
    table
        .get("properties")
        .and_then(|p| p.get("max-cases"))
        .and_then(toml::Value::as_integer)
        .and_then(|n| u64::try_from(n).ok())
        .map(|n| Count::new(&n.to_string()))
        .ok_or_else(|| PropertyCapsError::NoLimit(budgets.to_path_buf()))
}

/// Every case count over `limit` in one file's text.
fn check(path: &Path, text: &str, limit: &Count) -> Vec<TooManyCases> {
    let mut found = Vec::new();
    for (index, line) in files::splitlines(text).into_iter().enumerate() {
        for pattern in PATTERNS.iter() {
            for captures in pattern.captures_iter(line) {
                let Some(written) = captures.get(1) else {
                    continue;
                };
                let cases = Count::new(written.as_str());
                if &cases > limit {
                    found.push(TooManyCases {
                        path: path.to_path_buf(),
                        line: index + 1,
                        cases,
                        limit: limit.clone(),
                    });
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_ends_with, assert_matches, assert_that};

    use super::*;
    use crate::refusal::report;

    /// A folder with the budgets file and one source file.
    #[track_caller]
    fn tree(budgets: &str, name: &str, text: &str) -> tempfile::TempDir {
        crate::support::tree(&[("test-budgets.toml", budgets), (name, text)])
    }

    /// The check run on `tree`'s files.
    #[track_caller]
    fn refusals(
        budgets: &str,
        name: &str,
        text: &str,
    ) -> Result<Vec<TooManyCases>, PropertyCapsError> {
        let dir = tree(budgets, name, text);
        run(
            &dir.path().join("test-budgets.toml"),
            &[dir.path().join(name)],
        )
    }

    /// Fixture text with each `{with_cases}`, `{cases}` and `{with_tests}`
    /// filled in at run time, so this file never holds a count the check
    /// would refuse.
    fn fixture(text: &str) -> String {
        crate::support::hide(
            text,
            &[
                ("with_cases", "with_c\u{61}ses"),
                ("cases", "c\u{61}ses"),
                ("with_tests", "withT\u{65}sts"),
            ],
        )
    }

    const LIMIT: &str = "[tiers]\nquick = 60\n\n[properties]\nmax-cases = 1000\n";

    fn counts(found: &[TooManyCases]) -> Vec<&str> {
        found.iter().map(|t| t.cases.0.as_str()).collect()
    }

    #[test]
    fn proptest_at_the_limit_passes() {
        assert_eq!(
            refusals(
                LIMIT,
                "props.rs",
                &fixture("ProptestConfig::{with_cases}(1000)\n")
            )
            .unwrap(),
            []
        );
    }

    #[test]
    fn hedgehog_at_the_limit_passes() {
        assert_eq!(
            refusals(LIMIT, "Props.hs", &fixture("{with_tests} 1000 prop\n")).unwrap(),
            []
        );
    }

    #[test]
    fn no_count_set_passes() {
        assert_eq!(
            refusals(
                LIMIT,
                "Props.hs",
                &fixture("prop = property $ do pure ()\n")
            )
            .unwrap(),
            []
        );
    }

    #[test]
    fn proptest_with_cases_over_the_limit_is_refused() {
        let found = refusals(
            LIMIT,
            "props.rs",
            &fixture("x\nProptestConfig::{with_cases}(1_001)\n"),
        )
        .unwrap();
        assert_eq!(counts(&found), ["1001"]);
        assert_eq!(found[0].line, 2);
        let text = format!("{}\n{}", report(&found), TooManyCases::TRAILER);
        assert_ends_with!(
            "the report and its trailer",
            ":2: a property sets 1001 cases; the limit is 1000.\n    Lower the count. Raise it for long runs from outside, with PROPTEST_CASES or --hedgehog-tests.\n\nRules: docs/agents/testing.md\n",
            &text
        );
    }

    #[test]
    fn proptest_cases_field_over_the_limit_is_refused() {
        let text = "ProptestConfig { {cases}: 5000, ..Default::default() }\n";
        assert_eq!(
            counts(&refusals(LIMIT, "props.rs", &fixture(text)).unwrap()),
            ["5000"]
        );
    }

    #[test]
    fn hedgehog_over_the_limit_is_refused() {
        assert_eq!(
            counts(&refusals(LIMIT, "Props.hs", &fixture("{with_tests} (2000) prop\n")).unwrap()),
            ["2000"]
        );
    }

    #[test]
    fn every_count_on_a_line_is_checked() {
        let text = "{with_cases}(2000); {with_cases}(3000); {with_cases}(10)\n";
        assert_eq!(
            counts(&refusals(LIMIT, "props.rs", &fixture(text)).unwrap()),
            ["2000", "3000"]
        );
    }

    #[test]
    fn counts_compare_by_value_not_by_text() {
        assert_that!(
            "the count written 0999",
            "a count below 1000",
            &Count::new("0999"),
            |count| *count < Count::new("1000")
        );
        assert_that!(
            "the count written 10_000",
            "a count above 9_999",
            &Count::new("10_000"),
            |count| *count > Count::new("9_999")
        );
        assert_that!(
            "the count written with thirty digits",
            "a count above 1000",
            &Count::new("123456789012345678901234567890"),
            |count| *count > Count::new("1000")
        );
        assert_eq!(Count::new("000"), Count::new("0"));
        let leading = refusals(LIMIT, "props.rs", &fixture("{with_cases}(0_02000)\n")).unwrap();
        assert_eq!(counts(&leading), ["2000"]);
    }

    #[test]
    fn a_budgets_file_without_a_limit_is_an_error() {
        assert_matches!(
            "the run with a budgets file that has no limit",
            refusals("[tiers]\nquick = 60\n", "props.rs", &fixture("")),
            Err(PropertyCapsError::NoLimit(_))
        );
        assert_matches!(
            "the run with a budgets file whose limit is negative",
            refusals("[properties]\nmax-cases = -1\n", "props.rs", &fixture("")),
            Err(PropertyCapsError::NoLimit(_))
        );
    }

    #[test]
    fn a_budgets_file_that_is_not_toml_is_an_error() {
        assert_matches!(
            "the run with a budgets file that is not TOML",
            refusals("[properties\n", "props.rs", &fixture("")),
            Err(PropertyCapsError::Toml(TomlError::Parse { .. }))
        );
    }
}
