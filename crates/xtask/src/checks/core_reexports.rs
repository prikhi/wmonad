//! `core-reexports`: keep the pure core private
//! (`docs/agents/haskell.md`, "Layout").
//!
//! Refuses a public library module that re-exports a `wmonad:core` module
//! that `haskell/wmonad/core-reexports.txt` does not name, and a core
//! library stanza without `visibility: private`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::files::{self, ReadError};
use crate::refusal::Refusal;

const PACKAGE: &str = "haskell/wmonad";
const LIST: &str = "haskell/wmonad/core-reexports.txt";
static HEADER: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?sm)^module\s+[\w.]+\s*(\((.*?)\))?\s*where"));
static REEXPORT: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\bmodule\s+(WMonad\.Core(?:\.[\w.]+)?)\b"));
static STANZA_START: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^library core\b"));
static PRIVATE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^\s+visibility:\s*private\s*$"));
static BLOCK_COMMENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?s)\{-.*?-\}"));
static LINE_COMMENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"--[^\n]*"));
static NOT_SPACE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\S"));

/// A pattern written in this file, which the tests compile.
fn pattern(text: &str) -> Regex {
    Regex::new(text).unwrap_or_else(|err| unreachable!("a fixed pattern compiles: {err}"))
}

/// The core showing through the public library.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CoreReexports {
    /// A public module re-exports a core module the list does not name.
    Reexport {
        /// The public module's file, from the root.
        path: PathBuf,
        /// The core module.
        module: String,
    },
    /// The `library core` stanza is not `visibility: private`.
    NotPrivate,
}

impl Refusal for CoreReexports {
    const CHECK: &'static str = "core-reexports";

    fn place(&self) -> String {
        match self {
            Self::Reexport { path, .. } => path.display().to_string(),
            Self::NotPrivate => format!("{PACKAGE}/wmonad.cabal"),
        }
    }

    fn what(&self) -> String {
        match self {
            Self::Reexport { module, .. } => format!("the public library re-exports {module}."),
            Self::NotPrivate => "the core library is not private.".to_owned(),
        }
    }

    fn fix(&self) -> String {
        match self {
            Self::Reexport { module, .. } => format!(
                "Export the stable names from a WMonad module instead, or name {module} in {LIST} if users must see it."
            ),
            Self::NotPrivate => "Keep `visibility: private` in the `library core` stanza (docs/agents/haskell.md, Layout).".to_owned(),
        }
    }
}

/// Check the public library and the cabal file under `root`.
///
/// # Errors
///
/// Fails when a module, the list or the cabal file cannot be read.
pub(crate) fn run(root: &Path) -> Result<Vec<CoreReexports>, ReadError> {
    let names = allowed(root)?;
    let sources = files::under(root, &Path::new(PACKAGE).join("src"), "hs")?;
    let mut refusals = Vec::new();
    for path in sources {
        let text = files::read(&root.join(&path))?;
        for found in REEXPORT.captures_iter(&exports(&text)) {
            let Some(module) = found.get(1).map(|m| m.as_str()) else {
                continue;
            };
            if !names.contains(module) {
                refusals.push(CoreReexports::Reexport {
                    path: path.clone(),
                    module: module.to_owned(),
                });
            }
        }
    }
    let cabal = files::read(&root.join(PACKAGE).join("wmonad.cabal"))?;
    if !stanza(&format!("{cabal}\nend\n")).is_some_and(|body| PRIVATE.is_match(body)) {
        refusals.push(CoreReexports::NotPrivate);
    }
    Ok(refusals)
}

/// The core modules the list lets the public library re-export.
fn allowed(root: &Path) -> Result<BTreeSet<String>, ReadError> {
    let path = root.join(LIST);
    if !path.exists() {
        return Ok(BTreeSet::new());
    }
    Ok(files::splitlines(&files::read(&path)?)
        .into_iter()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| line.trim().to_owned())
        .collect())
}

/// The export list of a module, without its comments.
fn exports(text: &str) -> String {
    let text = BLOCK_COMMENT.replace_all(text, "");
    let text = LINE_COMMENT.replace_all(&text, "");
    HEADER
        .captures(&text)
        .and_then(|c| c.get(2))
        .map_or_else(String::new, |m| m.as_str().to_owned())
}

/// The body of the `library core` stanza: from after its header to the
/// first line after it that starts with a non-space character.
fn stanza(text: &str) -> Option<&str> {
    let start = STANZA_START.find(text)?.end();
    let rest = text.get(start..)?;
    // The header ends right after "core", so the body starts mid-line.
    let mut at_line_start = false;
    for (offset, c) in rest.char_indices() {
        if at_line_start && NOT_SPACE.is_match(c.encode_utf8(&mut [0; 4])) {
            return rest.get(..offset);
        }
        at_line_start = c == '\n';
    }
    None
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::refusal::report;

    const PRIVATE: &str = "  visibility: private\n";

    /// A package with a public module, the re-export list and the cabal
    /// file whose core stanza has `visibility`.
    fn refusals(module: &str, list: &str, visibility: &str) -> Vec<CoreReexports> {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join(PACKAGE).join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("WMonad.hs"), module).unwrap();
        fs::write(dir.path().join(LIST), list).unwrap();
        fs::write(
            dir.path().join(PACKAGE).join("wmonad.cabal"),
            format!("cabal-version: 3.4\nname: wmonad\n\nlibrary core\n{visibility}  hs-source-dirs: core\n\nexecutable wmonad\n  main-is: Main.hs\n"),
        )
        .unwrap();
        run(dir.path()).unwrap()
    }

    #[test]
    fn the_core_imported_not_reexported_passes() {
        let module = "module WMonad (run) where\n\nimport WMonad.Core (run)\n";
        assert_eq!(refusals(module, "# none\n", PRIVATE), []);
    }

    #[test]
    fn a_listed_core_module_reexported_passes() {
        let module = "module WMonad (\n    module WMonad.Core.Layout,\n) where\n\nimport WMonad.Core.Layout\n";
        assert_eq!(
            refusals(module, "# allowed\nWMonad.Core.Layout\n", PRIVATE),
            []
        );
    }

    #[test]
    fn a_reexport_in_a_comment_passes() {
        let module = "{- module WMonad.Core.A -}\nmodule WMonad (\n    -- module WMonad.Core,\n    run,\n) where\n";
        assert_eq!(refusals(module, "# none\n", PRIVATE), []);
    }

    #[test]
    fn an_unlisted_core_module_reexported_is_refused() {
        let module = "module WMonad (\n    module WMonad.Core.Layout,\n) where\n\nimport WMonad.Core.Layout\n";
        let found = refusals(module, "# none\n", PRIVATE);
        assert_eq!(
            report(&found),
            "\ncore-reexports: haskell/wmonad/src/WMonad.hs: the public library re-exports WMonad.Core.Layout.\n    Export the stable names from a WMonad module instead, or name WMonad.Core.Layout in haskell/wmonad/core-reexports.txt if users must see it."
        );
    }

    #[test]
    fn the_core_root_module_reexported_is_refused() {
        let module = "module WMonad (module WMonad.Core) where\n\nimport WMonad.Core\n";
        let found = refusals(module, "# none\n", PRIVATE);
        assert_eq!(
            found,
            [CoreReexports::Reexport {
                path: PathBuf::from("haskell/wmonad/src/WMonad.hs"),
                module: "WMonad.Core".to_owned()
            }]
        );
    }

    #[test]
    fn a_reexport_after_the_header_is_not_an_export() {
        let module = "module WMonad (run) where\n\nx = \"module WMonad.Core\"\n";
        assert_eq!(refusals(module, "", PRIVATE), []);
    }

    #[test]
    fn a_public_core_library_is_refused() {
        let found = refusals("module WMonad (run) where\n", "# none\n", "");
        assert_eq!(found, [CoreReexports::NotPrivate]);
        assert_eq!(
            report(&found),
            "\ncore-reexports: haskell/wmonad/wmonad.cabal: the core library is not private.\n    Keep `visibility: private` in the `library core` stanza (docs/agents/haskell.md, Layout)."
        );
    }

    #[test]
    fn privacy_in_the_next_stanza_does_not_count() {
        let found = refusals("module WMonad (run) where\n", "", "");
        assert_eq!(found, [CoreReexports::NotPrivate]);
        let stanza_text =
            "library core\n  hs-source-dirs: core\n\nlibrary\n  visibility: private\n";
        assert_eq!(
            stanza(&format!("{stanza_text}\nend\n")),
            Some("\n  hs-source-dirs: core\n\n")
        );
    }

    #[test]
    fn a_cabal_file_with_no_core_stanza_is_refused() {
        assert_eq!(stanza("name: wmonad\n"), None);
    }

    #[test]
    fn the_list_skips_comments_and_blank_lines() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(PACKAGE)).unwrap();
        fs::write(
            dir.path().join(LIST),
            "# A comment\n\n  WMonad.Core.A  \n   \nWMonad.Core.B\n",
        )
        .unwrap();
        let expected: BTreeSet<String> =
            ["WMonad.Core.A", "WMonad.Core.B"].map(str::to_owned).into();
        assert_eq!(allowed(dir.path()).unwrap(), expected);
    }

    #[test]
    fn a_missing_list_allows_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(allowed(dir.path()).unwrap(), BTreeSet::new());
    }
}
