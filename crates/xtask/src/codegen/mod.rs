//! The codec generator: the protocol schema under `protocol/` in, Rust and
//! Haskell codecs out (ADR 0007, `docs/agents/protocol.md`).
//!
//! `just gen` runs [`run`]. It writes the Rust codecs for the real schema
//! into `wmonad-proto`, and those for a fixture schema, which uses every
//! construct the generator writes, into the crate's test-only module, so
//! the crate's tests compile and round-trip them.

pub(crate) mod rust;
pub(crate) mod schema;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

use crate::files;

/// The real schema, from the repository root.
const SCHEMA: &str = "protocol";
/// The fixture schema, from the repository root.
const FIXTURE: &str = "crates/wmonad-proto/fixture";

/// One schema and where its Rust codecs go.
struct Target {
    /// The schema folder, from the repository root.
    schema: &'static str,
    /// The folder of the generated Rust module, from the repository root.
    out: &'static str,
    /// The module's path inside `wmonad-proto`.
    module: &'static str,
    /// The visibility of its items.
    vis: &'static str,
}

const TARGETS: [Target; 2] = [
    Target {
        schema: SCHEMA,
        out: "crates/wmonad-proto/src/generated",
        module: "crate::generated",
        vis: "pub",
    },
    Target {
        schema: FIXTURE,
        out: "crates/wmonad-proto/src/fixture",
        module: "crate::fixture",
        vis: "pub(crate)",
    },
];

/// Why `gen` could not finish.
#[derive(Debug, Error)]
pub(crate) enum GenError {
    /// The schema could not be loaded, or breaks the generator's rules.
    #[error("{schema}: {source}")]
    Schema {
        /// The schema folder.
        schema: &'static str,
        /// What went wrong.
        source: schema::LoadError,
    },
    /// An output folder could not be read or written.
    #[error("could not write {path}: {source}")]
    Write {
        /// The file or folder.
        path: PathBuf,
        /// What failed.
        source: io::Error,
    },
    /// A folder listing failed.
    #[error(transparent)]
    Read(#[from] files::ReadError),
    /// rustfmt could not lay the Rust out.
    #[error("rustfmt failed on {path}: {reason}")]
    Format {
        /// The file.
        path: PathBuf,
        /// What rustfmt said, or why it could not run.
        reason: String,
    },
}

/// Generate every codec under the repository at `root`, running `rustfmt`
/// for the Rust. Files a target no longer generates are removed.
///
/// # Errors
///
/// Fails when a schema does not load, a file cannot be written, or rustfmt
/// fails.
pub(crate) fn run(root: &Path, rustfmt: &Path) -> Result<(), GenError> {
    let protocol = root.join(SCHEMA);
    for target in &TARGETS {
        let dir = root.join(target.schema);
        let includes: Vec<&Path> = if target.schema == SCHEMA {
            Vec::new()
        } else {
            vec![protocol.as_path()]
        };
        let loaded = schema::load(&dir, &includes).map_err(|source| GenError::Schema {
            schema: target.schema,
            source,
        })?;
        let out = root.join(target.out);
        let files = rust::emit(&loaded, target.module, target.vis, target.schema);
        write_folder(&out, &files, rustfmt)?;
    }
    Ok(())
}

/// Make `out` hold exactly `files`, each laid out by rustfmt.
fn write_folder(out: &Path, files: &[rust::File], rustfmt: &Path) -> Result<(), GenError> {
    let failed = |path: &Path| {
        let path = path.to_path_buf();
        move |source| GenError::Write { path, source }
    };
    fs::create_dir_all(out).map_err(failed(out))?;
    for entry in files::entries(out)? {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !files.iter().any(|f| f.name == name) {
            let path = entry.path();
            fs::remove_file(&path).map_err(failed(&path))?;
        }
    }
    for file in files {
        let path = out.join(&file.name);
        fs::write(&path, &file.text).map_err(failed(&path))?;
    }
    // rustfmt follows a module's `mod` lines, so every file exists first.
    for file in files {
        format(&out.join(&file.name), rustfmt)?;
    }
    Ok(())
}

/// Lay out one Rust file with rustfmt, for the workspace's edition.
fn format(path: &Path, rustfmt: &Path) -> Result<(), GenError> {
    let out = Command::new(rustfmt)
        .args(["--edition", "2024"])
        .arg(path)
        .output()
        .map_err(|e| GenError::Format {
            path: path.to_path_buf(),
            reason: e.to_string(),
        })?;
    if out.status.success() {
        Ok(())
    } else {
        Err(GenError::Format {
            path: path.to_path_buf(),
            reason: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::{executable, write_file};

    /// A repository with the real options file and fixture schema, a stale
    /// generated file, and a fake rustfmt that logs each file it is given.
    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for path in [
            "protocol/wmonad/options.proto",
            "crates/wmonad-proto/fixture/wmonad/sample/v1/sample.proto",
            "crates/wmonad-proto/fixture/wmonad/other/v1/other.proto",
        ] {
            write_file(
                &dir.path().join(path),
                &fs::read_to_string(here.join(path)).unwrap(),
            );
        }
        write_file(
            &dir.path()
                .join("crates/wmonad-proto/src/generated/stale.rs"),
            "",
        );
        let log = dir.path().join("rustfmt.log");
        executable(
            &dir.path().join("rustfmt"),
            &format!("#!/bin/sh\necho \"$*\" >> {}\n", log.display()),
        );
        dir
    }

    #[test]
    fn waits_gen_writes_each_target_and_removes_stale_files() {
        let dir = repo();
        run(dir.path(), &dir.path().join("rustfmt")).unwrap();
        let generated = dir.path().join("crates/wmonad-proto/src/generated");
        assert!(generated.join("mod.rs").is_file());
        assert!(!generated.join("stale.rs").exists());
        let fixture = dir.path().join("crates/wmonad-proto/src/fixture");
        for name in ["mod.rs", "other.rs", "sample.rs"] {
            assert!(fixture.join(name).is_file(), "{name}");
        }
        let log = fs::read_to_string(dir.path().join("rustfmt.log")).unwrap();
        assert_eq!(log.lines().count(), 4, "{log}");
        assert!(
            log.lines().all(|l| l.starts_with("--edition 2024 ")),
            "{log}"
        );
    }

    #[test]
    fn waits_a_rustfmt_failure_is_reported() {
        let dir = repo();
        executable(
            &dir.path().join("rustfmt"),
            "#!/bin/sh\necho bad >&2\nexit 1\n",
        );
        let err = run(dir.path(), &dir.path().join("rustfmt")).unwrap_err();
        assert!(
            matches!(&err, GenError::Format { reason, .. } if reason == "bad"),
            "{err:?}"
        );
    }

    #[test]
    fn waits_a_broken_schema_names_its_folder() {
        let dir = repo();
        write_file(
            &dir.path()
                .join("crates/wmonad-proto/fixture/wmonad/sample/v1/sample.proto"),
            "syntax = \"proto3\";\npackage wrong;\n",
        );
        let err = run(dir.path(), &dir.path().join("rustfmt")).unwrap_err();
        assert!(
            matches!(
                &err,
                GenError::Schema {
                    schema: FIXTURE,
                    ..
                }
            ),
            "{err:?}"
        );
    }
}
