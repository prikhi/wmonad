//! The `check` command, built from the registry.
//!
//! `check` runs every check. `check NAME [FILES]` runs one: each check is a
//! mode of `check`, with its description as its help. `check
//! --write-hooks` writes the hooks file.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clap::error::ErrorKind;
use clap::{Arg, ArgAction, ArgMatches, Command, value_parser};

use crate::console;
use crate::hooks;
use crate::registry::{Entry, Input, Registry, Selection};
use crate::report::USAGE;
use crate::runner::System;

/// What a repository gives the `check` command.
#[derive(Debug, Clone, Copy)]
pub struct Config<'a> {
    /// The checks.
    pub entries: &'a [Entry],
    /// Where `--write-hooks` writes the hooks file, from the root.
    pub hooks_file: &'a Path,
}

/// The name of the command.
pub const NAME: &str = "check";

const WRITE_HOOKS: &str = "write-hooks";
const FILES: &str = "files";

/// The `check` command, with one mode for each of `entries`.
#[must_use]
pub fn command(entries: &[Entry]) -> Command {
    let modes = entries.iter().map(|entry| {
        Command::new(entry.name).about(entry.description).arg(
            Arg::new(FILES)
                .num_args(0..)
                .value_parser(value_parser!(PathBuf))
                .help(
                    "The files to check, as paths from the root; with none, every file git lists. Either way only the files in the check's scope.",
                ),
        )
    });
    Command::new(NAME)
        .about("Run the repository's checks: all of them, or the one named")
        .arg(
            Arg::new(WRITE_HOOKS)
                .long(WRITE_HOOKS)
                .action(ArgAction::SetTrue)
                .help("Write the hooks file from the registry, and check nothing"),
        )
        .args_conflicts_with_subcommands(true)
        .disable_help_subcommand(true)
        .subcommands(modes)
}

/// The matches of `args` for `command`. Help and the version are shown and
/// end the program with 0, and a command line that cannot be parsed is
/// shown and ends it with [`USAGE`]: the error holds that code.
///
/// # Errors
///
/// Fails with the exit code when the program should end now.
pub fn parse<I, A>(command: Command, args: I) -> Result<ArgMatches, u8>
where
    I: IntoIterator<Item = A>,
    A: Into<OsString> + Clone,
{
    command.try_get_matches_from(args).map_err(|err| {
        console::command_line(&err);
        match err.kind() {
            ErrorKind::DisplayHelp
            | ErrorKind::DisplayVersion
            | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => 0,
            _ => USAGE,
        }
    })
}

/// Run `check` as `matches` asks, at `root`, show the report and return
/// the exit code.
#[must_use]
pub fn run(config: &Config<'_>, root: &Path, matches: &ArgMatches) -> u8 {
    if matches.get_flag(WRITE_HOOKS) {
        return match hooks::write(root, config.hooks_file, config.entries) {
            Ok(()) => 0,
            Err(err) => {
                console::report(&format!("{NAME}: {err}\n"));
                2
            }
        };
    }
    let (name, files) = match matches.subcommand() {
        Some((name, mode)) => (
            Some(name),
            mode.get_many::<PathBuf>(FILES)
                .map_or_else(Vec::new, |files| files.cloned().collect()),
        ),
        None => (None, Vec::new()),
    };
    run_checks(config.entries, root, name, &files)
}

/// Run the check named `name` over `files` (paths from `root`), or every
/// check when `name` is `None`, show the report and return the exit code.
/// A name that is no check's runs nothing.
#[must_use]
pub fn run_checks(entries: &[Entry], root: &Path, name: Option<&str>, files: &[PathBuf]) -> u8 {
    let registry = match Registry::new(entries) {
        Ok(registry) => registry,
        Err(err) => {
            console::report(&format!("{NAME}: {err}\n"));
            return 2;
        }
    };
    let selection = name.map_or(Selection::All, |name| Selection::One { name, files });
    let input = Input {
        root,
        runner: &System,
    };
    let report = registry.run(&input, selection);
    console::report(&report.render());
    report.exit_code()
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_err, assert_ok};

    use super::*;
    use crate::refusal::{CouldNotRun, Refusal};
    use crate::registry::{Kind, Rules, Scope};

    #[expect(
        clippy::unnecessary_wraps,
        reason = "it has the signature of a Files check"
    )]
    fn nothing(_: &Input<'_>, _: &[PathBuf]) -> Result<Vec<Refusal>, CouldNotRun> {
        Ok(Vec::new())
    }

    const ENTRIES: [Entry; 2] = [
        Entry {
            name: "one",
            description: "the first check",
            rules: Rules {
                file: "r.md",
                section: None,
            },
            kind: Kind::Files {
                scope: Scope {
                    takes: ".",
                    leaves_out: None,
                },
                check: nothing,
            },
        },
        Entry {
            name: "two",
            description: "the second check",
            rules: Rules {
                file: "r.md",
                section: None,
            },
            kind: Kind::Files {
                scope: Scope {
                    takes: ".",
                    leaves_out: None,
                },
                check: nothing,
            },
        },
    ];

    fn matches(args: &[&str]) -> Result<ArgMatches, u8> {
        parse(
            command(&ENTRIES),
            std::iter::once("check").chain(args.iter().copied()),
        )
    }

    #[test]
    fn each_entry_is_a_mode_that_takes_files() {
        let found = assert_ok!("the matches of a mode", matches(&["two", "a.md", "b/c.md"]));
        let (name, mode) = found.subcommand().unwrap();
        assert_eq!(name, "two");
        let files: Vec<&PathBuf> = mode.get_many(FILES).unwrap().collect();
        assert_eq!(files, [&PathBuf::from("a.md"), &PathBuf::from("b/c.md")]);
    }

    #[test]
    fn no_mode_runs_them_all() {
        let found = assert_ok!("the matches of no mode", matches(&[]));
        assert_eq!(found.subcommand_name(), None);
        assert!(!found.get_flag(WRITE_HOOKS));
    }

    #[test]
    fn a_command_line_that_cannot_be_parsed_ends_with_64() {
        assert_eq!(assert_err!("an unknown mode", matches(&["three"])), USAGE);
        assert_eq!(
            assert_err!("an unknown option", matches(&["--nope"])),
            USAGE
        );
        // The hooks are written alone, never with a check.
        assert_eq!(
            assert_err!(
                "write-hooks with a mode",
                matches(&["--write-hooks", "one"])
            ),
            USAGE
        );
    }

    #[test]
    fn help_ends_with_0() {
        assert_eq!(assert_err!("the help", matches(&["--help"])), 0);
        assert_eq!(assert_err!("a mode's help", matches(&["one", "--help"])), 0);
    }

    #[test]
    fn the_help_lists_each_mode_with_its_description() {
        let help = command(&ENTRIES).render_help().to_string();
        test_assert::assert_contains!("the help", "one  the first check", &help);
        test_assert::assert_contains!("the help", "two  the second check", &help);
    }

    #[test]
    fn write_hooks_writes_the_file_and_runs_no_check() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            entries: &ENTRIES,
            hooks_file: Path::new("nix/checks.json"),
        };
        let found = assert_ok!("the matches", matches(&["--write-hooks"]));
        assert_eq!(run(&config, dir.path(), &found), 0);
        let written = std::fs::read_to_string(dir.path().join("nix/checks.json")).unwrap();
        assert_eq!(written, hooks::render(&ENTRIES));
    }

    #[test]
    fn a_hooks_file_that_cannot_be_written_ends_with_2() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nix"), "a file").unwrap();
        let config = Config {
            entries: &ENTRIES,
            hooks_file: Path::new("nix/checks.json"),
        };
        let found = assert_ok!("the matches", matches(&["--write-hooks"]));
        assert_eq!(run(&config, dir.path(), &found), 2);
    }

    #[test]
    fn a_registry_that_cannot_run_ends_with_2() {
        let twice = [ENTRIES[0], ENTRIES[0]];
        assert_eq!(run_checks(&twice, Path::new("."), None, &[]), 2);
    }

    #[test]
    fn a_mode_given_files_runs_on_them() {
        let config = Config {
            entries: &ENTRIES,
            hooks_file: Path::new("nix/checks.json"),
        };
        // No git under this root: given files need none.
        let found = assert_ok!("the matches", matches(&["one", "a.md"]));
        assert_eq!(run(&config, Path::new("/nonexistent"), &found), 0);
        // With no files the mode lists them, and fails there.
        let listed = assert_ok!("the matches", matches(&["one"]));
        assert_eq!(run(&config, Path::new("/nonexistent"), &listed), 2);
    }
}
