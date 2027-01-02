//! The `wmonad-compositor` binary. It wires the other crates together and
//! holds no logic of its own. It is the only crate that links
//! `wmonad-backend`, the one crate that may hold `unsafe` code.

#![forbid(unsafe_code)]

mod console;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::builder::NonEmptyStringValueParser;
use clap::error::ErrorKind;
use clap::{ArgGroup, Args, CommandFactory as _, Parser, Subcommand};
use jiff::SignedDuration;
use tracing::error;
use wmonad_comp::Wiring;
use wmonad_comp::clock::{Clock, SystemClock};
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{Change, LogEnv, LogTo, Note, Query, parse_since, show_log, start_logging};
use wmonad_comp::wm::supervisor::WmCommand;

/// How the compositor runs, from its command line.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum Backend {
    /// In a window on the host session.
    Nested,
    /// With this many virtual outputs and no screen.
    Headless(u32),
}

/// The command line: the backend, the front door that rebuilds the
/// config on mod+q, if any, and the WM to supervise, if any.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
struct Run {
    backend: Backend,
    build: Option<PathBuf>,
    build_failed: Option<String>,
    wm: Option<WmCommand>,
}

/// What the command line asks for.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum Command {
    /// Run a session.
    Run(Run),
    /// Print the versions and exit.
    Version,
    /// Show the log, for `wmonad log`.
    Log(Query),
}

/// The wmonad compositor. Users start a session with wmonad, which runs
/// it with these flags.
#[derive(Parser)]
#[command(
    name = "wmonad-compositor",
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true,
    disable_help_subcommand = true,
    max_term_width = 100,
    group = ArgGroup::new("mode").required(true).args(["nested", "headless", "version"]),
)]
struct Cli {
    #[command(subcommand)]
    log: Option<Sub>,
    /// Run in a window on the host session
    #[arg(long)]
    nested: bool,
    /// Run with N virtual outputs and no screen
    #[arg(long, value_name = "N", allow_negative_numbers = true)]
    headless: Option<u32>,
    /// Print the compositor's version and the protocol version it speaks
    #[arg(long, exclusive = true)]
    version: bool,
    /// The front door whose build --json mod+q runs to rebuild the config
    #[arg(long, value_name = "PROGRAM", value_parser = NonEmptyStringValueParser::new())]
    build: Option<String>,
    /// The failed build's result, as JSON, when the build at the
    /// session's start failed and the last WM that built starts
    #[arg(long, value_name = "JSON", value_parser = NonEmptyStringValueParser::new())]
    build_failed: Option<String>,
    /// The WM to start and supervise; every word after it is the WM's
    #[arg(
        long,
        value_name = "PROGRAM",
        num_args = 1..,
        allow_hyphen_values = true,
        trailing_var_arg = true
    )]
    wm: Option<Vec<OsString>>,
}

/// The one subcommand.
#[derive(Subcommand)]
#[expect(
    clippy::doc_markdown,
    reason = "the doc comment is the help text clap prints, where backticks would show"
)]
enum Sub {
    /// Show the running session's log, as the compositor's stderr shows it
    ///
    /// With no session running, show the last session's,
    /// $XDG_STATE_HOME/wmonad/logs/latest.jsonl.
    // `wmonad log` runs this command, so its usage names that one.
    #[command(override_usage = "wmonad log [OPTIONS]", args_override_self = true)]
    Log(LogFlags),
}

/// The flags of `wmonad log`. A flag given twice keeps its last value.
#[derive(Args)]
struct LogFlags {
    /// Then show each new record; wait for a session when none runs, and
    /// for the next when one ends, until stopped
    #[arg(long)]
    follow: bool,
    /// Only the records these directives let through, such as
    /// wm.layout=trace; while following, the session also makes the new
    /// ones, and its file and other readers keep what they did
    #[arg(long, value_name = "DIRECTIVES", allow_hyphen_values = true)]
    filter: Option<Change>,
    /// Print each record as the JSON line the file holds
    #[arg(long)]
    json: bool,
    /// Only the newest N records so far
    #[arg(long, value_name = "N", allow_negative_numbers = true)]
    last: Option<usize>,
    /// Only records written in the last SPAN, such as 5m, 1h30m or 2d
    #[arg(long, value_name = "SPAN", value_parser = parse_since, allow_hyphen_values = true)]
    since: Option<SignedDuration>,
    /// Only the records of manage cycle N, the ev= of a line, from both
    /// the compositor and the WM
    #[arg(long, value_name = "N", allow_negative_numbers = true)]
    event: Option<u64>,
    /// Every record from cycle N's first one on, whatever its cycle
    #[arg(long, value_name = "N", allow_negative_numbers = true)]
    since_event: Option<u64>,
    /// Only the records about window N, the win= of a line
    #[arg(long, value_name = "N", allow_negative_numbers = true)]
    window: Option<u64>,
}

impl LogFlags {
    fn into_query(self) -> Query {
        Query {
            json: self.json,
            last: self.last,
            since: self.since,
            follow: self.follow,
            filter: self.filter.map(Change::interest),
            event: self.event,
            since_event: self.since_event,
            window: self.window,
        }
    }
}

impl Cli {
    /// What the parsed command line asks for. Refuses what clap cannot
    /// say: a WM with an empty program.
    fn into_command(self) -> Result<Command, clap::Error> {
        if let Some(Sub::Log(flags)) = self.log {
            return Ok(Command::Log(flags.into_query()));
        }
        if self.version {
            return Ok(Command::Version);
        }
        let backend = match self.headless {
            Some(outputs) => Backend::Headless(outputs),
            None if self.nested => Backend::Nested,
            None => {
                return Err(refusal(
                    ErrorKind::MissingRequiredArgument,
                    "a run takes --nested or --headless N",
                ));
            }
        };
        let wm = match self.wm.as_deref() {
            None => None,
            Some([program, args @ ..]) if !program.is_empty() => Some(WmCommand {
                program: program.clone(),
                args: args.to_vec(),
            }),
            Some(_) => {
                return Err(refusal(
                    ErrorKind::InvalidValue,
                    "--wm takes a program, not an empty word",
                ));
            }
        };
        Ok(Command::Run(Run {
            backend,
            build: self.build.map(PathBuf::from),
            build_failed: self.build_failed,
            wm,
        }))
    }
}

/// A refusal of the command line, with clap's usage after it.
fn refusal(kind: ErrorKind, message: &str) -> clap::Error {
    Cli::command().error(kind, message)
}

/// Read the command line, the program's name first.
fn parse<I, T>(args: I) -> Result<Command, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    Cli::try_parse_from(args)?.into_command()
}

/// Show what clap says instead of running: help on stdout and exit 0, a
/// usage error on stderr and exit 2.
fn show_refusal(refusal: &clap::Error) -> ExitCode {
    let rendered = refusal.render().to_string();
    let text = rendered.trim_end();
    if refusal.use_stderr() {
        console::show_error(text);
    } else if console::show_line(text).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(u8::try_from(refusal.exit_code()).unwrap_or(u8::MAX))
}

/// Show the log on stdout, as `query` asks, and its notes on stderr as
/// they come.
fn show_log_command(query: &Query) -> ExitCode {
    let env = LogEnv::from_process();
    let clock: std::sync::Arc<dyn Clock> = std::sync::Arc::new(SystemClock::new());
    let mut note = |note: Note| match note {
        Note::Warning(text) => console::show_error(&format!("wmonad log: warning: {text}.")),
        Note::Notice(text) => console::show_error(&format!("wmonad log: {text}.")),
    };
    match console::with_stdout(|out, is_terminal| {
        show_log(query, &env, is_terminal, out, &mut note, &*clock)
    }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            console::show_error(&format!("wmonad log: error: {err}."));
            ExitCode::FAILURE
        }
    }
}

/// Run a session until it ends, with its log.
fn run_session(
    Run {
        backend,
        build,
        build_failed,
        wm,
    }: Run,
) -> ExitCode {
    // Make the signal source before logging starts, so the handlers
    // for SIGINT, SIGTERM and SIGHUP are installed, and a block the
    // parent left on those three is cleared, before the loop runs.
    let signals = wmonad_backend::session_signals();
    // The process's one clock: the log hub and the compositor both read it.
    let clock: std::sync::Arc<dyn Clock> = std::sync::Arc::new(SystemClock::new());
    let logging = start_logging(
        match backend {
            Backend::Nested => LogTo::StderrAndFile,
            Backend::Headless(_) => LogTo::Stderr,
        },
        std::sync::Arc::clone(&clock),
    );
    let wiring = Wiring {
        log_filter: logging.filter().clone(),
        log_hub: std::sync::Arc::clone(logging.hub()),
        wm,
        build,
        build_failed,
    };
    let result = match signals {
        Err(err) => Err(err.to_string()),
        Ok(signals) => match backend {
            Backend::Nested => wmonad_comp::nested::chords_from(
                std::env::var_os(wmonad_comp::nested::MOD_VARIABLE).as_deref(),
            )
            .map_err(|e| e.to_string())
            .and_then(|chords| {
                wmonad_comp::nested::run(wiring, chords, signals, std::sync::Arc::clone(&clock))
                    .map_err(|e| e.to_string())
            }),
            Backend::Headless(outputs) => {
                Headless::with_clock(outputs, std::sync::Arc::clone(&clock))
                    .and_then(|headless| headless.run(wiring, signals))
                    .map_err(|e| e.to_string())
            }
        },
    };
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            error!(%err, "the compositor stopped");
            ExitCode::FAILURE
        }
    };
    drop(logging);
    code
}

fn main() -> ExitCode {
    match parse(std::env::args_os()) {
        Ok(Command::Version) => match console::show_line(&wmonad_comp::version::line()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        },
        Ok(Command::Log(query)) => show_log_command(&query),
        Ok(Command::Run(run)) => run_session(run),
        Err(refusal) => show_refusal(&refusal),
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_err, assert_matches, assert_ok};

    use super::*;

    /// The command line `list`, after the program's name.
    fn args(list: &[&str]) -> Vec<String> {
        std::iter::once("wmonad-compositor")
            .chain(list.iter().copied())
            .map(str::to_owned)
            .collect()
    }

    /// What `list` asks for, which must be a command.
    #[track_caller]
    fn command(list: &[&str]) -> Command {
        assert_ok!("the command read from the command line", parse(args(list)))
    }

    const fn alone(backend: Backend) -> Command {
        Command::Run(Run {
            backend,
            build: None,
            build_failed: None,
            wm: None,
        })
    }

    #[test]
    fn version_flag() {
        assert_eq!(command(&["--version"]), Command::Version);
    }

    #[test]
    fn version_flag_with_more() {
        assert_err!(
            "the command read from a version flag with a backend",
            parse(args(&["--version", "--nested"]))
        );
    }

    #[test]
    fn nested_flag() {
        assert_eq!(command(&["--nested"]), alone(Backend::Nested));
    }

    #[test]
    fn headless_with_a_count() {
        assert_eq!(command(&["--headless", "3"]), alone(Backend::Headless(3)));
    }

    #[test]
    fn a_wm_and_its_arguments_follow_the_backend() {
        assert_eq!(
            command(&["--nested", "--wm", "/bin/wm", "-v", "--wm"]),
            Command::Run(Run {
                backend: Backend::Nested,
                build: None,
                build_failed: None,
                wm: Some(WmCommand {
                    program: OsString::from("/bin/wm"),
                    args: vec![OsString::from("-v"), OsString::from("--wm")],
                }),
            })
        );
    }

    #[test]
    fn the_front_door_that_rebuilds_comes_before_the_wm() {
        assert_eq!(
            command(&["--nested", "--build", "/bin/wmonad", "--wm", "/bin/wm"]),
            Command::Run(Run {
                backend: Backend::Nested,
                build: Some(PathBuf::from("/bin/wmonad")),
                build_failed: None,
                wm: Some(WmCommand {
                    program: OsString::from("/bin/wm"),
                    args: Vec::new(),
                }),
            })
        );
    }

    #[test]
    fn a_failed_build_before_the_wm_is_the_start_build() {
        assert_eq!(
            command(&[
                "--nested",
                "--build",
                "/bin/wmonad",
                "--build-failed",
                r#"{"result":"failed"}"#,
                "--wm",
                "/bin/wm",
            ]),
            Command::Run(Run {
                backend: Backend::Nested,
                build: Some(PathBuf::from("/bin/wmonad")),
                build_failed: Some(r#"{"result":"failed"}"#.to_owned()),
                wm: Some(WmCommand {
                    program: OsString::from("/bin/wm"),
                    args: Vec::new(),
                }),
            })
        );
    }

    #[test]
    fn a_failed_build_flag_after_the_wm_is_the_wm_s_argument() {
        let Ok(Command::Run(run)) = parse(args(&[
            "--headless",
            "1",
            "--wm",
            "/bin/wm",
            "--build-failed",
            "x",
        ])) else {
            panic!("a WM with arguments did not read as a run");
        };
        assert_eq!(run.build_failed, None);
    }

    #[test]
    fn a_failed_build_flag_without_a_value() {
        assert_err!(
            "the run read from a failed build flag with an empty value",
            parse(args(&["--nested", "--build-failed", ""]))
        );
        assert_err!(
            "the run read from a failed build flag with no value",
            parse(args(&["--nested", "--build-failed"]))
        );
    }

    #[test]
    fn a_build_flag_after_the_wm_is_the_wm_s_argument() {
        let Ok(Command::Run(run)) = parse(args(&[
            "--headless",
            "1",
            "--wm",
            "/bin/wm",
            "--build",
            "x",
        ])) else {
            panic!("a WM with arguments did not read as a run");
        };
        assert_eq!(run.build, None);
    }

    #[test]
    fn a_build_flag_without_a_program() {
        assert_err!(
            "the run read from a build flag with an empty program",
            parse(args(&["--nested", "--build", ""]))
        );
        assert_err!(
            "the run read from a build flag with no program",
            parse(args(&["--nested", "--build"]))
        );
    }

    #[test]
    fn a_wm_flag_without_a_program() {
        assert_err!(
            "the run read from a WM flag with no program",
            parse(args(&["--headless", "1", "--wm"]))
        );
    }

    #[test]
    fn a_wm_flag_with_an_empty_program() {
        assert_err!(
            "the run read from a WM flag with an empty program",
            parse(args(&["--nested", "--wm", ""]))
        );
    }

    #[test]
    fn something_else_after_the_backend() {
        assert_err!(
            "the run read from an unknown flag after the backend",
            parse(args(&["--nested", "--verbose"]))
        );
    }

    #[test]
    fn headless_without_a_number() {
        assert_err!(
            "the backend read from a count that is no number",
            parse(args(&["--headless", "two"]))
        );
    }

    #[test]
    fn log_alone_shows_everything_as_text() {
        assert_eq!(command(&["log"]), Command::Log(Query::default()));
    }

    #[test]
    fn log_reads_its_flags() {
        let Ok(Command::Log(query)) = parse(args(&[
            "log", "--json", "--last", "3", "--since", "5m", "--follow",
        ])) else {
            panic!("log with every flag did not read as a log command");
        };
        assert!(query.json);
        assert!(query.follow);
        assert_eq!(query.filter, None);
        assert_eq!(query.last, Some(3));
        assert_eq!(query.since, Some(parse_since("5m").unwrap()));
    }

    #[test]
    fn log_reads_its_id_flags() {
        let Ok(Command::Log(query)) = parse(args(&[
            "log",
            "--event",
            "12",
            "--since-event",
            "10",
            "--window",
            "42",
        ])) else {
            panic!("log with its id flags did not read as a log command");
        };
        assert_eq!(
            (query.event, query.since_event, query.window),
            (Some(12), Some(10), Some(42))
        );
    }

    #[test]
    fn log_takes_a_filter_with_or_without_follow() {
        for (line, follows) in [
            (&["log", "--filter", "wm.layout=trace"][..], false),
            (&["log", "--follow", "--filter", "wm.layout=trace"], true),
            (&["log", "--filter", "wm.layout=trace", "--follow"], true),
        ] {
            let parsed = parse(args(line));
            let (filter, follow) = assert_matches!(
                "the log command read with a filter",
                parsed,
                Ok(Command::Log(Query {
                    filter: Some(filter),
                    follow,
                    ..
                })) => (filter, follow)
            );
            assert_eq!(filter.to_string(), "off,wm.layout=trace");
            assert_eq!(follow, follows);
        }
    }

    #[test]
    fn log_help() {
        let refusal = assert_err!(
            "the command read from a log help flag",
            parse(args(&["log", "--json", "--help"]))
        );
        assert_eq!(refusal.kind(), ErrorKind::DisplayHelp);
    }

    #[test]
    fn a_log_flag_given_twice_keeps_its_last_value() {
        let query = assert_matches!(
            "the log command read with a flag twice",
            command(&["log", "--last", "1", "--json", "--last", "3", "--json"]),
            Command::Log(query) => query
        );
        assert_eq!(query.last, Some(3));
        assert!(query.json);
    }

    #[test]
    fn two_backends() {
        assert_err!(
            "the run read from two backends",
            parse(args(&["--nested", "--headless", "2"]))
        );
    }

    #[test]
    fn a_run_flag_with_the_log_command() {
        assert_err!(
            "the command read from a backend with the log command",
            parse(args(&["--nested", "log"]))
        );
    }

    #[test]
    fn help_is_no_command() {
        let refusal = assert_err!(
            "the command read from the help flag",
            parse(args(&["--help"]))
        );
        assert_eq!(refusal.kind(), ErrorKind::DisplayHelp);
    }

    #[test]
    fn log_flags_that_are_wrong() {
        for wrong in [
            &["log", "--last"][..],
            &["log", "--last", "many"],
            &["log", "--since", "5"],
            &["log", "--since"],
            &["log", "extra"],
            &["log", "--follow", "--filter"],
            &["log", "--follow", "--filter", "wm.*=trace"],
            &["log", "--event"],
            &["log", "--event", "ev=12"],
            &["log", "--since-event", "-1"],
            &["log", "--window", "forty"],
        ] {
            assert_err!("a wrong log command line", parse(args(wrong)));
        }
    }

    #[test]
    fn no_flag() {
        assert_err!("the backend read from no arguments", parse(args(&[])));
    }
}
