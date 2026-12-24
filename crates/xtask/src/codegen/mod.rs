//! The codec generator: the protocol schema under `protocol/` in, Rust and
//! Haskell codecs out (ADR 0007, `docs/agents/protocol.md`).
//!
//! `just gen` runs [`run`]. It writes the codecs for the real schema into
//! `wmonad-proto` and the `wmonad:runtime` sublibrary, and those for a
//! fixture schema, which uses every construct the generator writes, into
//! the crate's test-only module and the Haskell test suite, so both sides'
//! tests compile and round-trip them.

pub(crate) mod check;
pub(crate) mod generators;
pub(crate) mod haskell;
pub(crate) mod lock;
pub(crate) mod names;
pub(crate) mod rust;
#[cfg(test)]
pub(crate) mod sample;
pub(crate) mod schema;
pub(crate) mod strategies;
pub(crate) mod vectors;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use check_engine::{Program, Runner};

use crate::files;

/// One generated file: its path under the output folder, and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct File {
    /// The file name, such as `windows.rs` or `Windows.hs`.
    pub(crate) name: String,
    /// Its text.
    pub(crate) text: String,
}

/// The real schema, from the repository root.
const SCHEMA: &str = "protocol";
/// The fixture schema, from the repository root.
const FIXTURE: &str = "crates/wmonad-proto/fixture";

/// One schema and where its codecs go.
struct Target {
    /// The schema folder, from the repository root.
    schema: &'static str,
    /// The folder of the generated Rust module, from the repository root.
    out: &'static str,
    /// The module's path inside `wmonad-proto`.
    module: &'static str,
    /// The visibility of its items.
    vis: &'static str,
    /// The folder of the generated Haskell modules, from the repository
    /// root.
    haskell_out: &'static str,
    /// Their module prefix. `WMonad.Protocol.Wire`, which they import, is
    /// its parent's `Wire`.
    haskell_prefix: &'static str,
    /// The name of its module of hedgehog generators in [`HASKELL_GEN_OUT`].
    haskell_gen: &'static str,
}

/// The test suite's folder of generated hedgehog generators, one module per
/// target, and its module prefix.
const HASKELL_GEN_OUT: &str = "haskell/wmonad/test/WMonad/Protocol/Gen";

/// The folders of the vectors' tables: a Rust module of `wmonad-proto`'s
/// tests, and a module of the Haskell test suite.
const RUST_VECTORS_OUT: &str = "crates/wmonad-proto/src/vectors";
const HASKELL_VECTORS_OUT: &str = "haskell/wmonad/test/WMonad/Protocol/Vector";
const HASKELL_GEN_PREFIX: &str = "WMonad.Protocol.Gen";

const TARGETS: [Target; 2] = [
    Target {
        schema: SCHEMA,
        out: "crates/wmonad-proto/src/generated",
        module: "crate::generated",
        vis: "pub",
        haskell_out: "haskell/wmonad/runtime/WMonad/Protocol/Generated",
        haskell_prefix: "WMonad.Protocol.Generated",
        haskell_gen: "Generated",
    },
    Target {
        schema: FIXTURE,
        out: "crates/wmonad-proto/src/fixture",
        module: "crate::fixture",
        vis: "pub(crate)",
        haskell_out: "haskell/wmonad/test/WMonad/Protocol/Fixture",
        haskell_prefix: "WMonad.Protocol.Fixture",
        haskell_gen: "Fixture",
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
    /// A message of the protocol holds itself, which its decoders cannot
    /// follow safely yet: they do not bound how deep they go (#408).
    #[error(
        "{messages} holds itself through a list or a map; the decoders do not bound how deep they follow it yet (#408)"
    )]
    SelfHolding {
        /// The messages, by family and name.
        messages: String,
    },
    /// The versions lock refused the schema or could not be updated.
    #[error(transparent)]
    Lock(#[from] lock::LockError),
    /// The shared test vectors could not be written or read.
    #[error(transparent)]
    Vectors(#[from] vectors::VectorError),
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
    /// A formatter could not lay a file out.
    #[error("{tool} failed on {path}: {reason}")]
    Format {
        /// The formatter: `rustfmt` or `fourmolu`.
        tool: &'static str,
        /// The file.
        path: PathBuf,
        /// What the formatter said, or why it could not run.
        reason: String,
    },
}

/// Generate every codec under the repository at `root`, laying the Rust out
/// with rustfmt and the Haskell with fourmolu. Files a target no longer
/// generates are removed.
///
/// # Errors
///
/// Fails when a schema does not load, a file cannot be written, or a
/// formatter fails.
pub(crate) fn run(root: &Path, runner: &dyn Runner) -> Result<(), GenError> {
    let protocol = root.join(SCHEMA);
    let fourmolu = Formatter {
        tool: "fourmolu",
        runner,
        root,
        // The language edition of `wmonad.cabal`, which fourmolu cannot
        // find for a module the cabal file does not list yet.
        args: &["--mode", "inplace", "--ghc-opt", "-XGHC2024"],
    };
    let mut gens = Vec::new();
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
        let holding = check::self_holding(&loaded);
        if target.schema == SCHEMA && !holding.is_empty() {
            return Err(GenError::SelfHolding {
                messages: holding
                    .iter()
                    .map(|n| format!("{}.{}", n.family, n.name))
                    .collect::<Vec<_>>()
                    .join(", "),
            });
        }
        if target.schema == SCHEMA {
            lock::update(root, &loaded)?;
            let (valid, invalid) = vectors::update(root, &loaded)?;
            let rustfmt = Formatter {
                tool: "rustfmt",
                runner,
                root,
                args: &["--edition", "2024"],
            };
            write_folder(
                &root.join(RUST_VECTORS_OUT),
                &[vectors::emit_rust(&valid, &invalid, &loaded)],
                &rustfmt,
            )?;
            write_folder(
                &root.join(HASKELL_VECTORS_OUT),
                &[vectors::emit_haskell(&valid, &invalid, &loaded)],
                &fourmolu,
            )?;
        }
        let rust_files = rust::emit(&loaded, target.module, target.vis, target.schema);
        let rustfmt = Formatter {
            tool: "rustfmt",
            runner,
            root,
            args: &["--edition", "2024"],
        };
        write_folder(&root.join(target.out), &rust_files, &rustfmt)?;
        let haskell_files = haskell::emit(&loaded, target.haskell_prefix, target.schema);
        write_folder(&root.join(target.haskell_out), &haskell_files, &fourmolu)?;
        gens.push(generators::emit(
            &loaded,
            HASKELL_GEN_PREFIX,
            target.haskell_gen,
            target.haskell_prefix,
            target.schema,
        ));
    }
    write_folder(&root.join(HASKELL_GEN_OUT), &gens, &fourmolu)?;
    Ok(())
}

/// A formatter, the runner that starts it and the arguments it takes
/// before the file.
struct Formatter<'a> {
    tool: &'static str,
    runner: &'a dyn Runner,
    root: &'a Path,
    args: &'a [&'a str],
}

/// Make `out` hold exactly `files`, each laid out by the formatter.
fn write_folder(out: &Path, files: &[File], formatter: &Formatter<'_>) -> Result<(), GenError> {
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
        format(&out.join(&file.name), formatter)?;
    }
    Ok(())
}

/// Lay out one file with the formatter.
fn format(path: &Path, formatter: &Formatter<'_>) -> Result<(), GenError> {
    let failed = |reason: String| GenError::Format {
        tool: formatter.tool,
        path: path.to_path_buf(),
        reason,
    };
    // The formatter runs in the root, so it gets a path that does not
    // depend on the folder it runs in.
    let absolute = std::path::absolute(path).map_err(|e| failed(e.to_string()))?;
    let program = Program::new(formatter.tool, formatter.root)
        .args(formatter.args)
        .args([absolute]);
    let ran = formatter
        .runner
        .run(&program)
        .map_err(|e| failed(e.to_string()))?;
    if ran.code == Some(0) {
        Ok(())
    } else {
        Err(failed(ran.stderr.trim().to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_all, assert_len, assert_matches, assert_that, hint};

    use check_engine::Ran;
    use check_engine_test_support::Scripted;

    use super::*;
    use crate::support::write_file;

    /// A repository with the real options file and fixture schema, and a
    /// stale generated file on each side.
    #[track_caller]
    fn repo() -> tempfile::TempDir {
        let dir = crate::support::tree(&[]);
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
        write_file(
            &dir.path()
                .join("haskell/wmonad/runtime/WMonad/Protocol/Generated/Stale.hs"),
            "",
        );
        dir
    }

    /// Formatters that accept every file.
    fn formatters() -> Scripted {
        Scripted::new().answering(|_| Ran {
            code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        })
    }

    fn gen_in(dir: &Path) -> Result<(), GenError> {
        run(dir, &formatters())
    }

    /// The arguments of each call of `tool`, joined by spaces as a shell
    /// would print them.
    fn calls_of(runner: &Scripted, tool: &str) -> Vec<String> {
        runner
            .calls()
            .iter()
            .filter(|call| call.name == tool)
            .map(|call| {
                let args: Vec<String> = call
                    .args
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect();
                args.join(" ")
            })
            .collect()
    }

    #[test]
    fn waits_gen_writes_each_target_and_removes_stale_files() {
        let dir = repo();
        let runner = formatters();
        run(dir.path(), &runner).unwrap();
        let generated = dir.path().join("crates/wmonad-proto/src/generated");
        assert_that!(
            "the generated root module",
            "a file that is there",
            &generated.join("mod.rs"),
            |path| path.is_file()
        );
        assert_that!(
            "the stale generated file",
            "a path that is not there",
            &generated.join("stale.rs"),
            |path| !path.exists()
        );
        let fixture = dir.path().join("crates/wmonad-proto/src/fixture");
        for name in [
            "arbitrary.rs",
            "mod.rs",
            "other.rs",
            "sample.rs",
            "version.rs",
        ] {
            assert_that!(
                "a generated file of the fixture",
                "a file that is there",
                &fixture.join(name),
                |path| path.is_file()
            );
        }
        assert_that!(
            "the stale generated module",
            "a path that is not there",
            &dir.path()
                .join("haskell/wmonad/runtime/WMonad/Protocol/Generated/Stale.hs"),
            |path| !path.exists()
        );
        let haskell = dir
            .path()
            .join("haskell/wmonad/test/WMonad/Protocol/Fixture");
        for name in ["Other.hs", "Sample.hs", "Version.hs"] {
            assert_that!(
                "a generated module of the fixture",
                "a file that is there",
                &haskell.join(name),
                |path| path.is_file()
            );
        }
        let rust_calls = calls_of(&runner, "rustfmt");
        let rust_lines: Vec<&str> = rust_calls.iter().map(String::as_str).collect();
        // The vectors' table is the ninth file.
        assert_len!("the lines of the rustfmt log", 9, &rust_lines);
        assert_that!(
            "the vectors' Rust table",
            "a file that is there",
            &dir.path().join("crates/wmonad-proto/src/vectors/mod.rs"),
            |path| path.is_file()
        );
        assert_all!(
            "the lines of the rustfmt log",
            "a line that starts with the 2024 edition",
            &rust_lines,
            |line| line.starts_with("--edition 2024 ")
        );
        let haskell_calls = calls_of(&runner, "fourmolu");
        let formatted: Vec<&str> = haskell_calls
            .iter()
            .map(|l| {
                l.strip_prefix("--mode inplace --ghc-opt -XGHC2024 ")
                    .unwrap_or(l)
            })
            .collect();
        // The real schema here has no family, so it gets only its version.
        let expected = [
            dir.path()
                .join("haskell/wmonad/test/WMonad/Protocol/Vector/Generated.hs"),
            dir.path()
                .join("haskell/wmonad/runtime/WMonad/Protocol/Generated/Version.hs"),
            haskell.join("Other.hs"),
            haskell.join("Sample.hs"),
            haskell.join("Version.hs"),
            dir.path()
                .join("haskell/wmonad/test/WMonad/Protocol/Gen/Generated.hs"),
            dir.path()
                .join("haskell/wmonad/test/WMonad/Protocol/Gen/Fixture.hs"),
        ];
        assert_eq!(
            formatted,
            expected
                .iter()
                .map(|p| p.to_string_lossy())
                .collect::<Vec<_>>(),
            "{haskell_calls:?}"
        );
    }

    #[test]
    fn waits_each_formatter_runs_from_the_root() {
        let dir = repo();
        let runner = formatters();
        run(dir.path(), &runner).unwrap();
        let dirs: Vec<PathBuf> = runner.calls().into_iter().map(|call| call.dir).collect();
        assert_len!("the formatter calls", 16, &dirs);
        assert_eq!(dirs, vec![dir.path().to_path_buf(); 16]);
    }

    #[test]
    fn waits_a_formatter_failure_is_reported_with_its_name() {
        for tool in ["rustfmt", "fourmolu"] {
            let dir = repo();
            let failing = Scripted::new().answering(move |program| Ran {
                code: Some(i32::from(program.name == tool)),
                stdout: String::new(),
                stderr: "bad\n".to_owned(),
            });
            assert_matches!(
                hint: hint!("the run with a failing").with(tool),
                run(dir.path(), &failing),
                Err(GenError::Format { tool: t, reason, .. }) if t == tool && reason == "bad"
            );
        }
    }

    #[test]
    fn waits_gen_locks_the_protocols_version_and_stops_on_a_stale_line() {
        let dir = repo();
        gen_in(dir.path()).unwrap();
        let lock = fs::read_to_string(dir.path().join(lock::LOCK)).unwrap();
        assert_eq!(
            lock::entries(&lock)
                .unwrap()
                .iter()
                .map(|e| e.version.as_str())
                .collect::<Vec<_>>(),
            ["1.0"]
        );
        // The fixture is no protocol, so it has no lock.
        assert_that!(
            "the lock of the fixture",
            "a path that is not there",
            &dir.path().join("crates/wmonad-proto/fixture/versions.lock"),
            |path| !path.exists()
        );
        write_file(
            &dir.path().join(lock::LOCK),
            "1.0 fnv1a64-c1:0000000000000000\n",
        );
        assert_matches!(
            "the run with a lock line of another fingerprint",
            gen_in(dir.path()),
            Err(GenError::Lock(lock::LockError::Stale { .. }))
        );
    }

    #[test]
    fn waits_a_message_of_the_protocol_that_holds_itself_is_refused() {
        let dir = repo();
        let family = |body: &str| {
            format!(
                "syntax = \"proto3\";\npackage wmonad.windows.v1;\nimport \"wmonad/options.proto\";\n// A node.\nmessage Node {{\n  option (wmonad.message_since) = 0;\n  // Below it.\n  {body}\n}}\n"
            )
        };
        let path = dir.path().join("protocol/wmonad/windows/v1/windows.proto");
        write_file(
            &path,
            &family("repeated Node below = 1 [(wmonad.since) = 0];"),
        );
        assert_matches!(
            "the run with a protocol message that holds itself",
            gen_in(dir.path()),
            Err(GenError::SelfHolding { messages }) if messages == "windows.Node"
        );
        // Positive control: the fixture's `Tree` holds itself and is
        // generated, and a protocol message that holds a list of numbers is.
        write_file(
            &path,
            &family("repeated uint32 below = 1 [(wmonad.since) = 0];"),
        );
        gen_in(dir.path()).unwrap();
    }

    #[test]
    fn waits_a_broken_schema_names_its_folder() {
        let dir = repo();
        write_file(
            &dir.path()
                .join("crates/wmonad-proto/fixture/wmonad/sample/v1/sample.proto"),
            "syntax = \"proto3\";\npackage wrong;\n",
        );
        assert_matches!(
            "the run with a broken fixture schema",
            gen_in(dir.path()),
            Err(GenError::Schema {
                schema: FIXTURE,
                ..
            })
        );
    }

    #[test]
    fn a_formatter_gets_a_path_that_does_not_depend_on_its_folder() {
        let runner = formatters();
        let formatter = Formatter {
            tool: "rustfmt",
            runner: &runner,
            root: Path::new("sub"),
            args: &[],
        };
        format(Path::new("sub/out/a.rs"), &formatter).unwrap();
        let call = runner.calls().remove(0);
        assert_eq!(
            call.args,
            [std::path::absolute("sub/out/a.rs")
                .unwrap()
                .into_os_string()]
        );
    }
}
