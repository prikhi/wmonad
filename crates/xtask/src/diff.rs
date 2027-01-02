//! A `git diff`: each file's paths on both sides and its hunks.
//!
//! `changed-tests` reads only the new side. The coverage comparison
//! reads both, to map a line of the base through a change.

use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use crate::regexes::pattern;

/// One hunk's old and new ranges, 1-based starts, counts as git prints
/// them. A count of `0` means the side has no line in the hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hunk {
    /// The first line of the old side.
    pub(crate) old_start: usize,
    /// How many lines the old side has in the hunk.
    pub(crate) old_count: usize,
    /// The first line of the new side.
    pub(crate) new_start: usize,
    /// How many lines the new side has in the hunk.
    pub(crate) new_count: usize,
}

/// A hunk header: `@@ -old[,count] +new[,count] @@`.
static HUNK: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@"));

/// The hunk a header line names, or none when the line is no hunk
/// header. An omitted count means one line.
pub(crate) fn hunk_header(line: &str) -> Option<Hunk> {
    let found = HUNK.captures(line)?;
    let number = |at: usize| found.get(at).and_then(|m| m.as_str().parse::<usize>().ok());
    Some(Hunk {
        old_start: number(1)?,
        old_count: number(2).unwrap_or(1),
        new_start: number(3)?,
        new_count: number(4).unwrap_or(1),
    })
}

/// One file's diff: its paths on both sides and its hunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileDiff {
    /// The path on the base side, or none when the file is new.
    pub(crate) old_path: Option<String>,
    /// The path on the branch side, or none when the file is gone.
    pub(crate) new_path: Option<String>,
    /// The hunks, in file order.
    pub(crate) hunks: Vec<Hunk>,
}

/// What a diff header's path still hides: a quote, a trailing tab,
/// or a missing pinned prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderMark {
    /// The path starts with a double quote, so git quotes it.
    Quote,
    /// The path ends in a tab, git's mark of a name with a space.
    Tab,
    /// The path lacks the `a/` or `b/` prefix the pinned prefixes write.
    NoPrefix(char),
}

impl std::fmt::Display for HeaderMark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Quote => f.write_str("starts with a double quote, so git quotes the path"),
            Self::Tab => f.write_str("ends in a tab, git's mark of a name with a space"),
            Self::NoPrefix(side) => {
                write!(
                    f,
                    "lacks the `{side}/` prefix git writes with its pinned prefixes"
                )
            }
        }
    }
}

/// A `git diff` header whose path cannot be read as written.
#[derive(Debug, Error)]
#[error("the diff header {header} {mark}")]
pub(crate) struct QuotedPathError {
    /// The header line, as `git diff` printed it.
    pub(crate) header: String,
    /// What the path still hides.
    pub(crate) mark: HeaderMark,
}

/// The arguments every `git diff` that feeds [`parse_diff`] pins.
/// They pin no quoted paths, the `a/` and `b/` prefixes, no text
/// conversion, no external diff, no color, zero context and no
/// inter-hunk context. A user's diff settings then cannot change
/// the headers or hunks the walker reads.
pub(crate) const PINNED_DIFF_ARGS: &[&str] = &[
    "-c",
    "core.quotePath=false",
    "diff",
    "-U0",
    "--inter-hunk-context=0",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--src-prefix=a/",
    "--dst-prefix=b/",
];

/// The pinned diff arguments, then `own`: the task's own flags,
/// revisions and pathspecs.
pub(crate) fn diff_args<'a>(own: &[&'a str]) -> Vec<&'a str> {
    PINNED_DIFF_ARGS
        .iter()
        .copied()
        .chain(own.iter().copied())
        .collect()
}

/// The files a `git diff` changes, with rename detection on.
///
/// A header line only comes before a file's first hunk. A `+++ ` or
/// `--- ` line inside a hunk is a changed source line, not a header.
/// A `diff --git` line starts each file. A real `git diff` prints
/// one for every file it lists.
///
/// # Errors
///
/// Fails on a `--- `, `+++ `, `rename from` or `rename to` header
/// whose path git still hides, quoted, marked with a trailing tab
/// or without its pinned prefix.
pub(crate) fn parse_diff(diff: &str) -> Result<Vec<FileDiff>, QuotedPathError> {
    let mut files = Vec::new();
    let mut current: Option<FileDiff> = None;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            if let Some(done) = current.take() {
                files.push(done);
            }
            current = Some(empty_file());
            continue;
        }
        let Some(file) = current.as_mut() else {
            continue;
        };
        // A header line only comes before a file's first hunk.
        // After it, a `--- ` or `+++ ` line is a changed source
        // line, and must not overwrite the file's paths.
        if file.hunks.is_empty() {
            read_diff_header(file, line)?;
        }
        if let Some(hunk) = hunk_header(line) {
            file.hunks.push(hunk);
        }
    }
    if let Some(done) = current.take() {
        files.push(done);
    }
    Ok(files
        .into_iter()
        .filter(|file| file.old_path.is_some() || file.new_path.is_some())
        .collect())
}

/// A file diff with no paths and no hunks yet.
const fn empty_file() -> FileDiff {
    FileDiff {
        old_path: None,
        new_path: None,
        hunks: Vec::new(),
    }
}

/// One header line of a file diff: a `--- ` or `+++ ` path, or a
/// `rename from` / `rename to` path.
///
/// # Errors
///
/// Fails on a header whose path git still hides, quoted, marked with
/// a trailing tab or without its pinned prefix.
fn read_diff_header(file: &mut FileDiff, line: &str) -> Result<(), QuotedPathError> {
    if let Some(path) = line.strip_prefix("--- ") {
        check_unquoted(line, path)?;
        file.old_path = diff_path(line, path, 'a')?;
    } else if let Some(path) = line.strip_prefix("+++ ") {
        check_unquoted(line, path)?;
        file.new_path = diff_path(line, path, 'b')?;
    } else if let Some(path) = line.strip_prefix("rename from ") {
        check_unquoted(line, path)?;
        file.old_path = Some(path.to_owned());
    } else if let Some(path) = line.strip_prefix("rename to ") {
        check_unquoted(line, path)?;
        file.new_path = Some(path.to_owned());
    }
    Ok(())
}

/// A header's path, as written. A path git still quotes starts with
/// a double quote, and one git marks with a trailing tab holds a
/// space. Neither can be read as written.
///
/// # Errors
///
/// Fails when `path` starts with a double quote or ends in a tab,
/// naming the whole header `line`.
fn check_unquoted(line: &str, path: &str) -> Result<(), QuotedPathError> {
    let mark = if path.starts_with('"') {
        Some(HeaderMark::Quote)
    } else if path.ends_with('\t') {
        Some(HeaderMark::Tab)
    } else {
        None
    };
    mark.map_or(Ok(()), |mark| {
        Err(QuotedPathError {
            header: line.to_owned(),
            mark,
        })
    })
}

/// A `--- ` or `+++ ` path, or none for `/dev/null`, the side the
/// file does not have. The pinned prefixes write every other path
/// with its `a/` or `b/` prefix, so a path without one is an error.
///
/// # Errors
///
/// Fails when `path` lacks its pinned prefix.
fn diff_path(line: &str, path: &str, side: char) -> Result<Option<String>, QuotedPathError> {
    if path == "/dev/null" {
        return Ok(None);
    }
    path.strip_prefix(&format!("{side}/"))
        .map(str::to_owned)
        .map(Some)
        .ok_or_else(|| QuotedPathError {
            header: line.to_owned(),
            mark: HeaderMark::NoPrefix(side),
        })
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_err, assert_ok};

    use super::*;

    #[test]
    fn diff_args_puts_the_pinned_flags_before_the_tasks_own() {
        assert_eq!(
            diff_args(&[]),
            vec![
                "-c",
                "core.quotePath=false",
                "diff",
                "-U0",
                "--inter-hunk-context=0",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--src-prefix=a/",
                "--dst-prefix=b/",
            ]
        );
        assert_eq!(
            diff_args(&["--no-renames", "--diff-filter=d", "HEAD", "--", "*.rs"]),
            vec![
                "-c",
                "core.quotePath=false",
                "diff",
                "-U0",
                "--inter-hunk-context=0",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--no-renames",
                "--diff-filter=d",
                "HEAD",
                "--",
                "*.rs",
            ]
        );
    }

    #[test]
    fn a_header_with_counts_gives_both_ranges() {
        assert_eq!(
            hunk_header("@@ -3,2 +3,3 @@ fn a()"),
            Some(Hunk {
                old_start: 3,
                old_count: 2,
                new_start: 3,
                new_count: 3,
            })
        );
    }

    #[test]
    fn a_header_without_counts_means_one_line_each() {
        assert_eq!(
            hunk_header("@@ -10 +11 @@"),
            Some(Hunk {
                old_start: 10,
                old_count: 1,
                new_start: 11,
                new_count: 1,
            })
        );
    }

    #[test]
    fn a_header_with_a_zero_count_keeps_the_zero() {
        assert_eq!(
            hunk_header("@@ -20,4 +22,0 @@"),
            Some(Hunk {
                old_start: 20,
                old_count: 4,
                new_start: 22,
                new_count: 0,
            })
        );
        assert_eq!(
            hunk_header("@@ -0,0 +1,2 @@"),
            Some(Hunk {
                old_start: 0,
                old_count: 0,
                new_start: 1,
                new_count: 2,
            })
        );
    }

    #[test]
    fn a_line_that_is_no_header_gives_none() {
        assert_eq!(hunk_header("--- a/x.rs"), None);
        assert_eq!(hunk_header("+++ b/x.rs"), None);
        assert_eq!(hunk_header("@@ -1 +1"), None);
        assert_eq!(hunk_header(""), None);
    }

    #[test]
    fn a_diff_with_two_files_pushes_the_first_when_the_second_begins() {
        let diff = "diff --git a/crates/a.rs b/crates/a.rs\n--- a/crates/a.rs\n+++ b/crates/a.rs\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/crates/b.rs b/crates/b.rs\n--- a/crates/b.rs\n+++ b/crates/b.rs\n@@ -2 +2 @@\n-old\n+new\n";
        let found = assert_ok!("the diff parsed", parse_diff(diff));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].new_path.as_deref(), Some("crates/a.rs"));
        assert_eq!(found[1].new_path.as_deref(), Some("crates/b.rs"));
    }

    #[test]
    fn a_rename_gives_both_paths() {
        let diff = "diff --git a/old.rs b/new.rs\nsimilarity index 100%\nrename from old.rs\nrename to new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -0,0 +1 @@\n+inserted\n";
        let found = assert_ok!("the diff parsed", parse_diff(diff));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].old_path.as_deref(), Some("old.rs"));
        assert_eq!(found[0].new_path.as_deref(), Some("new.rs"));
    }

    #[test]
    fn a_mode_only_change_gives_no_file() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\nold mode 100644\nnew mode 100755\n";
        assert_eq!(assert_ok!("the diff parsed", parse_diff(diff)), Vec::new());
    }

    #[test]
    fn an_added_line_beginning_with_two_plus_signs_is_not_a_header() {
        let diff = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-old\n+++ new\n@@ -3 +3 @@\n-old3\n+new3\n";
        let found = assert_ok!("the diff parsed", parse_diff(diff));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].new_path.as_deref(), Some("x.rs"));
        assert_eq!(found[0].hunks.len(), 2);
    }

    #[test]
    fn a_deleted_line_beginning_with_two_dashes_is_not_a_header() {
        let diff = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,2 +0,0 @@\n--- old\n-second\ndiff --git a/y.rs b/y.rs\n--- a/y.rs\n+++ b/y.rs\n@@ -1 +1 @@\n-old\n+new\n";
        let found = assert_ok!("the diff parsed", parse_diff(diff));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].new_path.as_deref(), Some("x.rs"));
        assert_eq!(found[0].hunks.len(), 1);
        assert_eq!(found[1].new_path.as_deref(), Some("y.rs"));
    }

    #[test]
    fn a_no_newline_marker_keeps_the_hunk_open() {
        let diff = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+++ new\ndiff --git a/y.rs b/y.rs\n--- a/y.rs\n+++ b/y.rs\n@@ -1 +1 @@\n-old\n+new\n";
        let found = assert_ok!("the diff parsed", parse_diff(diff));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].hunks.len(), 1);
        assert_eq!(found[1].new_path.as_deref(), Some("y.rs"));
    }

    #[test]
    fn a_header_whose_path_git_still_quotes_is_an_error_naming_the_header() {
        let cases: [(&str, &str, HeaderMark, &str); 6] = [
            (
                "diff --git a/crates/x.rs b/crates/x.rs\n--- \"a/crates/x.rs\"\n+++ b/crates/x.rs\n@@ -1 +1 @@\n-old\n+new\n",
                "--- \"a/crates/x.rs\"",
                HeaderMark::Quote,
                "starts with a double quote",
            ),
            (
                "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ \"b/crates/x.rs\"\n@@ -1 +1 @@\n-old\n+new\n",
                "+++ \"b/crates/x.rs\"",
                HeaderMark::Quote,
                "starts with a double quote",
            ),
            (
                "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\t\n+++ b/crates/x.rs\n@@ -1 +1 @@\n-old\n+new\n",
                "--- a/crates/x.rs\t",
                HeaderMark::Tab,
                "ends in a tab",
            ),
            (
                "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\t\n@@ -1 +1 @@\n-old\n+new\n",
                "+++ b/crates/x.rs\t",
                HeaderMark::Tab,
                "ends in a tab",
            ),
            (
                "diff --git a/old.rs b/new.rs\nrename from \"old.rs\"\nrename to new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -1 +1 @@\n-old\n+new\n",
                "rename from \"old.rs\"",
                HeaderMark::Quote,
                "starts with a double quote",
            ),
            (
                "diff --git a/old.rs b/new.rs\nrename from old.rs\nrename to new.rs\t\n--- a/old.rs\n+++ b/new.rs\n@@ -1 +1 @@\n-old\n+new\n",
                "rename to new.rs\t",
                HeaderMark::Tab,
                "ends in a tab",
            ),
        ];
        for (diff, header, mark, said) in cases {
            let err = assert_err!("the diff with a quoted header", parse_diff(diff));
            assert_eq!(err.header, header);
            assert_eq!(err.mark, mark);
            assert_contains!("the error", header, &err.to_string());
            assert_contains!("the error", said, &err.to_string());
        }
        // Positive control: quoted source lines inside a hunk are
        // no header, so they parse.
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -1 +1 @@\n-\"old\"\n+\"new\"\n";
        assert_eq!(
            assert_ok!("the diff with quoted source lines", parse_diff(diff)).len(),
            1
        );
    }

    #[test]
    fn a_header_without_its_pinned_prefix_is_an_error() {
        let cases: [(&str, &str, char); 2] = [
            (
                "diff --git a/crates/x.rs b/crates/x.rs\n--- crates/x.rs\n+++ b/crates/x.rs\n@@ -1 +1 @@\n-old\n+new\n",
                "--- crates/x.rs",
                'a',
            ),
            (
                "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ crates/x.rs\n@@ -1 +1 @@\n-old\n+new\n",
                "+++ crates/x.rs",
                'b',
            ),
        ];
        for (diff, header, side) in cases {
            let err = assert_err!("the diff with an unprefixed header", parse_diff(diff));
            assert_eq!(err.header, header);
            assert_eq!(err.mark, HeaderMark::NoPrefix(side));
            assert_contains!(
                "the error",
                &format!("lacks the `{side}/` prefix"),
                &err.to_string()
            );
        }
    }
}
