//! The `check` command, built from the registry.
//!
//! `check` runs every Files and Tree check, and the Branch checks too with
//! `--base`. `check --branch-only --base REF` runs only the Branch checks.
//! `check NAME` runs one: each check is a mode of `check`, with its
//! description as its help and its own options. A Files mode takes files,
//! and a Message mode takes the message file. `check --write-hooks` writes
//! the hooks file.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clap::error::ErrorKind;
use clap::{Arg, ArgAction, ArgMatches, Command, FromArgMatches, value_parser};

use crate::console;
use crate::hooks;
use crate::refusal::{CouldNotRun, Refusal};
use crate::registry::{Entry, Given, Input, Kind, Options, Registry, Rules, Selection};
use crate::report::{Checked, Outcome, Report, USAGE};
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
const BASE: &str = "base";
const BRANCH_ONLY: &str = "branch-only";
const FILES: &str = "files";
const MESSAGE: &str = "message";

/// The mode of `check` that runs `entry`.
fn mode(entry: &Entry) -> Command {
    let mode = Command::new(entry.name).about(entry.description);
    let mode = match entry.kind {
        Kind::Files { .. } => mode.arg(
            Arg::new(FILES)
                .num_args(0..)
                .value_parser(value_parser!(PathBuf))
                .help(
                    "The files to check, as paths from the root; with none, every file git lists. Either way only the files in the check's scope.",
                ),
        ),
        Kind::Message { .. } => mode.arg(
            Arg::new(MESSAGE)
                .required(true)
                .value_parser(value_parser!(PathBuf))
                .help("The file git wrote the commit message to"),
        ),
        Kind::Tree { .. } | Kind::Branch { .. } => mode,
    };
    entry.options.iter().fold(mode, |mode, option| {
        mode.arg(
            Arg::new(option.name)
                .long(option.name)
                .value_name(option.value)
                .value_parser(value_parser!(OsString))
                .help(option.help),
        )
    })
}

/// The `check` command, with one mode for each of `entries`.
#[must_use]
pub fn command(entries: &[Entry]) -> Command {
    Command::new(NAME)
        .about("Run the repository's checks: all of them, or the one named")
        .arg(
            Arg::new(WRITE_HOOKS)
                .long(WRITE_HOOKS)
                .action(ArgAction::SetTrue)
                .exclusive(true)
                .help("Write the hooks file from the registry, and check nothing"),
        )
        .arg(
            Arg::new(BASE)
                .long(BASE)
                .global(true)
                .value_name("REF")
                .help("The branch this one merges into, such as origin/master: it runs the Branch checks, and lets a Tree check skip work when nothing it reads changed"),
        )
        .arg(
            Arg::new(BRANCH_ONLY)
                .long(BRANCH_ONLY)
                .action(ArgAction::SetTrue)
                .help("Run only the Branch checks, against --base. The Files and Tree checks do not run."),
        )
        .disable_help_subcommand(true)
        .subcommands(entries.iter().map(mode))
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
            ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => 0,
            _ => USAGE,
        }
    })
}

/// The typed command line `T` that `matches` holds.
///
/// It serves a tool's commands other than `check`. Matches that do not fit
/// `T` are shown as [`parse`] shows a command line it cannot parse, and end
/// the program with [`USAGE`]: the error holds that code.
///
/// # Errors
///
/// Fails with [`USAGE`] when `matches` does not fit `T`.
pub fn typed<T: FromArgMatches>(matches: &ArgMatches) -> Result<T, u8> {
    T::from_arg_matches(matches).map_err(|err| {
        console::command_line(&err);
        USAGE
    })
}

/// Run `check` as `matches` asks, at `root`, show the report and return
/// the exit code.
#[must_use]
pub fn run(config: &Config<'_>, root: &Path, matches: &ArgMatches) -> u8 {
    if matches.get_flag(WRITE_HOOKS) {
        if matches.subcommand().is_some() {
            console::report(&format!(
                "{NAME}: --write-hooks writes the hooks file and runs no check. Leave out the check's name.\n"
            ));
            return USAGE;
        }
        return match hooks::write(root, config.hooks_file, config.entries) {
            Ok(()) => 0,
            Err(err) => {
                console::report(&format!("{NAME}: {err}\n"));
                2
            }
        };
    }
    if matches.get_flag(BRANCH_ONLY) && matches.subcommand().is_some() {
        console::report(&format!(
            "{NAME}: --branch-only runs every Branch check. Leave out the check's name.\n"
        ));
        return USAGE;
    }
    let Some((name, mode)) = matches.subcommand() else {
        let base = matches.get_one::<String>(BASE).map(String::as_str);
        let selection = if matches.get_flag(BRANCH_ONLY) {
            Selection::BranchOnly { base }
        } else {
            Selection::All { base }
        };
        return run_checks(config.entries, root, selection, &Options::default());
    };
    // Each kind of mode defines only its own arguments.
    let files: Vec<PathBuf> = mode
        .try_get_many::<PathBuf>(FILES)
        .ok()
        .flatten()
        .map_or_else(Vec::new, |files| files.cloned().collect());
    let declared = config
        .entries
        .iter()
        .find(|entry| entry.name == name)
        .map_or(&[][..], |entry| entry.options);
    let options = declared.iter().fold(Options::default(), |options, option| {
        match mode.get_one::<OsString>(option.name) {
            Some(value) => options.with(option.name, value.clone()),
            None => options,
        }
    });
    let given = Given {
        files: &files,
        base: mode.get_one::<String>(BASE).map(String::as_str),
        message: mode
            .try_get_one::<PathBuf>(MESSAGE)
            .ok()
            .flatten()
            .map(PathBuf::as_path),
    };
    run_checks(
        config.entries,
        root,
        Selection::One { name, given },
        &options,
    )
}

/// Show the outcome of a task that is no check of the registry, such as a
/// code generator, as one report, and return its exit code.
///
/// The code is 0, 1 when it refused something, or 2 when it could not run.
/// `rules` names where its rule is written, after any refusal.
#[must_use]
pub fn finish(name: &'static str, rules: Rules, result: Result<Vec<Refusal>, CouldNotRun>) -> u8 {
    let report = Report::new(vec![Checked {
        name,
        rules,
        outcome: Outcome::of(result),
    }]);
    console::report(&report.render());
    report.exit_code()
}

/// Run the checks `selection` picks, with `options`, at `root`, show the
/// report and return the exit code. A name that is no check's, or a check
/// without what it needs, runs nothing and returns 2.
#[must_use]
fn run_checks(entries: &[Entry], root: &Path, selection: Selection<'_>, options: &Options) -> u8 {
    let registry = match Registry::new(entries) {
        Ok(registry) => registry,
        Err(err) => {
            console::report(&format!("{NAME}: {err}\n"));
            return 2;
        }
    };
    let input = Input {
        root,
        runner: &System,
        options,
    };
    match registry.run(&input, selection) {
        Ok(report) => {
            console::report(&report.render());
            report.exit_code()
        }
        Err(err) => {
            console::report(&format!("{NAME}: {err}\n"));
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_err, assert_ok};

    use super::*;
    use crate::testing::{entry, nothing, takes, tree};

    const ENTRIES: [Entry; 2] = [
        entry("one", "the first check", takes("."), nothing),
        entry("two", "the second check", takes("."), nothing),
    ];

    fn config() -> Config<'static> {
        Config {
            entries: &ENTRIES,
            hooks_file: Path::new("nix/checks.json"),
        }
    }

    fn matches(args: &[&str]) -> Result<ArgMatches, u8> {
        matches_of(&ENTRIES, args)
    }

    /// The matches of `check` with `args`, for a command of `entries`.
    fn matches_of(entries: &[Entry], args: &[&str]) -> Result<ArgMatches, u8> {
        parse(
            command(entries),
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
    fn the_base_comes_before_or_after_a_mode() {
        let alone = assert_ok!("the matches", matches(&["--base", "HEAD^1"]));
        assert_eq!(
            alone.get_one::<String>(BASE).map(String::as_str),
            Some("HEAD^1")
        );
        // The mode sees the base wherever it was given.
        for args in [["--base", "HEAD^1", "one"], ["one", "--base", "HEAD^1"]] {
            let found = assert_ok!("the matches", matches(&args));
            let (_, mode) = found.subcommand().unwrap();
            assert_eq!(
                mode.get_one::<String>(BASE).map(String::as_str),
                Some("HEAD^1"),
                "{args:?}"
            );
        }
    }

    #[test]
    fn branch_only_comes_before_or_after_the_base() {
        for args in [
            &["--branch-only", "--base=HEAD^1"][..],
            &["--base", "HEAD^1", "--branch-only"][..],
        ] {
            let found = assert_ok!("the matches", matches(&args));
            assert_eq!(found.subcommand_name(), None, "{args:?}");
            assert!(found.get_flag(BRANCH_ONLY), "{args:?}");
            assert_eq!(
                found.get_one::<String>(BASE).map(String::as_str),
                Some("HEAD^1"),
                "{args:?}"
            );
        }
        let found = assert_ok!("the matches without --branch-only", matches(&[]));
        assert!(!found.get_flag(BRANCH_ONLY));
    }

    #[test]
    fn branch_only_belongs_to_no_mode() {
        assert_eq!(
            assert_err!(
                "a mode with --branch-only",
                matches(&["one", "--branch-only"])
            ),
            USAGE
        );
        // --write-hooks takes no other option of `check`.
        assert_eq!(
            assert_err!(
                "--write-hooks with --branch-only",
                matches(&["--write-hooks", "--branch-only"])
            ),
            USAGE
        );
        let found = assert_ok!(
            "the matches with --branch-only and a mode",
            matches(&["--branch-only", "one"])
        );
        assert_eq!(run(&config(), Path::new("/nonexistent"), &found), USAGE);
    }

    #[test]
    fn branch_only_without_a_base_ends_with_2() {
        let found = assert_ok!("the matches", matches(&["--branch-only"]));
        assert_eq!(run(&config(), Path::new("/nonexistent"), &found), 2);
        // Positive control: with a base, a run over no Branch checks
        // passes without listing the root.
        let with_base = assert_ok!(
            "the matches with a base",
            matches(&["--branch-only", "--base", "HEAD^1"])
        );
        assert_eq!(run(&config(), Path::new("/nonexistent"), &with_base), 0);
    }

    #[test]
    fn a_mode_takes_its_own_options_and_no_others() {
        const REPORTS: crate::registry::Opt = crate::registry::Opt {
            name: "reports",
            value: "DIR",
            help: "the reports",
        };
        let mut tree = crate::testing::with_kind(
            "tree",
            "a tree check",
            Kind::Tree {
                hook: crate::registry::Hook::Out("slow"),
                check: crate::testing::no_tree,
            },
        );
        tree.options = &[REPORTS];
        let entries = [ENTRIES[0], tree];
        let parse_args = |args: &[&str]| matches_of(&entries, args);
        let found = assert_ok!("the matches", parse_args(&["tree", "--reports", "/r"]));
        let (_, mode) = found.subcommand().unwrap();
        assert_eq!(
            mode.get_one::<OsString>("reports"),
            Some(&OsString::from("/r"))
        );
        assert_eq!(
            assert_err!(
                "another mode with the option",
                parse_args(&["one", "--reports", "/r"])
            ),
            USAGE
        );
    }

    #[test]
    fn a_message_mode_needs_its_file() {
        let entries = [crate::testing::with_kind(
            "msg",
            "a message check",
            Kind::Message {
                check: crate::testing::no_message,
            },
        )];
        let parse_args = |args: &[&str]| matches_of(&entries, args);
        assert_eq!(
            assert_err!("a message mode with no file", parse_args(&["msg"])),
            USAGE
        );
        let found = assert_ok!("the matches", parse_args(&["msg", "m.txt"]));
        let (_, mode) = found.subcommand().unwrap();
        assert_eq!(
            mode.get_one::<PathBuf>(MESSAGE),
            Some(&PathBuf::from("m.txt"))
        );
    }

    #[test]
    fn no_mode_runs_them_all() {
        let found = assert_ok!("the matches of no mode", matches(&[]));
        assert_eq!(
            (found.subcommand_name(), found.get_flag(WRITE_HOOKS)),
            (None, false)
        );
    }

    #[test]
    fn a_command_line_that_cannot_be_parsed_ends_with_64() {
        assert_eq!(assert_err!("an unknown mode", matches(&["three"])), USAGE);
        assert_eq!(
            assert_err!("an unknown option", matches(&["--nope"])),
            USAGE
        );
    }

    #[test]
    fn a_missing_subcommand_is_a_command_line_that_cannot_be_parsed() {
        let tasks = Command::new("tool")
            .subcommand_required(true)
            .arg_required_else_help(true)
            .subcommand(command(&ENTRIES));
        assert_eq!(
            assert_err!("the matches of no task", parse(tasks, ["tool"])),
            USAGE
        );
    }

    /// A typed command line with one required option, `--name`.
    #[derive(Debug, PartialEq, Eq)]
    struct Named(String);

    impl FromArgMatches for Named {
        fn from_arg_matches(matches: &ArgMatches) -> Result<Self, clap::Error> {
            matches
                .get_one::<String>("name")
                .cloned()
                .map(Self)
                .ok_or_else(|| clap::Error::new(ErrorKind::MissingRequiredArgument))
        }

        fn update_from_arg_matches(&mut self, matches: &ArgMatches) -> Result<(), clap::Error> {
            *self = Self::from_arg_matches(matches)?;
            Ok(())
        }
    }

    #[test]
    fn typed_gives_the_command_line_that_fits() {
        let tool = Command::new("tool").arg(Arg::new("name").long("name"));
        let matches = assert_ok!(
            "the matches with a name",
            parse(tool, ["tool", "--name", "x"])
        );
        assert_eq!(
            assert_ok!("the named command line", typed::<Named>(&matches)),
            Named("x".to_owned())
        );
    }

    #[test]
    fn typed_ends_with_64_when_the_matches_do_not_fit() {
        let tool = Command::new("tool").arg(Arg::new("name").long("name"));
        let matches = assert_ok!("the matches with no name", parse(tool, ["tool"]));
        assert_eq!(
            assert_err!("a command line with no name", typed::<Named>(&matches)),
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
        let found = assert_ok!("the matches", matches(&["--write-hooks"]));
        assert_eq!(run(&config(), dir.path(), &found), 0);
        let written = std::fs::read_to_string(dir.path().join("nix/checks.json")).unwrap();
        assert_eq!(written, hooks::render(&ENTRIES));
    }

    #[test]
    fn write_hooks_with_a_check_ends_with_64_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let found = assert_ok!("the matches", matches(&["--write-hooks", "one"]));
        assert_eq!(run(&config(), dir.path(), &found), USAGE);
        assert_eq!([dir.path().join("nix").exists()], [false], "no hooks file");
        assert_eq!(
            assert_err!(
                "write-hooks with a base",
                matches(&["--write-hooks", "--base", "x"])
            ),
            USAGE
        );
    }

    #[test]
    fn a_hooks_file_that_cannot_be_written_ends_with_2() {
        let dir = tree(&[("nix", "a file")]);
        let found = assert_ok!("the matches", matches(&["--write-hooks"]));
        assert_eq!(run(&config(), dir.path(), &found), 2);
    }

    #[test]
    fn a_name_that_is_no_check_s_ends_with_2() {
        let one = |name, files| {
            let given = Given {
                files,
                ..Given::default()
            };
            run_checks(
                &ENTRIES,
                Path::new("."),
                Selection::One { name, given },
                &Options::new(),
            )
        };
        assert_eq!(one("three", &[]), 2);
        // Positive control: a check's own name runs it.
        assert_eq!(one("one", &[PathBuf::from("a.md")]), 0);
    }

    #[test]
    fn a_registry_that_cannot_run_ends_with_2() {
        let twice = [ENTRIES[0], ENTRIES[0]];
        assert_eq!(
            run_checks(
                &twice,
                Path::new("."),
                Selection::All { base: None },
                &Options::new()
            ),
            2
        );
    }

    #[test]
    fn a_mode_given_files_runs_on_them() {
        // No git under this root: given files need none.
        let found = assert_ok!("the matches", matches(&["one", "a.md"]));
        assert_eq!(run(&config(), Path::new("/nonexistent"), &found), 0);
        // With no files the mode lists them, and fails there.
        let listed = assert_ok!("the matches", matches(&["one"]));
        assert_eq!(run(&config(), Path::new("/nonexistent"), &listed), 2);
    }

    #[test]
    fn finish_gives_a_task_s_exit_code() {
        let rules = crate::testing::RULES;
        let refused = vec![Refusal::new(crate::refusal::Place::Nowhere, "bad.", "Fix.")];
        assert_eq!(finish("task", rules, Ok(Vec::new())), 0);
        assert_eq!(finish("task", rules, Ok(refused)), 1);
        let broken = CouldNotRun::from(std::io::Error::other("no tool"));
        assert_eq!(finish("task", rules, Err(broken)), 2);
    }
}
