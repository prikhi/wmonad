//! `unsafe-placement`: keep `unsafe` Rust in its one crate
//! (`docs/agents/rust.md`, "Crates"; `docs/adr/0022`).
//!
//! Refuses `unsafe` outside `crates/wmonad-backend`, a crate root elsewhere
//! without `#![forbid(unsafe_code)]`, and a dependency of `wmonad-comp` on
//! the unsafe crate.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use crate::files::{self, ReadError};
use crate::refusal::Refusal;

const UNSAFE_CRATES: [&str; 1] = ["wmonad-backend"];
const FORBID: &str = "#![forbid(unsafe_code)]";
const RULES: &str = "docs/agents/rust.md, Crates";
const DEPENDENCY_TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

static WORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"\bunsafe\b"));
static STRING: LazyLock<Regex> = LazyLock::new(|| pattern(r#""(\\.|[^"\\])*""#));

/// A pattern written in this file, which the tests compile.
fn pattern(text: &str) -> Regex {
    Regex::new(text).unwrap_or_else(|err| unreachable!("a fixed pattern compiles: {err}"))
}

/// `unsafe` where it may not be.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UnsafePlacement {
    /// A line of a safe crate uses `unsafe`.
    Unsafe {
        /// The file, from the repository root.
        path: PathBuf,
        /// The line, from 1.
        line: usize,
        /// The crate's folder name.
        krate: String,
    },
    /// A safe crate's root lacks `#![forbid(unsafe_code)]`.
    NoForbid {
        /// The crate root, from the repository root.
        path: PathBuf,
    },
    /// `wmonad-comp` depends on the unsafe crate.
    CompDepends {
        /// The unsafe crate.
        name: String,
    },
}

impl Refusal for UnsafePlacement {
    const CHECK: &'static str = "unsafe-placement";

    fn place(&self) -> String {
        match self {
            Self::Unsafe { path, line, .. } => format!("{}:{line}", path.display()),
            Self::NoForbid { path } => path.display().to_string(),
            Self::CompDepends { .. } => "crates/wmonad-comp/Cargo.toml".to_owned(),
        }
    }

    fn what(&self) -> String {
        match self {
            Self::Unsafe { krate, .. } => format!("`unsafe` in {krate}, which forbids it."),
            Self::NoForbid { .. } => format!("the crate root lacks {FORBID}."),
            Self::CompDepends { name } => format!("wmonad-comp depends on {name}."),
        }
    }

    fn fix(&self) -> String {
        let fix = match self {
            Self::Unsafe { .. } => {
                "Move the code behind a safe API in wmonad-backend, and ask the owner first."
            }
            Self::NoForbid { .. } => "Add it at the top of the crate root.",
            Self::CompDepends { .. } => {
                "Only the wmonad-compositor binary links the unsafe crate; pass what wmonad-comp needs in from there."
            }
        };
        format!("{fix} ({RULES})")
    }
}

/// Why `unsafe-placement` could not run.
#[derive(Debug, Error)]
pub(crate) enum UnsafePlacementError {
    /// A file or folder could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// `wmonad-comp`'s manifest is not TOML.
    #[error("{path} is not TOML: {source}")]
    Toml {
        /// The manifest.
        path: PathBuf,
        /// What failed.
        source: toml::de::Error,
    },
}

/// Check the crates under `root`.
///
/// # Errors
///
/// Fails when a crate's files cannot be read, or `wmonad-comp`'s manifest
/// is not TOML.
pub(crate) fn run(root: &Path) -> Result<Vec<UnsafePlacement>, UnsafePlacementError> {
    let mut refusals = Vec::new();
    for krate in crates(root)? {
        check_crate(root, &krate, &mut refusals)?;
    }
    let comp = root.join("crates/wmonad-comp/Cargo.toml");
    if comp.exists() {
        let text = files::read(&comp)?;
        let manifest: toml::Table = text.parse().map_err(|source| UnsafePlacementError::Toml {
            path: comp.clone(),
            source,
        })?;
        for name in dependencies(&manifest) {
            if UNSAFE_CRATES.contains(&name.as_str()) {
                refusals.push(UnsafePlacement::CompDepends { name });
            }
        }
    }
    Ok(refusals)
}

/// The crate folders under `root/crates` that hold a `Cargo.toml`, as paths
/// from `root`, sorted.
fn crates(root: &Path) -> Result<Vec<PathBuf>, ReadError> {
    let dir = root.join("crates");
    let mut found = Vec::new();
    for entry in read_dir(&dir)? {
        let name = entry.file_name();
        if dir.join(&name).join("Cargo.toml").exists() {
            found.push(Path::new("crates").join(name));
        }
    }
    found.sort();
    Ok(found)
}

/// Every problem in one crate, its folder given from `root`.
fn check_crate(
    root: &Path,
    krate: &Path,
    refusals: &mut Vec<UnsafePlacement>,
) -> Result<(), ReadError> {
    let name = krate
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    if UNSAFE_CRATES.contains(&name.as_str()) {
        return Ok(());
    }
    let mut sources = Vec::new();
    rust_files(root, krate, &mut sources)?;
    sources.sort();
    for path in sources {
        let text = files::read(&root.join(&path))?;
        for (index, line) in files::splitlines(&text).into_iter().enumerate() {
            if WORD.is_match(&code(line)) {
                refusals.push(UnsafePlacement::Unsafe {
                    path: path.clone(),
                    line: index + 1,
                    krate: name.clone(),
                });
            }
        }
    }
    for crate_root in ["src/lib.rs", "src/main.rs"] {
        let path = krate.join(crate_root);
        let full = root.join(&path);
        if full.exists() && !files::read(&full)?.contains(FORBID) {
            refusals.push(UnsafePlacement::NoForbid { path });
        }
    }
    Ok(())
}

/// A line without its string literals and its comment.
fn code(line: &str) -> String {
    let unquoted = STRING.replace_all(line, "\"\"");
    unquoted.split("//").next().unwrap_or_default().to_owned()
}

/// Every `.rs` file under `dir` (given from `root`), at any depth, as paths
/// from `root`. Symbolic links to folders are not followed.
fn rust_files(root: &Path, dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), ReadError> {
    for entry in read_dir(&root.join(dir))? {
        let path = dir.join(entry.file_name());
        let kind = entry.file_type().map_err(|source| ReadError {
            path: root.join(&path),
            source,
        })?;
        if kind.is_dir() {
            rust_files(root, &path, found)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
    Ok(())
}

/// The entries of a folder.
fn read_dir(dir: &Path) -> Result<Vec<fs::DirEntry>, ReadError> {
    let error = |source: io::Error| ReadError {
        path: dir.to_path_buf(),
        source,
    };
    fs::read_dir(dir)
        .map_err(error)?
        .collect::<Result<_, _>>()
        .map_err(error)
}

/// Every dependency name in a Cargo manifest, of every kind and target,
/// sorted.
fn dependencies(manifest: &toml::Table) -> BTreeSet<String> {
    let top = DEPENDENCY_TABLES
        .iter()
        .filter_map(|kind| manifest.get(*kind));
    let per_target = manifest
        .get("target")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(toml::Table::values)
        .flat_map(|target| {
            DEPENDENCY_TABLES
                .iter()
                .filter_map(move |kind| target.get(*kind))
        });
    top.chain(per_target)
        .filter_map(toml::Value::as_table)
        .flat_map(|table| table.keys().cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refusal::report;

    /// A small crate tree, `wmonad-comp` (safe) and `wmonad-backend`
    /// (unsafe), then the given files.
    fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let file = dir.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        write(
            "crates/wmonad-comp/Cargo.toml",
            "[package]\nname = \"wmonad-comp\"\n\n[dependencies]\nsmithay = \"1\"\n",
        );
        write(
            "crates/wmonad-comp/src/lib.rs",
            "//! Policy.\n\n#![forbid(unsafe_code)]\n",
        );
        write(
            "crates/wmonad-backend/Cargo.toml",
            "[package]\nname = \"wmonad-backend\"\n",
        );
        write(
            "crates/wmonad-backend/src/lib.rs",
            "//! FFI.\n\npub fn f() {\n    // SAFETY: none needed.\n    unsafe { g() }\n}\n",
        );
        for (path, text) in files {
            write(path, text);
        }
        dir
    }

    fn refusals(files: &[(&str, &str)]) -> Vec<UnsafePlacement> {
        run(tree(files).path()).unwrap()
    }

    #[test]
    fn unsafe_only_in_the_backend_passes() {
        assert_eq!(refusals(&[]), []);
    }

    #[test]
    fn unsafe_in_a_comment_or_a_string_passes() {
        let lib = "//! Policy; no unsafe here.\n\n#![forbid(unsafe_code)]\n\nconst S: &str = \"unsafe\";\nconst T: &str = \"a \\\" unsafe\"; // unsafe\n";
        assert_eq!(refusals(&[("crates/wmonad-comp/src/lib.rs", lib)]), []);
    }

    #[test]
    fn an_unsafe_block_in_wmonad_comp_is_refused() {
        let lib = "//! Policy.\n\n#![forbid(unsafe_code)]\n\nfn f() { unsafe { g() } }\n";
        let found = refusals(&[("crates/wmonad-comp/src/lib.rs", lib)]);
        assert_eq!(
            found,
            [UnsafePlacement::Unsafe {
                path: PathBuf::from("crates/wmonad-comp/src/lib.rs"),
                line: 5,
                krate: "wmonad-comp".to_owned()
            }]
        );
        assert_eq!(
            report(&found),
            "\nunsafe-placement: crates/wmonad-comp/src/lib.rs:5: `unsafe` in wmonad-comp, which forbids it.\n    Move the code behind a safe API in wmonad-backend, and ask the owner first. (docs/agents/rust.md, Crates)"
        );
    }

    #[test]
    fn unsafe_in_a_nested_module_is_refused() {
        let found = refusals(&[(
            "crates/wmonad-comp/src/a/b.rs",
            "fn f() { unsafe { g() } }\n",
        )]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].place(), "crates/wmonad-comp/src/a/b.rs:1");
    }

    #[test]
    fn a_crate_root_without_forbid_is_refused() {
        let found = refusals(&[("crates/wmonad-comp/src/lib.rs", "//! Policy.\n")]);
        assert_eq!(
            found,
            [UnsafePlacement::NoForbid {
                path: PathBuf::from("crates/wmonad-comp/src/lib.rs")
            }]
        );
        assert!(report(&found).contains(
            "crates/wmonad-comp/src/lib.rs: the crate root lacks #![forbid(unsafe_code)].\n    Add it at the top of the crate root. (docs/agents/rust.md, Crates)"
        ));
    }

    #[test]
    fn a_binary_root_without_forbid_is_refused() {
        let found = refusals(&[
            (
                "crates/wmonad-compositor/Cargo.toml",
                "[package]\nname = \"wmonad-compositor\"\n",
            ),
            ("crates/wmonad-compositor/src/main.rs", "fn main() {}\n"),
        ]);
        assert_eq!(
            found,
            [UnsafePlacement::NoForbid {
                path: PathBuf::from("crates/wmonad-compositor/src/main.rs")
            }]
        );
    }

    #[test]
    fn wmonad_comp_depending_on_the_backend_is_refused() {
        let manifest = "[package]\nname = \"wmonad-comp\"\n\n[dependencies]\nwmonad-backend = { path = \"../wmonad-backend\" }\n";
        let found = refusals(&[("crates/wmonad-comp/Cargo.toml", manifest)]);
        assert_eq!(
            found,
            [UnsafePlacement::CompDepends {
                name: "wmonad-backend".to_owned()
            }]
        );
        assert_eq!(
            report(&found),
            "\nunsafe-placement: crates/wmonad-comp/Cargo.toml: wmonad-comp depends on wmonad-backend.\n    Only the wmonad-compositor binary links the unsafe crate; pass what wmonad-comp needs in from there. (docs/agents/rust.md, Crates)"
        );
    }

    #[test]
    fn a_dev_dependency_on_the_backend_is_refused() {
        let manifest = "[package]\nname = \"wmonad-comp\"\n\n[dev-dependencies]\nwmonad-backend = { path = \"../wmonad-backend\" }\n";
        assert_eq!(
            refusals(&[("crates/wmonad-comp/Cargo.toml", manifest)]).len(),
            1
        );
    }

    #[test]
    fn a_target_dependency_on_the_backend_is_refused() {
        let manifest = "[package]\nname = \"wmonad-comp\"\n\n[target.'cfg(unix)'.build-dependencies]\nwmonad-backend = \"1\"\n";
        assert_eq!(
            refusals(&[("crates/wmonad-comp/Cargo.toml", manifest)]).len(),
            1
        );
    }

    #[test]
    fn unsafe_in_the_retired_spawn_crate_is_refused() {
        let found = refusals(&[
            (
                "crates/wmonad-spawn/Cargo.toml",
                "[package]\nname = \"wmonad-spawn\"\n",
            ),
            (
                "crates/wmonad-spawn/src/lib.rs",
                "//! Spawn.\n\nfn f() { unsafe { g() } }\n",
            ),
        ]);
        assert!(
            report(&found).contains("`unsafe` in wmonad-spawn"),
            "{found:?}"
        );
    }

    #[test]
    fn a_folder_without_a_manifest_is_no_crate() {
        assert_eq!(
            refusals(&[("crates/notes/src/lib.rs", "fn f() { unsafe {} }\n")]),
            []
        );
    }

    #[test]
    fn a_manifest_that_is_not_toml_is_an_error() {
        let dir = tree(&[("crates/wmonad-comp/Cargo.toml", "[package\n")]);
        assert!(matches!(
            run(dir.path()),
            Err(UnsafePlacementError::Toml { .. })
        ));
    }
}
