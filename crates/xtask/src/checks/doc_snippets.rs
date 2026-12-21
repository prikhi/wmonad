//! `doc-snippets`: keep the Haskell in docs for people real
//! (`docs/agents/docs-style.md`, "Markdown").
//!
//! Every ```` ```haskell ```` block in `README.md` and `docs/` (outside
//! `docs/agents/`) must appear, line for line, between `-- snippet: NAME`
//! and `-- end snippet` in a file under `docs/snippets/`. Every snippet
//! must be shown by some doc, and every snippet file must typecheck with
//! GHC. So a sketch in the docs cannot drift from code that compiles.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{self, Command};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use regex::Regex;
use thiserror::Error;

use crate::files::{self, ReadError};
use crate::refusal::{Refusal, report};

const RULES: &str = "docs/agents/docs-style.md, \"Markdown\"";
static SNIPPET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?ms)^-- snippet: (\S+)\n(.*?)^-- end snippet$")
        .unwrap_or_else(|err| unreachable!("a fixed pattern compiles: {err}"))
});

/// A doc block, snippet or snippet file out of step.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DocSnippets {
    /// A doc's Haskell block is in no snippet file.
    Unmarked {
        /// The doc, from the root.
        path: PathBuf,
        /// The block's opening fence line, from 1.
        line: usize,
    },
    /// No doc shows a snippet.
    Unshown {
        /// The snippet file, from the root.
        path: PathBuf,
        /// The snippet's name.
        name: String,
    },
    /// A snippet file does not typecheck.
    Broken {
        /// The snippet file, from the root.
        path: PathBuf,
        /// What GHC said.
        output: String,
    },
}

impl Refusal for DocSnippets {
    const CHECK: &'static str = "doc-snippets";

    fn place(&self) -> String {
        match self {
            Self::Unmarked { path, line } => format!("{}:{line}", path.display()),
            Self::Unshown { path, name } => format!("{}, snippet {name}", path.display()),
            Self::Broken { path, .. } => path.display().to_string(),
        }
    }

    fn what(&self) -> String {
        match self {
            Self::Unmarked { .. } => "this Haskell block is not in any snippet file.",
            Self::Unshown { .. } => "no doc shows this snippet.",
            Self::Broken { .. } => "this snippet file does not typecheck.",
        }
        .to_owned()
    }

    fn fix(&self) -> String {
        match self {
            Self::Unmarked { .. } => "Put it between `-- snippet: NAME` and `-- end snippet` in a file under docs/snippets/, with stand-in types so it typechecks, and copy it back here exactly.".to_owned(),
            Self::Unshown { .. } => "Show it in a doc, or delete it.".to_owned(),
            Self::Broken { output, .. } => output.trim().to_owned(),
        }
    }

    fn show(&self) -> String {
        format!(
            "\n{}: {}: {}\n\n{}\n",
            Self::CHECK,
            self.place(),
            self.what(),
            self.fix()
        )
    }

    fn stderr(refusals: &[Self]) -> String {
        format!("{}\nRules: {RULES}\n\n", report(refusals))
    }
}

/// Why `doc-snippets` could not run.
#[derive(Debug, Error)]
pub(crate) enum DocSnippetsError {
    /// A doc or snippet file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// GHC could not run.
    #[error("could not run ghc: {0}")]
    Ghc(io::Error),
    /// GHC's scratch folder could not be made.
    #[error("could not make a scratch folder for ghc: {0}")]
    Scratch(io::Error),
}

/// A snippet's place: its file and name.
type Place = (PathBuf, String);

/// Check the docs and snippets under `root`, typechecking with `ghc`.
///
/// # Errors
///
/// Fails when a file cannot be read or GHC cannot run.
pub(crate) fn run(root: &Path, ghc: &Path) -> Result<Vec<DocSnippets>, DocSnippetsError> {
    let regions = snippets(root)?;
    let mut shown = vec![false; regions.len()];
    let by_body: HashMap<&str, usize> = regions
        .iter()
        .enumerate()
        .map(|(i, (body, _))| (body.as_str(), i))
        .collect();
    let mut refusals = Vec::new();
    for (path, line, block) in doc_blocks(root)? {
        if let Some(&index) = by_body.get(block.as_str()) {
            if let Some(seen) = shown.get_mut(index) {
                *seen = true;
            }
        } else {
            refusals.push(DocSnippets::Unmarked { path, line });
        }
    }
    for ((_, (path, name)), seen) in regions.iter().zip(&shown) {
        if !seen {
            refusals.push(DocSnippets::Unshown {
                path: path.clone(),
                name: name.clone(),
            });
        }
    }
    let scratch = scratch_dir().map_err(DocSnippetsError::Scratch)?;
    let typechecked = snippet_files(root).and_then(|files| {
        let mut broken = Vec::new();
        for path in files {
            if let Some(output) = typecheck(ghc, &root.join(&path), &scratch)? {
                broken.push(DocSnippets::Broken { path, output });
            }
        }
        Ok(broken)
    });
    fs::remove_dir_all(&scratch).unwrap_or_default();
    refusals.extend(typechecked?);
    Ok(refusals)
}

/// A new, empty scratch folder for GHC's output, named after the process
/// and a counter. A folder already there is never reused.
fn scratch_dir() -> io::Result<PathBuf> {
    scratch_in(&std::env::temp_dir())
}

/// How many taken names `scratch_in` skips before it gives up.
const SCRATCH_TRIES: usize = 1000;

/// A new, empty folder in `base`, as `scratch_dir` makes them.
fn scratch_in(base: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    for _ in 0..SCRATCH_TRIES {
        let dir = base.join(format!(
            "xtask-doc-snippets-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match make_new_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::other(
        "every scratch folder name tried was taken",
    ))
}

/// Make a folder that must not exist yet.
#[expect(
    clippy::create_dir,
    reason = "create_dir fails on a folder that exists, which is the point: none is reused"
)]
fn make_new_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir(dir)
}

/// Text as Python's text mode reads it: `\r\n` and `\r` become `\n`.
fn universal(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Each Haskell block in the docs for people: the doc, its opening fence
/// line and the block's text without trailing space.
fn doc_blocks(root: &Path) -> Result<Vec<(PathBuf, usize, String)>, ReadError> {
    let mut docs = vec![PathBuf::from("README.md")];
    docs.extend(files::under(root, Path::new("docs"), "md")?);
    let mut found = Vec::new();
    for doc in docs {
        let full = root.join(&doc);
        let in_agents = doc
            .components()
            .any(|c| matches!(c, Component::Normal(n) if n == "agents"));
        if !full.exists() || in_agents {
            continue;
        }
        let text = universal(&files::read(&full)?);
        let lines = files::splitlines(&text);
        let mut start: Option<usize> = None;
        for (index, line) in lines.iter().enumerate() {
            let number = index + 1;
            match start {
                None if line.trim() == "```haskell" => start = Some(number),
                Some(open) if line.trim() == "```" => {
                    let body = lines.get(open..number - 1).unwrap_or_default().join("\n");
                    found.push((doc.clone(), open, body.trim_end().to_owned()));
                    start = None;
                }
                _ => {}
            }
        }
    }
    Ok(found)
}

/// The `.hs` files directly in `docs/snippets`, sorted, from the root.
fn snippet_files(root: &Path) -> Result<Vec<PathBuf>, DocSnippetsError> {
    let dir = root.join("docs/snippets");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(ReadError { path: dir, source }.into()),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| ReadError {
            path: dir.clone(),
            source,
        })?;
        let path = Path::new("docs/snippets").join(entry.file_name());
        if path.extension().is_some_and(|e| e == "hs") {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// Every marked region, in the order first seen: its text without
/// trailing space, and where it is. A text marked twice keeps its first
/// place in the order and its last file and name.
fn snippets(root: &Path) -> Result<Vec<(String, Place)>, DocSnippetsError> {
    let mut found: Vec<(String, Place)> = Vec::new();
    for path in snippet_files(root)? {
        let text = universal(&files::read(&root.join(&path))?);
        for captures in SNIPPET.captures_iter(&text) {
            let (Some(name), Some(body)) = (captures.get(1), captures.get(2)) else {
                continue;
            };
            let body = body.as_str().trim_end().to_owned();
            let place = (path.clone(), name.as_str().to_owned());
            if let Some(entry) = found.iter_mut().find(|(b, _)| *b == body) {
                entry.1 = place;
            } else {
                found.push((body, place));
            }
        }
    }
    Ok(found)
}

/// Typecheck one snippet file. Its output when GHC refuses it.
fn typecheck(ghc: &Path, path: &Path, scratch: &Path) -> Result<Option<String>, DocSnippetsError> {
    let out = Command::new(ghc)
        .args(["-fno-code", "-Wall", "-Werror", "-outputdir"])
        .arg(scratch)
        .arg(path)
        .output()
        .map_err(DocSnippetsError::Ghc)?;
    Ok((!out.status.success()).then(|| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    const FENCE: &str = "```haskell\nanswer :: Int\n```\n";
    const GOOD: &str = "module Sketch (answer) where\n\n-- snippet: answer\nanswer :: Int\n-- end snippet\nanswer = 42\n";

    /// A tree with a doc and, if given, a snippet file, and a stand-in
    /// GHC that passes every file, or fails each one whose text holds
    /// "BROKEN".
    fn tree(doc: &str, doc_path: &str, snippet: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let doc_file = dir.path().join(doc_path);
        fs::create_dir_all(doc_file.parent().unwrap()).unwrap();
        fs::write(doc_file, doc).unwrap();
        if let Some(text) = snippet {
            fs::create_dir_all(dir.path().join("docs/snippets")).unwrap();
            fs::write(dir.path().join("docs/snippets/Sketch.hs"), text).unwrap();
        }
        let ghc = dir.path().join("fake-ghc");
        fs::write(&ghc, "#!/bin/sh\nfor f; do :; done\nif grep -q BROKEN \"$f\"; then echo \"$f: type error\"; exit 1; fi\n").unwrap();
        fs::set_permissions(&ghc, fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    fn refusals(doc: &str, doc_path: &str, snippet: Option<&str>) -> Vec<DocSnippets> {
        let dir = tree(doc, doc_path, snippet);
        run(dir.path(), &dir.path().join("fake-ghc")).unwrap()
    }

    #[test]
    fn waits_a_block_that_matches_a_snippet_that_typechecks_passes() {
        assert_eq!(refusals(FENCE, "README.md", Some(GOOD)), []);
    }

    #[test]
    fn waits_agent_files_are_left_alone() {
        assert_eq!(refusals(FENCE, "docs/agents/rules.md", None), []);
    }

    #[test]
    fn waits_a_block_with_no_snippet_is_refused() {
        let found = refusals(&format!("# Page\n\n{FENCE}"), "docs/page.md", None);
        assert_eq!(
            found,
            [DocSnippets::Unmarked {
                path: PathBuf::from("docs/page.md"),
                line: 3
            }]
        );
        assert_eq!(
            DocSnippets::stderr(&found),
            "\ndoc-snippets: docs/page.md:3: this Haskell block is not in any snippet file.\n\nPut it between `-- snippet: NAME` and `-- end snippet` in a file under docs/snippets/, with stand-in types so it typechecks, and copy it back here exactly.\n\nRules: docs/agents/docs-style.md, \"Markdown\"\n\n"
        );
    }

    #[test]
    fn waits_a_snippet_no_doc_shows_is_refused() {
        let found = refusals("# Page\n", "README.md", Some(GOOD));
        assert_eq!(
            found,
            [DocSnippets::Unshown {
                path: PathBuf::from("docs/snippets/Sketch.hs"),
                name: "answer".to_owned()
            }]
        );
        assert_eq!(found[0].place(), "docs/snippets/Sketch.hs, snippet answer");
    }

    #[test]
    fn waits_a_snippet_that_does_not_typecheck_is_refused() {
        let broken = GOOD.replace("answer = 42", "answer = BROKEN");
        let found = refusals(FENCE, "README.md", Some(&broken));
        let [DocSnippets::Broken { path, output }] = found.as_slice() else {
            unreachable!("one broken file: {found:?}")
        };
        assert_eq!(path, Path::new("docs/snippets/Sketch.hs"));
        assert!(output.ends_with("Sketch.hs: type error\n"), "{output}");
    }

    #[test]
    fn waits_carriage_returns_read_as_python_reads_them() {
        let doc = "```haskell\r\nanswer :: Int\r\n```\r\n";
        let snippet = GOOD.replace('\n', "\r\n");
        assert_eq!(refusals(doc, "README.md", Some(&snippet)), []);
    }

    #[test]
    fn waits_a_missing_ghc_is_an_error() {
        let dir = tree(FENCE, "README.md", Some(GOOD));
        let err = run(dir.path(), Path::new("/no/such/ghc")).unwrap_err();
        assert!(matches!(err, DocSnippetsError::Ghc(_)), "{err}");
    }

    #[test]
    fn a_scratch_folder_left_behind_is_skipped() {
        // nextest runs each test in its own process, so the counter is 0.
        let stale = std::env::temp_dir().join(format!("xtask-doc-snippets-{}-0", process::id()));
        fs::create_dir_all(&stale).unwrap();
        let fresh = scratch_dir().unwrap();
        assert_eq!(
            fresh.file_name().unwrap().to_string_lossy(),
            format!("xtask-doc-snippets-{}-1", process::id())
        );
        fs::remove_dir(stale).unwrap();
        fs::remove_dir(fresh).unwrap();
    }

    #[test]
    fn a_scratch_folder_that_cannot_be_made_is_an_error() {
        let parent = tempfile::tempdir().unwrap();
        let file = parent.path().join("plain");
        fs::write(&file, "").unwrap();
        let err = scratch_in(&file).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotADirectory, "{err}");
    }

    #[test]
    fn scratch_folders_are_new_each_time() {
        let (a, b) = (scratch_dir().unwrap(), scratch_dir().unwrap());
        assert_ne!(a, b);
        fs::remove_dir(a).unwrap();
        fs::remove_dir(b).unwrap();
    }

    #[test]
    fn a_snippets_folder_that_is_a_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("docs")).unwrap();
        fs::write(dir.path().join("docs/snippets"), "").unwrap();
        assert!(matches!(
            snippet_files(dir.path()),
            Err(DocSnippetsError::Read(_))
        ));
    }

    #[test]
    fn a_text_marked_twice_keeps_its_first_place_and_last_name() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("docs/snippets")).unwrap();
        let twice = "-- snippet: one\nx = 1\n-- end snippet\n-- snippet: two\ny = 2\n-- end snippet\n-- snippet: three\nx = 1\n-- end snippet\n";
        fs::write(dir.path().join("docs/snippets/A.hs"), twice).unwrap();
        let found = snippets(dir.path()).unwrap();
        let names: Vec<&str> = found.iter().map(|(_, (_, name))| name.as_str()).collect();
        assert_eq!(names, ["three", "two"]);
    }
}
