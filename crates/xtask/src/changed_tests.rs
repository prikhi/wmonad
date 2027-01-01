//! The tests a branch adds or changes, which CI runs many times over
//! (docs/agents/testing.md, "Stress runs").
//!
//! A Rust test is a function with a test attribute, named by the function.
//! A Haskell test is a tasty leaf, named by its label. A test counts as
//! changed when the branch adds or edits a line of it: of its attributes,
//! its signature or its body, or, for Haskell, a top-level binding that its
//! entry names.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use crate::diff::{QuotedPathError, parse_diff};
use crate::files::{GitError, git_stdout, has_extension};
use crate::regexes::pattern;

/// The tests a branch adds or changes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangedTests {
    /// Rust test functions, by function name.
    pub(crate) rust: BTreeSet<String>,
    /// Haskell tasty tests, by label.
    pub(crate) haskell: BTreeSet<String>,
}

impl ChangedTests {
    /// The list as CI's stress loop reads it: a comment line, then one
    /// test per line, `rust NAME` or `haskell LABEL`.
    pub(crate) fn render(&self) -> String {
        let mut text = String::from(HEADER);
        for name in &self.rust {
            text.push_str("rust ");
            text.push_str(name);
            text.push('\n');
        }
        for label in &self.haskell {
            text.push_str("haskell ");
            text.push_str(label);
            text.push('\n');
        }
        text
    }
}

/// The first line of every list.
const HEADER: &str = "# The tests the branch adds or changes (xtask changed-tests).\n";

/// The changed tests could not be listed.
#[derive(Debug, Error)]
pub(crate) enum ChangedTestsError {
    /// Git failed.
    #[error(transparent)]
    Git(#[from] GitError),
    /// A diff header whose path cannot be read as written.
    #[error(transparent)]
    Diff(#[from] QuotedPathError),
}

/// The tests that the branch checked out in `dir` adds or changes since
/// it left `base`, such as `origin/master`. Only committed changes count.
///
/// # Errors
///
/// Fails when git cannot find where the branch left `base` or read a
/// changed file, or on a diff header whose path git still hides.
pub(crate) fn run(dir: &Path, base: &str) -> Result<ChangedTests, ChangedTestsError> {
    let left = git_stdout(dir, &["merge-base", base, "HEAD"])?;
    let diff = git_stdout(
        dir,
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "-U0",
            "--no-renames",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--diff-filter=d",
            left.trim(),
            "HEAD",
            "--",
            "*.rs",
            "*.hs",
        ],
    )?;
    let mut found = ChangedTests::default();
    for (path, lines) in changed_lines(&diff)? {
        if has_extension(&path, "rs") {
            let text = git_stdout(dir, &["show", &format!("HEAD:{path}")])?;
            found.rust.extend(rust_tests(&text, &lines));
        } else if is_haskell_test(&path) {
            let text = git_stdout(dir, &["show", &format!("HEAD:{path}")])?;
            found.haskell.extend(haskell_tests(&text, &lines));
        }
    }
    Ok(found)
}

/// Whether `path` is a Haskell test module: under `haskell/`, in a
/// folder named `test`.
fn is_haskell_test(path: &str) -> bool {
    path.starts_with("haskell/")
        && has_extension(path, "hs")
        && path.split('/').any(|part| part == "test")
}

/// Whether the line `above` a function at the indentation `indent` belongs
/// to it: an attribute, a comment, the end of an attribute that spans
/// lines, or a line indented deeper, inside such an attribute. A blank
/// line ends the item.
fn part_of_item(above: &str, indent: usize) -> bool {
    let trimmed = above.trim_start();
    !trimmed.is_empty()
        && (trimmed.starts_with("#[")
            || trimmed.starts_with("//")
            || trimmed.starts_with(')')
            || indentation(above) > indent)
}

/// The lines of each file that a `git diff -U0` adds or edits, by the
/// file's path and 1-based line number on the new side. A hunk that only
/// deletes marks the lines on both sides of where it deleted.
///
/// # Errors
///
/// Fails on a diff header whose path git still hides.
fn changed_lines(diff: &str) -> Result<BTreeMap<String, BTreeSet<usize>>, QuotedPathError> {
    let mut changed: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for file in parse_diff(diff)? {
        let Some(path) = file.new_path else {
            continue;
        };
        if file.hunks.is_empty() {
            continue;
        }
        let lines = changed.entry(path).or_default();
        for hunk in file.hunks {
            match hunk.new_count {
                0 => {
                    lines.insert(hunk.new_start.max(1));
                    lines.insert(hunk.new_start + 1);
                }
                count => lines.extend(hunk.new_start..hunk.new_start + count),
            }
        }
    }
    Ok(changed)
}

/// A Rust function's first line: its indentation and its name.
static RUST_FN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)",
    )
});

/// A test attribute: `#[test]`, or one in a crate such as `#[tokio::test]`.
static RUST_TEST_ATTR: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"#\[(?:[A-Za-z_][A-Za-z0-9_]*::)*test\b"));

/// The names of the test functions in the Rust source `text` that hold one of
/// the 1-based line numbers `changed`, their attributes included. The source is
/// rustfmt's: a function's closing brace starts a line at the function's
/// indentation.
fn rust_tests(text: &str, changed: &BTreeSet<usize>) -> BTreeSet<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut names = BTreeSet::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(found) = RUST_FN.captures(line) else {
            continue;
        };
        let (Some(indent), Some(name)) = (found.get(1), found.get(2)) else {
            continue;
        };
        let indent = indent.as_str().len();
        let item: Vec<&&str> = lines
            .get(..index)
            .unwrap_or_default()
            .iter()
            .rev()
            .take_while(|above| part_of_item(above, indent))
            .collect();
        let is_test = item.iter().any(|above| {
            let trimmed = above.trim_start();
            trimmed.starts_with("#[") && RUST_TEST_ATTR.is_match(trimmed)
        });
        if !is_test {
            continue;
        }
        let start = index - item.len();
        let end = if line.trim_end().ends_with('}') {
            index
        } else {
            lines
                .iter()
                .enumerate()
                .skip(index)
                .find(|(_, l)| indentation(l) == indent && l.trim_start().starts_with('}'))
                .map_or(lines.len(), |(at, _)| at)
        };
        if changed.range(start + 1..=end + 1).next().is_some() {
            names.insert(name.as_str().to_owned());
        }
    }
    names
}

/// Whether `line` holds `word` as a whole Haskell identifier, not as a
/// part of a longer one.
fn names_word(line: &str, word: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
    line.match_indices(word).any(|(at, _)| {
        let before = line.get(..at).and_then(|s| s.chars().next_back());
        let after = line.get(at + word.len()..).and_then(|s| s.chars().next());
        !before.is_some_and(part) && !after.is_some_and(part)
    })
}

/// The width of a line's leading whitespace.
fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// A function applied to a string literal: the candidate tasty entries.
static TASTY_ENTRY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"\b([a-z_][A-Za-z0-9_']*)\s+"((?:[^"\\]|\\.)*)""#));

/// Whether a function named `name` makes a tasty test from the label
/// after it: its name starts with `test` or `golden`, as `testCase` and
/// `goldenVsString` do, or ends with `Golden`, `Test` or `Property`, as
/// the shared `typedGolden` does. `testGroup` names a group, not a test.
fn makes_test(name: &str) -> bool {
    name != "testGroup"
        && (name.starts_with("test")
            || name.starts_with("golden")
            || name.ends_with("Golden")
            || name.ends_with("Test")
            || name.ends_with("Property"))
}

/// A top-level Haskell declaration's name, at the start of a line.
static HASKELL_TOP: LazyLock<Regex> = LazyLock::new(|| pattern("^([a-z_][A-Za-z0-9_']*)"));

/// One line's tasty entries: each label but those of `testGroup`, which names
/// no test of its own.
fn labels(line: &str) -> Vec<String> {
    TASTY_ENTRY
        .captures_iter(line)
        .filter(|found| found.get(1).is_some_and(|name| makes_test(name.as_str())))
        .filter_map(|found| {
            found
                .get(2)
                .map(|label| label.as_str().replace("\\\"", "\""))
        })
        .collect()
}

/// A top-level binding of a Haskell module: its name and the 0-based
/// lines it spans, its signature included.
struct Binding {
    name: String,
    lines: std::ops::Range<usize>,
}

/// The top-level bindings of the Haskell source `lines`. A binding runs from
/// its first line at column 0 to the next line at column 0 that names
/// another, or that is no binding at all, such as a comment.
fn bindings(lines: &[&str]) -> Vec<Binding> {
    let open = in_block_comment(lines);
    let marks: Vec<(usize, Option<&str>)> = lines
        .iter()
        .enumerate()
        .filter(|&(at, line)| {
            !line.is_empty()
                && !line.starts_with(char::is_whitespace)
                && !open.get(at).copied().unwrap_or_default()
        })
        .map(|(at, line)| (at, top_name(line)))
        .collect();
    let mut found = Vec::new();
    for (k, &(start, name)) in marks.iter().enumerate() {
        let Some(name) = name else {
            continue;
        };
        let continues = k
            .checked_sub(1)
            .and_then(|before| marks.get(before))
            .is_some_and(|&(_, before)| before == Some(name));
        if continues {
            continue;
        }
        // The search starts at this binding's own line, which names it.
        let end = marks
            .iter()
            .skip(k)
            .find(|&&(_, other)| other != Some(name))
            .map_or(lines.len(), |&(at, _)| at);
        found.push(Binding {
            name: name.to_owned(),
            lines: start..end,
        });
    }
    found
}

/// For each of `lines`, whether it starts inside a `{- -}` comment, which
/// may nest.
fn in_block_comment(lines: &[&str]) -> Vec<bool> {
    let mut depth = 0_usize;
    lines
        .iter()
        .map(|line| {
            let inside = depth > 0;
            let mut rest = *line;
            while let Some(at) = rest.find(['{', '-']) {
                let tail = rest.get(at..).unwrap_or_default();
                if tail.starts_with("{-") {
                    depth += 1;
                } else if tail.starts_with("-}") {
                    depth = depth.saturating_sub(1);
                } else {
                    rest = tail.get(1..).unwrap_or_default();
                    continue;
                }
                rest = tail.get(2..).unwrap_or_default();
            }
            inside
        })
        .collect()
}

/// `line` with each string literal's text taken out, so a word inside a
/// label is not taken for a name the code uses.
fn outside_strings(line: &str) -> String {
    let mut kept = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for c in line.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
                kept.push(c);
            }
        } else {
            in_string = c == '"';
            kept.push(c);
        }
    }
    kept
}

/// The name a line at column 0 declares, or none for a line that declares
/// no value, such as an import, a type or a comment.
fn top_name(line: &str) -> Option<&str> {
    HASKELL_TOP
        .captures(line)
        .and_then(|top| top.get(1))
        .map(|name| name.as_str())
        .filter(|name| {
            !matches!(
                *name,
                "import"
                    | "module"
                    | "where"
                    | "data"
                    | "type"
                    | "newtype"
                    | "class"
                    | "instance"
                    | "deriving"
            )
        })
}

/// The labels of the tasty tests in the Haskell test module `text` that the
/// 1-based line numbers `changed` touch. A blank line counts for none. A
/// changed line counts for the label on
/// it, else for the nearest label above it in the same top-level binding,
/// else, in a binding with no label, for every entry that names that
/// binding.
fn haskell_tests(text: &str, changed: &BTreeSet<usize>) -> BTreeSet<String> {
    let lines: Vec<&str> = text.lines().collect();
    let found = bindings(&lines);
    let mut names = BTreeSet::new();
    for &number in changed {
        let Some(at) = number.checked_sub(1) else {
            continue;
        };
        let Some(line) = lines.get(at).filter(|line| !line.trim().is_empty()) else {
            continue;
        };
        let own = labels(line);
        if !own.is_empty() {
            names.extend(own);
            continue;
        }
        let Some(binding) = found.iter().find(|b| b.lines.contains(&at)) else {
            continue;
        };
        let inside: Vec<(usize, Vec<String>)> = binding
            .lines
            .clone()
            .filter_map(|i| lines.get(i).map(|l| (i, labels(l))))
            .filter(|(_, l)| !l.is_empty())
            .collect();
        if inside.is_empty() {
            for (i, entry) in lines.iter().enumerate() {
                if !binding.lines.contains(&i) && names_word(&outside_strings(entry), &binding.name)
                {
                    names.extend(labels(entry));
                }
            }
        } else if let Some((_, nearest)) = inside.iter().rev().find(|(i, _)| *i <= at) {
            names.extend(nearest.iter().cloned());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_ok, hint};

    use super::*;

    /// The 1-based line numbers \`lines\`, as a set.
    fn at(lines: &[usize]) -> BTreeSet<usize> {
        lines.iter().copied().collect()
    }

    /// The names \`names\`, as a set.
    fn named(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }

    #[test]
    fn a_diff_gives_each_file_the_new_lines_it_adds_or_edits() {
        let diff = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -3,2 +3,3 @@ fn a()\n-a\n+b\n@@ -10 +11 @@\n-c\n+d\n@@ -20,4 +22,0 @@\n-e\ndiff --git a/new.hs b/new.hs\n--- /dev/null\n+++ b/new.hs\n@@ -0,0 +1,2 @@\n+x\n+y\n";
        let changed = assert_ok!("the changed lines", changed_lines(diff));
        assert_eq!(changed.get("x.rs"), Some(&at(&[3, 4, 5, 11, 22, 23])));
        assert_eq!(changed.get("new.hs"), Some(&at(&[1, 2])));
        assert_eq!(changed.len(), 2);
    }

    #[test]
    fn an_added_line_beginning_with_two_plus_signs_is_not_a_header() {
        let diff = "diff --git a/x.rs b/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-old\n+++ new\n@@ -3 +3 @@\n-old3\n+new3\n";
        let changed = assert_ok!("the changed lines", changed_lines(diff));
        assert_eq!(changed, BTreeMap::from([("x.rs".to_owned(), at(&[1, 3]))]));
    }

    #[test]
    fn a_context_line_keeps_the_hunk_open_for_the_next_added_line() {
        let diff = "diff --git a/x.rs b/x.rs\n+++ b/x.rs\n@@ -1 +1,2 @@\n context\n+++ new\n@@ -3 +3 @@\n-old3\n+new3\n";
        let changed = assert_ok!("the changed lines", changed_lines(diff));
        assert_eq!(changed.get("x.rs"), Some(&at(&[1, 2, 3])));
        assert_eq!(changed.len(), 1);
    }

    #[test]
    fn a_no_newline_marker_keeps_the_hunk_open_for_the_next_added_line() {
        let diff = "diff --git a/x.rs b/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+++ new\n@@ -3 +3 @@\n-old3\n+new3\n";
        let changed = assert_ok!("the changed lines", changed_lines(diff));
        assert_eq!(changed.get("x.rs"), Some(&at(&[1, 3])));
        assert_eq!(changed.len(), 1);
    }

    #[test]
    fn a_header_after_a_deletion_only_hunk_names_the_next_file() {
        let diff = "diff --git a/x.rs b/x.rs\n+++ b/x.rs\n@@ -1 +0,0 @@\n-old\ndiff --git a/y.rs b/y.rs\n+++ b/y.rs\n@@ -1 +1 @@\n-old\n+new\n";
        let changed = assert_ok!("the changed lines", changed_lines(diff));
        assert_eq!(changed.get("x.rs"), Some(&at(&[1])));
        assert_eq!(changed.get("y.rs"), Some(&at(&[1])));
        assert_eq!(changed.len(), 2);
    }

    #[test]
    fn a_deleted_line_beginning_with_two_dashes_does_not_hide_the_next_file() {
        let diff = "diff --git a/x.rs b/x.rs\n+++ b/x.rs\n@@ -1,2 +0,0 @@\n--- old\n-second\ndiff --git a/y.rs b/y.rs\n+++ b/y.rs\n@@ -2 +2,2 @@\n-old\n+new\n+more\n";
        let changed = assert_ok!("the changed lines", changed_lines(diff));
        assert_eq!(changed.get("x.rs"), Some(&at(&[1])));
        assert_eq!(changed.get("y.rs"), Some(&at(&[2, 3])));
        assert_eq!(changed.len(), 2);
    }

    #[test]
    fn a_header_after_a_hunk_body_names_the_next_file() {
        // Each file's hunk ends on one side before the next file's
        // header, in turn on the old side, the new side, and both:
        // a header must still be read as a header, not as a body
        // line of the hunk above it.
        let diff = "diff --git a/a.rs b/a.rs\n+++ b/a.rs\n@@ -1 +1,2 @@\n context\ndiff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1,2 +1 @@\n context\ndiff --git a/c.rs b/c.rs\n--- a/c.rs\n+++ b/c.rs\n@@ -1 +0,0 @@\n-old\ndiff --git a/d.rs b/d.rs\n--- a/d.rs\n+++ b/d.rs\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/e.rs b/e.rs\n+++ b/e.rs\n@@ -1 +1 @@\n-old\ndiff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n@@ -0,0 +1,2 @@\n+new\ndiff --git a/g.rs b/g.rs\n--- a/g.rs\n+++ b/g.rs\n@@ -1,2 +1 @@\n+new\ndiff --git a/h.rs b/h.rs\n+++ b/h.rs\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/i.rs b/i.rs\n+++ b/i.rs\n@@ -1 +1,2 @@\n-old\n context\ndiff --git a/j.rs b/j.rs\n+++ b/j.rs\n@@ -1,2 +1 @@\n+new\n context\ndiff --git a/k.rs b/k.rs\n--- a/k.rs\n+++ b/k.rs\n@@ -1 +1 @@\n-old\n+new\n";
        let mut expected = BTreeMap::new();
        expected.insert("a.rs".to_owned(), at(&[1, 2]));
        expected.insert("b.rs".to_owned(), at(&[1]));
        expected.insert("c.rs".to_owned(), at(&[1]));
        expected.insert("d.rs".to_owned(), at(&[1]));
        expected.insert("e.rs".to_owned(), at(&[1]));
        expected.insert("f.rs".to_owned(), at(&[1, 2]));
        expected.insert("g.rs".to_owned(), at(&[1]));
        expected.insert("h.rs".to_owned(), at(&[1]));
        expected.insert("i.rs".to_owned(), at(&[1, 2]));
        expected.insert("j.rs".to_owned(), at(&[1]));
        expected.insert("k.rs".to_owned(), at(&[1]));
        assert_eq!(
            assert_ok!("the changed lines", changed_lines(diff)),
            expected
        );
    }

    #[test]
    fn a_deletion_at_the_top_marks_the_first_line() {
        let diff = "diff --git a/x.rs b/x.rs\n+++ b/x.rs\n@@ -1,2 +0,0 @@\n-a\n-b\ndiff --git a/gone.rs b/gone.rs\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n";
        let changed = assert_ok!("the changed lines", changed_lines(diff));
        assert_eq!(changed.get("x.rs"), Some(&at(&[1])));
        assert_eq!(changed.len(), 1);
    }

    /// A Rust test module with two tests, a helper and a one-line test.
    const RUST: &str = "fn helper() -> u8 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn first() {\n        assert_eq!(helper(), 1);\n    }\n\n    #[tokio::test]\n    #[expect(\n        clippy::x,\n        reason = \"y\"\n    )]\n    async fn second() {\n        let _ = 2;\n    }\n\n    fn not_a_test() {\n        let _ = 3;\n    }\n\n    #[test]\n    fn one_line() {}\n}\n";

    #[test]
    fn a_changed_line_counts_for_the_test_that_holds_it() {
        assert_eq!(rust_tests(RUST, &at(&[11])), named(&["first"]));
        assert_eq!(rust_tests(RUST, &at(&[10])), named(&["first"]));
        assert_eq!(rust_tests(RUST, &at(&[12])), named(&["first"]));
        assert_eq!(rust_tests(RUST, &at(&[20])), named(&["second"]));
        assert_eq!(rust_tests(RUST, &at(&[28])), named(&["one_line"]));
    }

    #[test]
    fn a_changed_attribute_counts_for_its_test() {
        assert_eq!(rust_tests(RUST, &at(&[9])), named(&["first"]));
        assert_eq!(rust_tests(RUST, &at(&[14])), named(&["second"]));
        assert_eq!(rust_tests(RUST, &at(&[16])), named(&["second"]));
        assert_eq!(rust_tests(RUST, &at(&[27])), named(&["one_line"]));
    }

    #[test]
    fn a_line_outside_every_test_counts_for_none() {
        for line in [1, 2, 3, 4, 7, 8, 13, 22, 23, 24, 25, 26, 30] {
            assert_eq!(
                rust_tests(RUST, &at(&[line])),
                BTreeSet::new(),
                "line {line}"
            );
        }
    }

    #[test]
    fn changes_in_several_tests_name_each() {
        assert_eq!(
            rust_tests(RUST, &at(&[11, 21, 28])),
            named(&["first", "one_line", "second"])
        );
    }

    #[test]
    fn an_inner_block_s_brace_does_not_end_the_test() {
        let text = "#[test]\nfn nested() {\n    if true {\n        let _ = 1;\n    }\n    let _ = 2;\n}\n\nfn after() {\n    let _ = 3;\n}\n";
        assert_eq!(rust_tests(text, &at(&[6])), named(&["nested"]));
        assert_eq!(rust_tests(text, &at(&[7])), named(&["nested"]));
        assert_eq!(rust_tests(text, &at(&[10])), BTreeSet::new());
    }

    #[test]
    fn a_function_right_below_a_test_is_no_test() {
        let text = "    #[test]\n    fn a() {}\n    fn helper() {\n        let _ = 1;\n    }\n";
        assert_eq!(rust_tests(text, &at(&[4])), BTreeSet::new());
        assert_eq!(rust_tests(text, &at(&[2])), named(&["a"]));
    }

    #[test]
    fn a_blank_line_cuts_an_attribute_off_the_function_below() {
        let text = "#[test]\n\nfn cut_off() {\n    let _ = 1;\n}\n";
        assert_eq!(rust_tests(text, &at(&[4])), BTreeSet::new());
    }

    #[test]
    fn a_comment_that_names_a_test_attribute_is_none() {
        let text = "// Not #[test]: a helper.\nfn helper() {\n    let _ = 1;\n}\n";
        assert_eq!(rust_tests(text, &at(&[3])), BTreeSet::new());
    }

    #[test]
    fn a_test_whose_closing_brace_is_missing_runs_to_the_end() {
        let text = "#[test]\nfn open() {\n    let _ = 1;\n";
        assert_eq!(rust_tests(text, &at(&[3])), named(&["open"]));
        assert_eq!(rust_tests(text, &at(&[4])), named(&["open"]));
    }

    /// A Haskell test module: a group with an inline test, a test that
    /// names a property, the property, and a helper no test names.
    const HASKELL: &str = "module ModelTest (tests) where\n\nimport Test.Tasty\n\ntests :: TestTree\ntests =\n    testGroup\n        \"Model\"\n        [ testCase \"keeps \\\"its\\\" order\" $ do\n            let x = 1\n            x @?= 1\n        , testProperty \"a step wraps\" propStepWraps\n        ]\n\npropStepWraps :: Property\npropStepWraps = property $ do\n    success\n\npropStepWrapsToo :: Property\npropStepWrapsToo = property success\n\nunused :: Int\nunused = 3\n";

    #[test]
    fn a_line_with_a_label_counts_for_that_label() {
        assert_eq!(
            haskell_tests(HASKELL, &at(&[9])),
            named(&["keeps \"its\" order"])
        );
        assert_eq!(haskell_tests(HASKELL, &at(&[12])), named(&["a step wraps"]));
    }

    #[test]
    fn a_body_line_counts_for_the_nearest_label_above_it() {
        assert_eq!(
            haskell_tests(HASKELL, &at(&[10])),
            named(&["keeps \"its\" order"])
        );
        assert_eq!(
            haskell_tests(HASKELL, &at(&[11])),
            named(&["keeps \"its\" order"])
        );
        assert_eq!(haskell_tests(HASKELL, &at(&[13])), named(&["a step wraps"]));
    }

    #[test]
    fn a_binding_an_entry_names_counts_for_that_entry() {
        assert_eq!(haskell_tests(HASKELL, &at(&[16])), named(&["a step wraps"]));
        assert_eq!(
            haskell_tests(HASKELL, &at(&[15, 17])),
            named(&["a step wraps"])
        );
    }

    #[test]
    fn lines_no_test_reaches_count_for_none() {
        for line in [1, 2, 3, 4, 5, 6, 7, 8, 14, 18, 19, 20, 22, 23, 24] {
            assert_eq!(
                haskell_tests(HASKELL, &at(&[line])),
                BTreeSet::new(),
                "line {line}"
            );
        }
    }

    #[test]
    fn equations_and_signatures_of_one_name_are_one_binding() {
        let lines = [
            "f :: Int", "f 0 = 1", "f n = n", "", "-- | g", "g = 2", "  where", "h = 3",
        ];
        let found = bindings(&lines);
        let spans: Vec<(&str, std::ops::Range<usize>)> = found
            .iter()
            .map(|b| (b.name.as_str(), b.lines.clone()))
            .collect();
        assert_eq!(spans, [("f", 0..4), ("g", 5..7), ("h", 7..8)]);
    }

    #[test]
    fn a_comment_block_at_column_zero_declares_nothing() {
        let lines = [
            "{- | The tests.",
            "the text goes on {- nested -}",
            "still -}",
            "tests = x",
            "{-",
            "f = 1",
            "-}",
            "g = 2",
        ];
        let found = bindings(&lines);
        let names: Vec<&str> = found.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["tests", "g"]);
        assert_eq!(
            in_block_comment(&lines),
            [false, true, true, false, false, true, true, false]
        );
    }

    #[test]
    fn a_word_inside_a_label_is_no_use_of_a_binding() {
        let text = "tests =\n    testGroup\n        \"G\"\n        [ testCase \"the helper\" x\n        , testCase \"uses\" helper\n        ]\n\nhelper :: Assertion\nhelper = pure ()\n";
        assert_eq!(haskell_tests(text, &at(&[9])), named(&["uses"]));
        assert_eq!(outside_strings(r#"a "b \" c" d"#), r#"a "" d"#);
    }

    #[test]
    fn helpers_named_for_tests_make_tests() {
        assert_eq!(labels("typedGolden \"pinned\" f"), ["pinned"]);
        assert_eq!(labels("layoutTest \"t\" x"), ["t"]);
        assert_eq!(labels("modelProperty \"p\" x"), ["p"]);
        assert_eq!(labels("putStrLn \"no\""), Vec::<String>::new());
        assert!(!makes_test("testGroup"));
        assert!(!makes_test("attest"));
        assert!(makes_test("goldenVsString"));
    }

    #[test]
    fn a_group_label_is_no_test() {
        assert_eq!(labels("testGroup \"G\" [testCase \"c\" x]"), ["c"]);
        assert_eq!(labels("goldenVsString \"g\" f"), ["g"]);
        assert_eq!(labels("testCaseSteps \"s\" $"), ["s"]);
        assert_eq!(labels("attest \"no\" x"), Vec::<String>::new());
    }

    #[test]
    fn a_word_counts_only_as_a_whole_identifier() {
        assert!(names_word("f x propA y", "propA"));
        assert!(names_word("propA", "propA"));
        assert!(names_word("(propA)", "propA"));
        assert!(!names_word("propAB", "propA"));
        assert!(!names_word("xpropA", "propA"));
        assert!(!names_word("propA'", "propA"));
        assert!(!names_word("_propA", "propA"));
        assert!(names_word("propAB propA", "propA"));
    }

    #[test]
    fn only_haskell_files_in_a_test_folder_are_test_modules() {
        assert!(is_haskell_test("haskell/wmonad/test/ModelTest.hs"));
        assert!(is_haskell_test("haskell/wmonad/test-assert/test/Main.hs"));
        assert!(!is_haskell_test("haskell/wmonad/core/WMonad/Core.hs"));
        assert!(!is_haskell_test("crates/x/test/a.hs"));
        assert!(!is_haskell_test("haskell/wmonad/test/notes.md"));
    }

    #[test]
    fn the_list_has_its_header_then_rust_then_haskell() {
        let tests = ChangedTests {
            rust: named(&["b", "a"]),
            haskell: named(&["a label"]),
        };
        assert_eq!(
            tests.render(),
            format!("{HEADER}rust a\nrust b\nhaskell a label\n")
        );
        assert_eq!(ChangedTests::default().render(), HEADER);
    }

    #[test]
    fn a_branch_lists_the_tests_its_commits_add_or_change() {
        let repo = crate::support::Repo::init();
        repo.commit(
            &[
                ("crates/a/src/lib.rs", "#[test]\nfn kept() {\n    let _ = 1;\n}\n\n#[test]\nfn edited() {\n    let _ = 1;\n}\n"),
                ("haskell/wmonad/test/T.hs", "tests = testGroup \"T\" [testCase \"old\" x]\n"),
                ("haskell/wmonad/core/C.hs", "c = testCase \"not a test module\" x\n"),
                ("gone.rs", "#[test]\nfn gone() {}\n"),
            ],
            "base",
        );
        repo.git(&["branch", "base"]);
        repo.git(&["rm", "-q", "gone.rs"]);
        repo.commit(
            &[
                ("crates/a/src/lib.rs", "#[test]\nfn kept() {\n    let _ = 1;\n}\n\n#[test]\nfn edited() {\n    let _ = 2;\n}\n\n#[test]\nfn added() {}\n"),
                ("haskell/wmonad/test/T.hs", "tests = testGroup \"T\" [testCase \"new\" x]\n"),
                ("haskell/wmonad/core/C.hs", "c = testCase \"still not a test module\" x\n"),
            ],
            "change",
        );
        let found = assert_ok(&hint!("the changed tests"), run(repo.path(), "base"));
        assert_eq!(found.rust, named(&["added", "edited"]));
        assert_eq!(found.haskell, named(&["new"]));
    }
}
