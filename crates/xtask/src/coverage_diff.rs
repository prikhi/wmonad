//! The lines whose coverage differs between a base and a branch.
//!
//! `just coverage` writes each side's per-line reports as
//! `coverage/rust.lcov` and `coverage/haskell.lcov`. This task
//! reads both languages' reports and the diff between the base
//! and the working tree, then lists the lines that differ in
//! each language: inside the diff, the new lines no test
//! reaches, and outside it, the lines hit on one side only. A
//! language with a side that has no report, or a report that
//! does not parse, gives one line that says the comparison
//! cannot run for it, and the other language still prints.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use thiserror::Error;

use crate::diff::{FileDiff, Hunk, QuotedPathError, diff_args, parse_diff};
use crate::files::{
    GitError, ReadError, git_stdout, has_extension, is_ancestor, read_if_any, untracked,
};

/// A file's hit count by 1-based line number, by path from the
/// checkout root.
pub(crate) type Coverage = BTreeMap<String, BTreeMap<usize, u64>>;

/// An lcov report that does not parse.
#[derive(Debug, Error)]
#[error("line {line}: {detail}")]
pub(crate) struct LcovError {
    /// The 1-based line of the report that does not parse.
    pub(crate) line: usize,
    /// What is wrong with that line.
    pub(crate) detail: String,
}

/// The coverage comparison could not run.
#[derive(Debug, Error)]
pub(crate) enum CoverageError {
    /// Git failed.
    #[error(transparent)]
    Git(#[from] GitError),
    /// A file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// A diff header whose path cannot be read as written.
    #[error("{source}")]
    Diff {
        /// What is wrong with the header.
        #[source]
        source: QuotedPathError,
    },
}

/// One language's per-line report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Language {
    /// Rust, from llvm-cov's `coverage/rust.lcov`.
    Rust,
    /// Haskell, from hpc's `coverage/haskell.lcov`.
    Haskell,
}

impl Language {
    /// The report's file name under `coverage/`.
    const fn file(self) -> &'static str {
        match self {
            Self::Rust => "rust.lcov",
            Self::Haskell => "haskell.lcov",
        }
    }

    /// The source files' extension, as git spells it.
    const fn extension(self) -> &'static str {
        match self {
            Self::Rust => "rs",
            Self::Haskell => "hs",
        }
    }

    /// The language's name in the report's heading.
    const fn name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Haskell => "Haskell",
        }
    }

    /// The sentence under the heading that says what a line
    /// counts.
    const fn counting(self) -> &'static str {
        match self {
            Self::Rust => {
                "A line counts when any code on it ran, as llvm-cov counts it, so a total above can move with no line listed.\n"
            }
            Self::Haskell => {
                "A line counts when any hpc box that starts on it ran, so an expressions total above can move with no line listed.\n"
            }
        }
    }
}

/// The lines whose coverage differs, by path from the checkout root.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Comparison {
    /// Lines the diff adds or changes that no test reaches on the
    /// branch, by branch path.
    pub(crate) inside: BTreeMap<String, BTreeSet<usize>>,
    /// Lines outside the diff hit on the base only, by branch path
    /// and branch line number.
    pub(crate) base_only: BTreeMap<String, BTreeSet<usize>>,
    /// Lines outside the diff hit on the branch only, by branch
    /// path.
    pub(crate) branch_only: BTreeMap<String, BTreeSet<usize>>,
}

impl Comparison {
    /// The report as a person reads it, with the short commit name
    /// `base` in its heading. The branch side is named no commit:
    /// in CI it is the merge commit. When `base_moved` holds, the
    /// base is no ancestor of this branch, so the report says
    /// that its newer lines count as this diff.
    pub(crate) fn render(&self, base: &str, base_moved: bool, language: Language) -> String {
        let mut text = format!(
            "== {} lines whose coverage differs between {base} and this branch\n",
            language.name()
        );
        if base_moved {
            text.push_str(
                "The base is not an ancestor of this branch, so lines the base changed since the branch point count as this diff. Merge the base first to see the pull request's view.\n",
            );
        }
        text.push_str(language.counting());
        section(
            &mut text,
            "In this pull request's diff, not covered",
            &self.inside,
        );
        section(
            &mut text,
            "Outside this pull request's diff, covered on the base only",
            &self.base_only,
        );
        section(
            &mut text,
            "Outside this pull request's diff, covered on the branch only",
            &self.branch_only,
        );
        text
    }
}

/// One list of the report: its heading with its count, then one row
/// per file, or `(none)` when the list is empty.
fn section(text: &mut String, title: &str, listed: &BTreeMap<String, BTreeSet<usize>>) {
    let count: usize = listed.values().map(BTreeSet::len).sum();
    writeln!(text, "{title} ({count}):").unwrap_or_default();
    if listed.is_empty() {
        text.push_str("  (none)\n");
        return;
    }
    for (path, lines) in listed {
        writeln!(text, "  {path}: {}", format_lines(lines)).unwrap_or_default();
    }
}

/// The lines, in order, with each run of consecutive lines as one
/// range.
fn format_lines(lines: &BTreeSet<usize>) -> String {
    let mut text = String::new();
    let mut first: Option<usize> = None;
    let mut last: Option<usize> = None;
    let push = |out: &mut String, range_first: usize, range_last: usize| {
        if !out.is_empty() {
            out.push_str(", ");
        }
        if range_first == range_last {
            write!(out, "{range_first}").unwrap_or_default();
        } else {
            write!(out, "{range_first}-{range_last}").unwrap_or_default();
        }
    };
    for &line in lines {
        match (first, last) {
            (Some(_), Some(end)) if line == end + 1 => last = Some(line),
            _ => {
                if let (Some(start), Some(end)) = (first, last) {
                    push(&mut text, start, end);
                }
                first = Some(line);
                last = Some(line);
            }
        }
    }
    if let (Some(start), Some(end)) = (first, last) {
        push(&mut text, start, end);
    }
    text
}

/// The per-line comparison of `branch`, the checkout being reported,
/// against the checkout `base_dir` measured for `base`, an exact
/// commit. The diff runs between `base` and the branch's working
/// tree. Each language compares on its own, Rust first: a
/// language whose side has no report, or a report that does not
/// parse, gives its one line that says the comparison cannot run
/// for it, and the other language still prints.
///
/// # Errors
///
/// Fails when git fails, a report cannot be read, or a `--- `,
/// `+++ `, `rename from` or `rename to` header in a diff still
/// hides its path.
pub(crate) fn run(branch: &Path, base_dir: &Path, base: &str) -> Result<String, CoverageError> {
    let mut text = String::new();
    text.push_str(&compare_language(branch, base_dir, base, Language::Rust)?);
    text.push_str(&compare_language(
        branch,
        base_dir,
        base,
        Language::Haskell,
    )?);
    Ok(text)
}

/// One language's per-line comparison, as `run` reports it.
///
/// # Errors
///
/// Fails when git fails, a report cannot be read, or a diff
/// header still hides its path. A report that is not there, or
/// that does not parse, is the one line that says the
/// comparison cannot run for this language.
fn compare_language(
    branch: &Path,
    base_dir: &Path,
    base: &str,
    language: Language,
) -> Result<String, CoverageError> {
    let file = language.file();
    let Some(base_text) = read_if_any(&base_dir.join("coverage").join(file))? else {
        return Ok(no_report(language, "the base side"));
    };
    let Some(branch_text) = read_if_any(&branch.join("coverage").join(file))? else {
        return Ok(no_report(language, "this branch"));
    };
    let base_root = git_stdout(base_dir, &["rev-parse", "--show-toplevel"])?
        .trim()
        .to_owned();
    let branch_root = git_stdout(branch, &["rev-parse", "--show-toplevel"])?
        .trim()
        .to_owned();
    let base_cov = match parse_lcov(&base_text, &base_root) {
        Ok(cov) => cov,
        Err(err) => return Ok(unparsable(language, "the base side", &err)),
    };
    let branch_cov = match parse_lcov(&branch_text, &branch_root) {
        Ok(cov) => cov,
        Err(err) => return Ok(unparsable(language, "this branch", &err)),
    };
    let diff = git_stdout(
        branch,
        &diff_args(&["-M", base, "--", &format!("*.{}", language.extension())]),
    )?;
    let untracked = untracked_for(branch, language.extension())?;
    let base_label = git_stdout(branch, &["rev-parse", "--short", base])?
        .trim()
        .to_owned();
    let diff = parse_diff(&diff).map_err(|source| CoverageError::Diff { source })?;
    let found = compare(&base_cov, &branch_cov, &diff, &untracked);
    let base_moved = !is_ancestor(branch, base)?;
    Ok(found.render(&base_label, base_moved, language))
}

/// The one line a language with no report on one side gives.
fn no_report(language: Language, side: &str) -> String {
    format!(
        "The per-line comparison cannot run: {side} has no coverage/{}.\n",
        language.file()
    )
}

/// The one line a language with a report that does not parse on
/// one side gives. The line carries the error, so a broken report
/// reads apart from a missing one.
fn unparsable(language: Language, side: &str, err: &LcovError) -> String {
    format!(
        "The per-line comparison cannot run: {side}'s coverage/{} does not parse: {err}.\n",
        language.file()
    )
}

/// The files of `extension` that the branch has but git does not
/// know, as paths from the repository root. A file measured but
/// not committed counts as wholly added.
///
/// # Errors
///
/// Fails when git cannot list the untracked files.
fn untracked_for(dir: &Path, extension: &str) -> Result<Vec<String>, GitError> {
    Ok(untracked(dir)?
        .into_iter()
        .filter(|path| has_extension(path, extension))
        .collect())
}

/// The hit counts of an lcov report `text`, by path from `root`.
/// Records outside `root` are left out, and records of one file
/// merge, with a line's hits summed. Only `SF:`, `DA:` and
/// `end_of_record` matter; every other record is skipped.
///
/// # Errors
///
/// Fails on an `SF:`, `DA:` or `end_of_record` that does not parse.
/// It also fails on a `DA:` outside a file record. It also fails
/// on a file record the report ends without closing. The error
/// names its line. An unclosed record's error names its `SF:` line.
pub(crate) fn parse_lcov(text: &str, root: &str) -> Result<Coverage, LcovError> {
    let error = |line: usize, detail: String| LcovError { line, detail };
    let mut found: Coverage = BTreeMap::new();
    // The path of the file record being read, or none when no record
    // is open. An inner `None` means the record is outside `root`:
    // its `DA:` lines still parse, but nothing is kept.
    let mut current: Option<Option<String>> = None;
    // The `SF:` line and path of the open record, for the error a
    // report that ends without closing it gets.
    let mut open_record: Option<(usize, String)> = None;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        if let Some(path) = line.strip_prefix("SF:") {
            if current.is_some() {
                return Err(error(number, "SF: inside a file record".to_owned()));
            }
            if path.is_empty() {
                return Err(error(number, "SF: names no file".to_owned()));
            }
            open_record = Some((number, path.to_owned()));
            current = Some(relative_to_root(path, root));
        } else if let Some(body) = line.strip_prefix("DA:") {
            let Some(target) = current.as_ref() else {
                return Err(error(number, "DA: outside a file record".to_owned()));
            };
            let (line_no, hits) = parse_da(number, body)?;
            if let Some(path) = target {
                let lines = found.entry(path.clone()).or_default();
                let total = lines.entry(line_no).or_insert(0);
                *total = total.saturating_add(hits);
            }
        } else if line == "end_of_record" {
            if current.take().is_none() {
                return Err(error(
                    number,
                    "end_of_record outside a file record".to_owned(),
                ));
            }
            open_record = None;
        } else if line.starts_with("end_of_record") {
            return Err(error(
                number,
                format!("end_of_record does not parse: {line:?}"),
            ));
        }
    }
    if let Some((line, path)) = open_record {
        return Err(error(
            line,
            format!("SF: {path} record has no end_of_record"),
        ));
    }
    Ok(found)
}

/// A `DA:` body as a `(line, hits)` pair. A third, checksum field
/// is allowed and read by no one here.
///
/// # Errors
///
/// Fails when the body does not hold a line number and a hit count.
fn parse_da(number: usize, body: &str) -> Result<(usize, u64), LcovError> {
    let bad = |what: &str| LcovError {
        line: number,
        detail: format!("DA: {what} in {body:?}"),
    };
    let parts: Vec<&str> = body.split(',').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return Err(bad("does not hold a line and a hit count"));
    }
    let line_no = parts
        .first()
        .and_then(|part| part.parse::<usize>().ok())
        .filter(|line_no| *line_no > 0)
        .ok_or_else(|| bad("names no line"))?;
    let hits = parts
        .get(1)
        .and_then(|part| part.parse::<u64>().ok())
        .ok_or_else(|| bad("names no hit count"))?;
    if parts.len() == 3 && parts.get(2).is_none_or(|part| part.is_empty()) {
        return Err(bad("has an empty checksum"));
    }
    Ok((line_no, hits))
}

/// `path` from `root`, or none when `path` is outside `root`.
fn relative_to_root(path: &str, root: &str) -> Option<String> {
    Path::new(path)
        .strip_prefix(Path::new(root))
        .ok()
        .filter(|rest| !rest.is_empty())
        .and_then(|rest| rest.to_str())
        .map(str::to_owned)
}

/// The lines whose coverage differs between `base` and `branch`,
/// through `diffs`, the diff between them, plus `untracked`, the
/// files the branch has but git does not know, which count as
/// wholly added.
pub(crate) fn compare(
    base: &Coverage,
    branch: &Coverage,
    diffs: &[FileDiff],
    untracked: &[String],
) -> Comparison {
    let mut diffs: Vec<FileDiff> = diffs.to_vec();
    for path in untracked {
        if !diffs
            .iter()
            .any(|file| file.new_path.as_deref() == Some(path.as_str()))
        {
            diffs.push(FileDiff {
                old_path: None,
                new_path: Some(path.clone()),
                hunks: Vec::new(),
            });
        }
    }
    let mut found = Comparison::default();
    let mut known: BTreeSet<&str> = BTreeSet::new();
    for file in &diffs {
        if let Some(old) = &file.old_path {
            known.insert(old.as_str());
        }
        if let Some(new) = &file.new_path {
            known.insert(new.as_str());
        }
        compare_file(file, base, branch, &mut found);
    }
    // A file no diff names keeps its number on both sides, so its
    // lines compare directly.
    let mut paths: BTreeSet<&str> = BTreeSet::new();
    paths.extend(base.keys().map(String::as_str));
    paths.extend(branch.keys().map(String::as_str));
    for path in paths {
        if known.contains(path) {
            continue;
        }
        let base_lines = base.get(path);
        let branch_lines = branch.get(path);
        let mut lines: BTreeSet<usize> = BTreeSet::new();
        if let Some(base_map) = base_lines {
            lines.extend(base_map.keys().copied());
        }
        if let Some(branch_map) = branch_lines {
            lines.extend(branch_map.keys().copied());
        }
        for line in lines {
            let base_hit = base_lines.and_then(|map| map.get(&line).copied());
            let branch_hit = branch_lines.and_then(|map| map.get(&line).copied());
            if hit(base_hit) && !hit(branch_hit) {
                found
                    .base_only
                    .entry(path.to_owned())
                    .or_default()
                    .insert(line);
            } else if hit(branch_hit) && !hit(base_hit) {
                found
                    .branch_only
                    .entry(path.to_owned())
                    .or_default()
                    .insert(line);
            }
        }
    }
    found
}

/// Whether a hit count is a hit: present and above zero.
fn hit(count: Option<u64>) -> bool {
    count.is_some_and(|count| count > 0)
}

/// One file's lines into `found`. A file with no base side is
/// wholly inside the diff. A file with no branch side lists
/// nothing. A base line the diff removes is listed nowhere.
fn compare_file(file: &FileDiff, base: &Coverage, branch: &Coverage, found: &mut Comparison) {
    let Some(new_path) = &file.new_path else {
        return;
    };
    let branch_lines = branch.get(new_path);
    let Some(old_path) = &file.old_path else {
        if let Some(branch_lines) = branch_lines {
            for (line, &hits) in branch_lines {
                if hits == 0 {
                    found
                        .inside
                        .entry(new_path.clone())
                        .or_default()
                        .insert(*line);
                }
            }
        }
        return;
    };
    let base_lines = base.get(old_path);
    if let Some(branch_lines) = branch_lines {
        for (line, &hits) in branch_lines {
            if hits == 0 && in_hunk(&file.hunks, *line, true) {
                found
                    .inside
                    .entry(new_path.clone())
                    .or_default()
                    .insert(*line);
            }
        }
    }
    // The lines the hunks leave alone map to the same line on the
    // other side, shifted by what the hunks above them added or
    // took. Compare each such line once, by its branch number.
    let mut gap: BTreeMap<usize, (Option<u64>, Option<u64>)> = BTreeMap::new();
    if let Some(branch_lines) = branch_lines {
        for (line, &hits) in branch_lines {
            if in_hunk(&file.hunks, *line, true) {
                continue;
            }
            let base_hit = map_new_to_old(&file.hunks, *line)
                .and_then(|old| base_lines.and_then(|lines| lines.get(&old).copied()));
            gap.insert(*line, (Some(hits), base_hit));
        }
    }
    if let Some(base_lines) = base_lines {
        for (line, &hits) in base_lines {
            if in_hunk(&file.hunks, *line, false) {
                continue;
            }
            if let Some(new) = map_old_to_new(&file.hunks, *line) {
                gap.entry(new).or_insert((None, Some(hits)));
            }
        }
    }
    for (line, (branch_hit, base_hit)) in gap {
        if hit(base_hit) && !hit(branch_hit) {
            found
                .base_only
                .entry(new_path.clone())
                .or_default()
                .insert(line);
        } else if hit(branch_hit) && !hit(base_hit) {
            found
                .branch_only
                .entry(new_path.clone())
                .or_default()
                .insert(line);
        }
    }
}

/// Whether `line` lies in a hunk's range, on the new side when
/// `new` is true and on the old side when it is false.
fn in_hunk(hunks: &[Hunk], line: usize, new: bool) -> bool {
    hunks.iter().any(|hunk| {
        let (start, count) = if new {
            (hunk.new_start, hunk.new_count)
        } else {
            (hunk.old_start, hunk.old_count)
        };
        line >= start && line < start + count
    })
}

/// The first line after a range: one past its last line, or one
/// past the line a zero-count range sits after.
const fn first_after(start: usize, count: usize) -> usize {
    if count == 0 { start + 1 } else { start + count }
}

/// The old line a gap line `new` of the new side is the same line
/// as. Callers check `new` is not in a hunk before calling.
fn map_new_to_old(hunks: &[Hunk], new: usize) -> Option<usize> {
    let mut shift: isize = 0;
    for hunk in hunks {
        if new < first_after(hunk.new_start, hunk.new_count) {
            break;
        }
        // Each hunk shifts the gap lines after it by its own count
        // difference alone. The starts already carry the shift of
        // the hunks before them, so a difference of `first_after`
        // values would count that shift again.
        shift += hunk.old_count.cast_signed() - hunk.new_count.cast_signed();
    }
    usize::try_from(new.cast_signed() + shift).ok()
}

/// The new line a gap line `old` of the old side is the same line
/// as. Callers check `old` is not in a hunk before calling.
fn map_old_to_new(hunks: &[Hunk], old: usize) -> Option<usize> {
    let mut shift: isize = 0;
    for hunk in hunks {
        if old < first_after(hunk.old_start, hunk.old_count) {
            break;
        }
        // As in `map_new_to_old`: each hunk contributes its own
        // count difference alone, not the difference of its
        // starts, which already carry earlier hunks' shifts.
        shift += hunk.new_count.cast_signed() - hunk.old_count.cast_signed();
    }
    usize::try_from(old.cast_signed() + shift).ok()
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_err, assert_ok, assert_starts_with};

    use super::*;
    use crate::support::lcov_record;

    /// A list of path to lines, as a comparison holds it.
    fn listed(entries: &[(&str, &[usize])]) -> BTreeMap<String, BTreeSet<usize>> {
        entries
            .iter()
            .map(|(path, lines)| {
                (
                    (*path).to_owned(),
                    lines.iter().copied().collect::<BTreeSet<usize>>(),
                )
            })
            .collect()
    }

    /// The comparison of two lcov texts, with roots `/base` and
    /// `/branch`, through a diff text and no untracked files.
    fn compared(base: &str, branch: &str, diff: &str) -> Comparison {
        compared_with(base, branch, diff, &[])
    }

    /// As `compared`, with untracked files.
    fn compared_with(base: &str, branch: &str, diff: &str, untracked: &[&str]) -> Comparison {
        let base_cov = assert_ok!("the base report parsed", parse_lcov(base, "/base"));
        let branch_cov = assert_ok!("the branch report parsed", parse_lcov(branch, "/branch"));
        let untracked: Vec<String> = untracked.iter().map(|path| (*path).to_owned()).collect();
        let diffs = assert_ok!("the diff parsed", parse_diff(diff));
        compare(&base_cov, &branch_cov, &diffs, &untracked)
    }

    /// An lcov record for `path` under `root`, with lines
    /// `1..=count` hit once, except `missed`, which have no hits.
    fn hit_except(root: &str, path: &str, count: usize, missed: &[usize]) -> String {
        let lines: Vec<(usize, u64)> = (1..=count)
            .map(|line| (line, u64::from(!missed.contains(&line))))
            .collect();
        lcov_record(root, path, &lines)
    }

    /// A diff that changes one line of `path`, at `line`.
    fn change(path: &str, line: usize) -> String {
        format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{line} +{line} @@\n-old\n+new\n"
        )
    }

    #[test]
    fn both_sides_hit_with_different_counts_is_no_difference() {
        let base = lcov_record("/base", "crates/x.rs", &[(1, 1), (2, 0), (3, 4)]);
        let branch = lcov_record("/branch", "crates/x.rs", &[(1, 5), (2, 0), (3, 1)]);
        assert_eq!(compared(&base, &branch, ""), Comparison::default());
    }

    #[test]
    fn an_added_file_lists_its_uncovered_lines_inside() {
        let diff = "diff --git a/crates/new.rs b/crates/new.rs\nnew file mode 100644\n--- /dev/null\n+++ b/crates/new.rs\n@@ -0,0 +1,2 @@\n+a\n+b\n";
        let branch = lcov_record("/branch", "crates/new.rs", &[(1, 2), (2, 0)]);
        let found = compared("", &branch, diff);
        assert_eq!(found.inside, listed(&[("crates/new.rs", &[2])]));
        assert_eq!(found.base_only, BTreeMap::new());
        assert_eq!(found.branch_only, BTreeMap::new());
    }

    #[test]
    fn an_untracked_file_counts_beside_a_diffed_file() {
        let branch = format!(
            "{}{}",
            lcov_record("/branch", "crates/x.rs", &[(1, 1)]),
            lcov_record("/branch", "crates/new.rs", &[(1, 0)])
        );
        let found = compared_with("", &branch, &change("crates/x.rs", 1), &["crates/new.rs"]);
        assert_eq!(found.inside, listed(&[("crates/new.rs", &[1])]));
    }

    #[test]
    fn a_plain_non_ascii_path_matches_its_lcov_path() {
        // With core.quotePath=false git prints a non-ASCII path as
        // it is, with no quotes, and the plain path matches.
        let diff = "diff --git a/é.rs b/é.rs\n--- a/é.rs\n+++ b/é.rs\n@@ -1 +1 @@\n-old\n+new\n";
        let base = lcov_record("/base", "é.rs", &[(1, 1)]);
        let branch = lcov_record("/branch", "é.rs", &[(1, 0)]);
        let found = compared(&base, &branch, diff);
        assert_eq!(found.inside, listed(&[("é.rs", &[1])]));
        assert_eq!(found.base_only, BTreeMap::new());
        assert_eq!(found.branch_only, BTreeMap::new());
    }

    #[test]
    fn a_deleted_line_beginning_with_two_dashes_is_not_a_header() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -1 +0,0 @@\n--- old\n";
        let base = lcov_record("/base", "crates/x.rs", &[(1, 1), (2, 1)]);
        let branch = lcov_record("/branch", "crates/x.rs", &[(1, 1)]);
        assert_eq!(compared(&base, &branch, diff), Comparison::default());
    }

    #[test]
    fn an_added_line_beginning_with_two_plus_signs_is_not_a_header() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -0,0 +1 @@\n+++ new\n";
        let base = lcov_record("/base", "crates/x.rs", &[(1, 1)]);
        let branch = lcov_record("/branch", "crates/x.rs", &[(1, 0), (2, 1)]);
        let found = compared(&base, &branch, diff);
        assert_eq!(found.inside, listed(&[("crates/x.rs", &[1])]));
        assert_eq!(found.base_only, BTreeMap::new());
        assert_eq!(found.branch_only, BTreeMap::new());
    }

    #[test]
    fn a_deleted_file_lists_nothing() {
        let diff = "diff --git a/crates/gone.rs b/crates/gone.rs\ndeleted file mode 100644\n--- a/crates/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n";
        let base = lcov_record("/base", "crates/gone.rs", &[(1, 3)]);
        assert_eq!(compared(&base, "", diff), Comparison::default());
    }

    #[test]
    fn empty_lists_print_none() {
        assert_eq!(
            Comparison::default().render("abc1234", false, Language::Rust),
            "== Rust lines whose coverage differs between abc1234 and this branch\nA line counts when any code on it ran, as llvm-cov counts it, so a total above can move with no line listed.\nIn this pull request's diff, not covered (0):\n  (none)\nOutside this pull request's diff, covered on the base only (0):\n  (none)\nOutside this pull request's diff, covered on the branch only (0):\n  (none)\n"
        );
    }

    #[test]
    fn haskell_lists_print_under_the_haskell_heading() {
        assert_eq!(
            Comparison::default().render("abc1234", false, Language::Haskell),
            "== Haskell lines whose coverage differs between abc1234 and this branch\nA line counts when any hpc box that starts on it ran, so an expressions total above can move with no line listed.\nIn this pull request's diff, not covered (0):\n  (none)\nOutside this pull request's diff, covered on the base only (0):\n  (none)\nOutside this pull request's diff, covered on the branch only (0):\n  (none)\n"
        );
    }

    #[test]
    fn a_moved_base_prints_its_line_under_the_heading() {
        let text = Comparison::default().render("abc1234", true, Language::Rust);
        assert_starts_with!(
            "the rendered report",
            "== Rust lines whose coverage differs between abc1234 and this branch\nThe base is not an ancestor of this branch, so lines the base changed since the branch point count as this diff. Merge the base first to see the pull request's view.\nA line counts when any code on it ran",
            &text
        );
    }

    #[test]
    fn format_lines_joins_one_run_and_prints_a_single_line() {
        assert_eq!(format_lines(&BTreeSet::from([5])), "5");
        assert_eq!(format_lines(&BTreeSet::from([1, 2, 3])), "1-3");
        assert_eq!(format_lines(&BTreeSet::from([1, 3, 4, 6])), "1, 3-4, 6");
        assert_eq!(format_lines(&BTreeSet::new()), "");
    }

    #[test]
    fn an_unclosed_file_record_is_an_error_naming_its_sf_line() {
        let first = assert_err!(
            "the report with no end_of_record",
            parse_lcov("SF:/base/crates/x.rs\nDA:1,1\n", "/base")
        );
        assert_eq!(first.line, 1);
        assert_contains!("the error", "SF: /base/crates/x.rs", &first.to_string());
        assert_contains!("the error", "end_of_record", &first.to_string());
        let second = assert_err!(
            "the report with a second record unclosed",
            parse_lcov(
                "SF:/base/crates/a.rs\nDA:1,1\nend_of_record\nSF:/base/crates/b.rs\nDA:2,0\n",
                "/base"
            )
        );
        assert_eq!(second.line, 4);
        assert_contains!("the error", "SF: /base/crates/b.rs", &second.to_string());
        // A record outside the root is still a record: one the
        // report ends without closing is an error too.
        let outside = assert_err!(
            "the report with an unclosed outside-root record",
            parse_lcov("SF:/other/crates/x.rs\nDA:1,1\n", "/base")
        );
        assert_eq!(outside.line, 1);
        assert_contains!("the error", "SF: /other/crates/x.rs", &outside.to_string());
        // Positive control: an empty report has no records, and
        // no record left unclosed.
        assert_eq!(
            assert_ok!("the empty report", parse_lcov("", "/base")),
            BTreeMap::new()
        );
    }

    #[test]
    fn an_sf_inside_a_file_record_is_an_error() {
        let err = assert_err!(
            "the report with an SF inside a record",
            parse_lcov("SF:/base/a.rs\nDA:1,1\nSF:/base/b.rs\n", "/base")
        );
        assert_eq!(err.line, 3);
        assert_contains!("the error", "SF: inside a file record", &err.to_string());
    }

    #[test]
    fn a_malformed_end_of_record_names_its_line() {
        let err = assert_err!(
            "the report with a bad end_of_record",
            parse_lcov("SF:/base/a.rs\nDA:1,1\nend_of_recordx\n", "/base")
        );
        assert_eq!(err.line, 3);
        assert_contains!(
            "the error",
            "end_of_record does not parse",
            &err.to_string()
        );
    }

    #[test]
    fn a_da_with_the_wrong_shape_names_its_line() {
        let cases: [(&str, &str); 4] = [
            ("DA:1\n", "does not hold a line and a hit count"),
            ("DA:1,1,chk,extra\n", "does not hold a line and a hit count"),
            ("DA:1,one\n", "names no hit count"),
            ("DA:1,1,\n", "has an empty checksum"),
        ];
        for (da, said) in cases {
            let text = format!("SF:/base/crates/x.rs\n{da}end_of_record\n");
            let err = assert_err!("the report with a bad DA", parse_lcov(&text, "/base"));
            assert_eq!(err.line, 2);
            assert_contains!("the error", said, &err.to_string());
        }
    }

    #[test]
    fn a_malformed_lcov_names_its_line() {
        let err_da = assert_err!(
            "the report with a DA before any SF",
            parse_lcov("DA:1,1\n", "/base")
        );
        assert_eq!(err_da.line, 1);
        assert_contains!("the error", "DA:", &err_da.to_string());
        let err_sf = assert_err!(
            "the report with a bad SF",
            parse_lcov("SF:\nend_of_record\n", "/base")
        );
        assert_eq!(err_sf.line, 1);
        let err_bad_da = assert_err!(
            "the report with a bad DA",
            parse_lcov("SF:/base/crates/x.rs\nDA:one,1\nend_of_record\n", "/base")
        );
        assert_eq!(err_bad_da.line, 2);
        let err_zero = assert_err!(
            "the report with a DA on line zero",
            parse_lcov("SF:/base/crates/x.rs\nDA:0,1\nend_of_record\n", "/base")
        );
        assert_eq!(err_zero.line, 2);
        let err_end = assert_err!(
            "the report with a lone end_of_record",
            parse_lcov("end_of_record\n", "/base")
        );
        assert_eq!(err_end.line, 1);
    }

    #[test]
    fn relative_to_root_keeps_only_whole_components_under_it() {
        assert_eq!(
            relative_to_root("/base/crates/x.rs", "/base"),
            Some("crates/x.rs".to_owned())
        );
        assert_eq!(
            relative_to_root("/base/crates/x.rs", "/base/"),
            Some("crates/x.rs".to_owned())
        );
        assert_eq!(relative_to_root("/x.rs", "/"), Some("x.rs".to_owned()));
        assert_eq!(relative_to_root("/base2/crates/x.rs", "/base"), None);
        assert_eq!(relative_to_root("/base", "/base"), None);
        assert_eq!(relative_to_root("/base/", "/base"), None);
        assert_eq!(relative_to_root("crates/x.rs", "/base"), None);
    }

    #[test]
    fn records_outside_the_root_are_left_out() {
        let text = "SF:/other/crates/x.rs\nDA:1,5\nend_of_record\nSF:/base2/crates/x.rs\nDA:1,5\nend_of_record\nSF:/base/crates/x.rs\nDA:2,0\nend_of_record\n";
        let found = assert_ok!("the report parsed", parse_lcov(text, "/base"));
        assert_eq!(found, listed_coverage(&[("crates/x.rs", &[(2, 0)])]));
    }

    /// A coverage map, as `listed` but with hit counts.
    fn listed_coverage(entries: &[(&str, &[(usize, u64)])]) -> Coverage {
        entries
            .iter()
            .map(|(path, lines)| {
                (
                    (*path).to_owned(),
                    lines.iter().copied().collect::<BTreeMap<usize, u64>>(),
                )
            })
            .collect()
    }

    #[test]
    fn records_of_one_file_merge() {
        let text = "SF:/base/crates/x.rs\nDA:1,2\nDA:2,0\nend_of_record\nSF:/base/crates/x.rs\nDA:3,4\nDA:2,1\nend_of_record\n";
        let found = assert_ok!("the report parsed", parse_lcov(text, "/base"));
        assert_eq!(
            found,
            listed_coverage(&[("crates/x.rs", &[(1, 2), (2, 1), (3, 4)])])
        );
    }

    #[test]
    fn a_da_with_a_checksum_parses() {
        let text = "SF:/base/crates/x.rs\nDA:1,2,abc123\nend_of_record\n";
        let found = assert_ok!("the report parsed", parse_lcov(text, "/base"));
        assert_eq!(found, listed_coverage(&[("crates/x.rs", &[(1, 2)])]));
    }

    #[test]
    fn other_records_are_skipped() {
        let text = "TN:\nSF:/base/crates/x.rs\nFN:1,f\nFNDA:1,f\nFNF:1\nFNH:1\nDA:1,2\nBRDA:1,0,0,1\nBRF:1\nBRH:1\nLF:1\nLH:1\nend_of_record\n";
        let found = assert_ok!("the report parsed", parse_lcov(text, "/base"));
        assert_eq!(found, listed_coverage(&[("crates/x.rs", &[(1, 2)])]));
    }

    #[test]
    fn a_changed_line_uncovered_on_both_sides_is_listed_inside() {
        let base = lcov_record("/base", "crates/x.rs", &[(1, 1), (2, 0), (3, 1)]);
        let branch = lcov_record("/branch", "crates/x.rs", &[(1, 1), (2, 0), (3, 1)]);
        let found = compared(&base, &branch, &change("crates/x.rs", 2));
        assert_eq!(found.inside, listed(&[("crates/x.rs", &[2])]));
        assert_eq!(found.base_only, BTreeMap::new());
        assert_eq!(found.branch_only, BTreeMap::new());
    }

    /// The comparison of `base` and `branch` through a change to
    /// line 2 of `crates/x.rs`.
    fn gap_changed(base: &str, branch: &str) -> Comparison {
        compared(base, branch, &change("crates/x.rs", 2))
    }

    #[test]
    fn a_gap_line_hit_on_the_base_only_counts_when_the_branch_has_no_record() {
        let base = lcov_record("/base", "crates/x.rs", &[(1, 1), (2, 1)]);
        assert_eq!(
            gap_changed(&base, ""),
            Comparison {
                base_only: listed(&[("crates/x.rs", &[1])]),
                ..Comparison::default()
            }
        );
    }

    #[test]
    fn a_file_present_on_one_side_only_compares_line_by_line() {
        let base = lcov_record("/base", "crates/only-base.rs", &[(1, 1), (2, 0)]);
        let branch = lcov_record("/branch", "crates/only-branch.rs", &[(1, 0), (2, 3)]);
        let found = compared(&base, &branch, "");
        assert_eq!(found.base_only, listed(&[("crates/only-base.rs", &[1])]));
        assert_eq!(
            found.branch_only,
            listed(&[("crates/only-branch.rs", &[2])])
        );
        assert_eq!(found.inside, BTreeMap::new());
    }

    #[test]
    fn a_base_gap_line_with_no_branch_counterpart_is_base_only() {
        let base = lcov_record("/base", "crates/x.rs", &[(1, 1), (2, 1)]);
        let branch = lcov_record("/branch", "crates/x.rs", &[(2, 1)]);
        assert_eq!(
            gap_changed(&base, &branch),
            Comparison {
                base_only: listed(&[("crates/x.rs", &[1])]),
                ..Comparison::default()
            }
        );
    }

    #[test]
    fn a_gap_line_hit_on_the_branch_only_counts_when_the_base_has_no_record() {
        let branch = lcov_record("/branch", "crates/x.rs", &[(1, 1), (2, 1)]);
        assert_eq!(
            gap_changed("", &branch),
            Comparison {
                branch_only: listed(&[("crates/x.rs", &[1])]),
                ..Comparison::default()
            }
        );
    }

    #[test]
    fn a_covered_changed_line_is_listed_nowhere() {
        let base = lcov_record("/base", "crates/x.rs", &[(1, 1), (2, 0)]);
        let branch = lcov_record("/branch", "crates/x.rs", &[(1, 1), (2, 3)]);
        assert_eq!(
            compared(&base, &branch, &change("crates/x.rs", 2)),
            Comparison::default()
        );
    }

    #[test]
    fn a_line_moved_within_a_file_is_inside() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -2 +1,0 @@\n-moved\n@@ -5,0 +5 @@\n+moved\n";
        let base = lcov_record(
            "/base",
            "crates/x.rs",
            &[(1, 1), (2, 1), (3, 1), (4, 1), (5, 1)],
        );
        let branch = lcov_record(
            "/branch",
            "crates/x.rs",
            &[(1, 1), (2, 1), (3, 1), (4, 1), (5, 0)],
        );
        let found = compared(&base, &branch, diff);
        assert_eq!(found.inside, listed(&[("crates/x.rs", &[5])]));
        assert_eq!(found.base_only, BTreeMap::new());
        assert_eq!(found.branch_only, BTreeMap::new());
    }

    #[test]
    fn an_untracked_file_counts_as_wholly_added() {
        let branch = lcov_record("/branch", "crates/new.rs", &[(1, 0), (2, 3), (3, 0)]);
        let found = compared_with("", &branch, "", &["crates/new.rs"]);
        assert_eq!(found.inside, listed(&[("crates/new.rs", &[1, 3])]));
        assert_eq!(found.base_only, BTreeMap::new());
        assert_eq!(found.branch_only, BTreeMap::new());
    }

    #[test]
    fn a_line_that_only_shifted_is_no_difference() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -0,0 +1 @@\n+inserted\n";
        let base = lcov_record("/base", "crates/x.rs", &[(1, 1), (2, 0)]);
        let branch = lcov_record("/branch", "crates/x.rs", &[(1, 5), (2, 1), (3, 0)]);
        assert_eq!(compared(&base, &branch, diff), Comparison::default());
    }

    #[test]
    fn two_insertions_shift_a_gap_line_by_both() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -1,0 +2 @@\n+inserted\n@@ -3,0 +5 @@\n+inserted\n";
        let base = hit_except("/base", "crates/x.rs", 4, &[]);
        let branch = hit_except("/branch", "crates/x.rs", 6, &[]);
        assert_eq!(compared(&base, &branch, diff), Comparison::default());
    }

    #[test]
    fn a_gap_line_after_two_insertions_is_reported_by_its_branch_number() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -1,0 +2 @@\n+inserted\n@@ -3,0 +5 @@\n+inserted\n";
        let base = hit_except("/base", "crates/x.rs", 4, &[]);
        let branch = hit_except("/branch", "crates/x.rs", 6, &[6]);
        let found = compared(&base, &branch, diff);
        assert_eq!(found.base_only, listed(&[("crates/x.rs", &[6])]));
        assert_eq!(found.inside, BTreeMap::new());
        assert_eq!(found.branch_only, BTreeMap::new());
    }

    #[test]
    fn a_gap_line_after_two_deletions_is_reported_by_its_branch_number() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -1 +0,0 @@\n-one\n@@ -3 +1,0 @@\n-three\n";
        let base = hit_except("/base", "crates/x.rs", 6, &[6]);
        let branch = hit_except("/branch", "crates/x.rs", 4, &[]);
        let found = compared(&base, &branch, diff);
        assert_eq!(found.branch_only, listed(&[("crates/x.rs", &[4])]));
        assert_eq!(found.inside, BTreeMap::new());
        assert_eq!(found.base_only, BTreeMap::new());
    }

    #[test]
    fn a_gap_line_after_a_two_line_insertion_maps_through_the_hunk() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -2,0 +3,2 @@\n+inserted\n+inserted\n";
        let base = hit_except("/base", "crates/x.rs", 5, &[5]);
        let branch = hit_except("/branch", "crates/x.rs", 7, &[5]);
        let found = compared(&base, &branch, diff);
        assert_eq!(found.base_only, listed(&[("crates/x.rs", &[5])]));
        assert_eq!(found.branch_only, listed(&[("crates/x.rs", &[7])]));
        assert_eq!(found.inside, BTreeMap::new());
    }

    #[test]
    fn a_gap_line_after_a_two_line_deletion_maps_through_the_hunk() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -3,2 +2,0 @@\n-three\n-four\n";
        let base = hit_except("/base", "crates/x.rs", 5, &[]);
        let branch = hit_except("/branch", "crates/x.rs", 2, &[]);
        let found = compared(&base, &branch, diff);
        assert_eq!(found.base_only, listed(&[("crates/x.rs", &[3])]));
        assert_eq!(found.inside, BTreeMap::new());
        assert_eq!(found.branch_only, BTreeMap::new());
    }

    #[test]
    fn a_new_uncovered_line_lands_inside() {
        let diff = "diff --git a/crates/x.rs b/crates/x.rs\n--- a/crates/x.rs\n+++ b/crates/x.rs\n@@ -2,0 +3 @@\n+new\n";
        let base = lcov_record("/base", "crates/x.rs", &[(1, 1), (2, 1)]);
        let branch = lcov_record("/branch", "crates/x.rs", &[(1, 1), (2, 1), (3, 0)]);
        let found = compared(&base, &branch, diff);
        assert_eq!(found.inside, listed(&[("crates/x.rs", &[3])]));
    }

    #[test]
    fn a_renamed_file_maps_to_its_new_name() {
        let diff = "diff --git a/old.rs b/new.rs\nsimilarity index 100%\nrename from old.rs\nrename to new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -0,0 +1 @@\n+inserted\n";
        let base = lcov_record("/base", "old.rs", &[(1, 1), (2, 1)]);
        let branch = lcov_record("/branch", "new.rs", &[(1, 1), (2, 0), (3, 1)]);
        let found = compared(&base, &branch, diff);
        assert_eq!(found.base_only, listed(&[("new.rs", &[2])]));
        assert_eq!(found.inside, BTreeMap::new());
        assert_eq!(found.branch_only, BTreeMap::new());
    }

    #[test]
    fn a_line_outside_the_diff_hit_on_one_side_only_lands_outside() {
        let base = lcov_record("/base", "crates/x.rs", &[(1, 1), (2, 1)]);
        let base2 = lcov_record("/base", "crates/y.rs", &[(3, 0)]);
        let branch = lcov_record("/branch", "crates/x.rs", &[(1, 1), (2, 0)]);
        let branch2 = lcov_record("/branch", "crates/y.rs", &[(3, 2)]);
        let base = format!("{base}{base2}");
        let branch = format!("{branch}{branch2}");
        let found = compared(&base, &branch, "");
        assert_eq!(found.base_only, listed(&[("crates/x.rs", &[2])]));
        assert_eq!(found.branch_only, listed(&[("crates/y.rs", &[3])]));
        assert_eq!(found.inside, BTreeMap::new());
    }

    #[test]
    fn a_path_outside_the_repository_is_left_out_of_the_comparison() {
        let base = "SF:/usr/lib/rustlib/src/rust/library/std/src/lib.rs\nDA:1,5\nend_of_record\n";
        let branch = "SF:/other/x.rs\nDA:1,5\nend_of_record\n";
        assert_eq!(compared(base, branch, ""), Comparison::default());
    }

    #[test]
    fn consecutive_lines_join_into_a_range() {
        let comparison = Comparison {
            inside: listed(&[("crates/x.rs", &[190, 191, 192, 193, 195, 196, 200])]),
            base_only: BTreeMap::new(),
            branch_only: BTreeMap::new(),
        };
        assert_contains!(
            "the rendered report",
            "In this pull request's diff, not covered (7):\n  crates/x.rs: 190-193, 195-196, 200\n",
            &comparison.render("abc1234", false, Language::Rust)
        );
    }

    #[test]
    fn files_are_sorted_by_path() {
        let comparison = Comparison {
            inside: listed(&[("crates/z.rs", &[1]), ("crates/a.rs", &[2])]),
            base_only: BTreeMap::new(),
            branch_only: BTreeMap::new(),
        };
        assert_eq!(
            comparison.render("abc1234", false, Language::Rust),
            "== Rust lines whose coverage differs between abc1234 and this branch\nA line counts when any code on it ran, as llvm-cov counts it, so a total above can move with no line listed.\nIn this pull request's diff, not covered (2):\n  crates/a.rs: 2\n  crates/z.rs: 1\nOutside this pull request's diff, covered on the base only (0):\n  (none)\nOutside this pull request's diff, covered on the branch only (0):\n  (none)\n"
        );
    }

    #[test]
    fn map_functions_shift_gap_lines_through_a_hunk() {
        let hunks = vec![Hunk {
            old_start: 2,
            old_count: 1,
            new_start: 2,
            new_count: 2,
        }];
        assert_eq!(map_new_to_old(&hunks, 1), Some(1));
        assert_eq!(map_new_to_old(&hunks, 4), Some(3));
        assert_eq!(map_old_to_new(&hunks, 1), Some(1));
        assert_eq!(map_old_to_new(&hunks, 3), Some(4));
    }

    /// A repo with one commit of `crates/x.rs`, and that commit's hash.
    fn one_commit_repo() -> (crate::support::Repo, String) {
        let repo = crate::support::Repo::init();
        repo.commit(&[("crates/x.rs", "one\n")], "base");
        let base = repo.head();
        (repo, base)
    }

    #[test]
    fn waits_a_run_with_a_malformed_base_report_says_so_and_still_prints_the_other_language() {
        let (repo, base) = one_commit_repo();
        let base_dir = crate::support::empty_base_dir();
        crate::support::write_file(&base_dir.path().join("coverage/rust.lcov"), "DA:1,1\n");
        crate::support::write_file(&repo.path().join("coverage/rust.lcov"), "");
        // Positive control: the Haskell side parses on both
        // sides, so it prints its (empty) lists.
        crate::support::write_lcov(base_dir.path(), "haskell.lcov", &[]);
        crate::support::write_lcov(repo.path(), "haskell.lcov", &[]);
        let found = assert_ok!(
            "the run with a malformed base report",
            run(repo.path(), base_dir.path(), &base)
        );
        assert_contains!(
            "the run's report",
            "The per-line comparison cannot run: the base side's coverage/rust.lcov does not parse: line 1: DA: outside a file record.\n",
            &found
        );
        assert_contains!(
            "the run's report",
            "== Haskell lines whose coverage differs between",
            &found
        );
    }

    #[test]
    fn waits_a_run_says_so_when_the_branch_has_no_haskell_report() {
        let (repo, base) = one_commit_repo();
        let base_dir = crate::support::empty_base_dir();
        // Positive control: the Rust report parses on both
        // sides, so Rust prints its (empty) lists.
        crate::support::write_file(&base_dir.path().join("coverage/rust.lcov"), "");
        crate::support::write_file(&repo.path().join("coverage/rust.lcov"), "");
        crate::support::write_lcov(base_dir.path(), "haskell.lcov", &[]);
        let found = assert_ok!(
            "the run with no Haskell report on the branch",
            run(repo.path(), base_dir.path(), &base)
        );
        assert_contains!(
            "the run's report",
            "The per-line comparison cannot run: this branch has no coverage/haskell.lcov.\n",
            &found
        );
        assert_contains!(
            "the run's report",
            "== Rust lines whose coverage differs between",
            &found
        );
    }

    #[test]
    fn waits_a_run_counts_an_untracked_haskell_file_as_wholly_added() {
        let (repo, base) = one_commit_repo();
        let base_dir = crate::support::measured_out(
            &repo,
            "haskell.lcov",
            &[],
            &[("haskell/wmonad/Spike.hs", &[(1, 0)])],
        );
        crate::support::write_file(&repo.path().join("haskell/wmonad/Spike.hs"), "x\n");
        let found = assert_ok!(
            "the run with an untracked Haskell file",
            run(repo.path(), base_dir.path(), &base)
        );
        assert_contains!(
            "the run's report",
            "In this pull request's diff, not covered (1):\n  haskell/wmonad/Spike.hs: 1\n",
            &found
        );
    }

    #[test]
    fn waits_a_run_counts_an_untracked_file_as_wholly_added() {
        let (repo, base) = one_commit_repo();
        let base_dir = crate::support::measured_out(
            &repo,
            "rust.lcov",
            &[("crates/x.rs", &[(1, 1)])],
            &[("crates/x.rs", &[(1, 1)]), ("crates/new.rs", &[(1, 0)])],
        );
        crate::support::write_file(&repo.path().join("crates/new.rs"), "new\n");
        let found = assert_ok!(
            "the run with an untracked file",
            run(repo.path(), base_dir.path(), &base)
        );
        assert_contains!(
            "the run's report",
            "In this pull request's diff, not covered (1):\n  crates/new.rs: 1\n",
            &found
        );
    }
}
