//! The `wmonad-compositor` binary. It wires the other crates together and
//! holds no logic of its own. It is the only crate that links
//! `wmonad-backend`, the one crate that may hold `unsafe` code.

#![forbid(unsafe_code)]

mod console;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use tracing::error;
use wmonad_backend as _;
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{
    Change, Following, LogEnv, LogTo, Note, Query, parse_since, show_log, start_logging,
};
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
    /// Print the usage of `wmonad log`.
    LogHelp,
}

/// The usage line.
const USAGE: &str = "usage: wmonad-compositor (--nested | --headless N) [--build PROGRAM] [--wm PROGRAM [ARG...]] | --version | log [FLAGS]";

/// The usage of `wmonad log`, which runs `wmonad-compositor log`.
const LOG_USAGE: &str =
    "usage: wmonad log [--follow [--filter DIRECTIVES]] [--json] [--last N] [--since SPAN]

Show the running session's log, as the compositor's stderr shows it. With
no session running, show the last session's,
$XDG_STATE_HOME/wmonad/logs/latest.jsonl.

  --follow      then show each new record; wait for a session when none
                runs, and for the next when one ends, until stopped
  --filter DIRECTIVES
                with --follow, also show the new records these directives
                let through, such as wm.layout=trace, while following; the
                session's file and its other readers keep what they did
  --json        print each record as the JSON line the file holds
  --last N      only the newest N records so far
  --since SPAN  only records written in the last SPAN, such as 5m, 1h30m or 2d";

/// The exit code of a wrong `wmonad log` command line, as the front door's.
const LOG_USAGE_EXIT: u8 = 2;

/// Read the command line after the program name.
fn parse(args: &[String]) -> Result<Command, String> {
    if let [flag] = args
        && flag == "--version"
    {
        return Ok(Command::Version);
    }
    if let [word, rest @ ..] = args
        && word == "log"
    {
        return parse_log(rest);
    }
    let (backend, rest) = match args {
        [flag, rest @ ..] if flag == "--nested" => (Backend::Nested, rest),
        [flag, count, rest @ ..] if flag == "--headless" => (
            count.parse().map(Backend::Headless).map_err(|err| {
                format!("--headless takes a number of outputs, not '{count}': {err}")
            })?,
            rest,
        ),
        _ => return Err(USAGE.to_owned()),
    };
    let (build, rest) = match rest {
        [flag, program, ..] if flag == "--build" && program.is_empty() => {
            return Err("--build takes a program, not an empty word".to_owned());
        }
        [flag, program, rest @ ..] if flag == "--build" => (Some(PathBuf::from(program)), rest),
        _ => (None, rest),
    };
    let wm = match rest {
        [] => None,
        [flag, program, ..] if flag == "--wm" && program.is_empty() => {
            return Err("--wm takes a program, not an empty word".to_owned());
        }
        [flag, program, wm_args @ ..] if flag == "--wm" => Some(WmCommand {
            program: OsString::from(program),
            args: wm_args.iter().map(OsString::from).collect(),
        }),
        _ => return Err(USAGE.to_owned()),
    };
    Ok(Command::Run(Run { backend, build, wm }))
}

/// Read `wmonad log`'s flags. A flag given twice keeps its last value.
fn parse_log(args: &[String]) -> Result<Command, String> {
    let mut query = Query::default();
    let mut follow = false;
    let mut filter = None;
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--help" | "-h" => return Ok(Command::LogHelp),
            "--json" => query.json = true,
            "--follow" => follow = true,
            "--filter" => {
                let text = rest
                    .next()
                    .ok_or("--filter takes directives, such as wm.layout=trace")?;
                let change: Change = text.parse().map_err(|err| format!("--filter: {err}"))?;
                filter = Some(change.interest());
            }
            "--last" => {
                let count = rest.next().ok_or("--last takes a number of records")?;
                query.last = Some(count.parse().map_err(|err| {
                    format!("--last takes a number of records, not '{count}': {err}")
                })?);
            }
            "--since" => {
                let span = rest.next().ok_or("--since takes a span, such as 5m")?;
                query.since = Some(parse_since(span).map_err(|err| format!("--since: {err}"))?);
            }
            _ => return Err(format!("wmonad log has no flag '{flag}'")),
        }
    }
    query.follow = match (follow, filter) {
        (false, None) => None,
        (false, Some(_)) => {
            return Err(
                "--filter needs --follow: it adds only records made while following".to_owned(),
            );
        }
        (true, filter) => Some(Following { filter }),
    };
    Ok(Command::Log(query))
}

/// Show the log on stdout, as `query` asks, and its notes on stderr as
/// they come.
fn show_log_command(query: &Query) -> ExitCode {
    let env = LogEnv::from_process();
    let mut note = |note: Note| match note {
        Note::Warning(text) => console::show_error(&format!("wmonad log: warning: {text}.")),
        Note::Notice(text) => console::show_error(&format!("wmonad log: {text}.")),
    };
    match console::with_stdout(|out, is_terminal| {
        show_log(query, &env, is_terminal, out, &mut note)
    }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            console::show_error(&format!("wmonad log: error: {err}."));
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let run = match parse(&args) {
        Ok(Command::Version) => {
            return match console::show_line(&wmonad_comp::version::line()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            };
        }
        Ok(Command::Log(query)) => return show_log_command(&query),
        Ok(Command::LogHelp) => {
            return match console::show_line(LOG_USAGE) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            };
        }
        Err(usage) if args.first().is_some_and(|word| word == "log") => {
            console::show_error(&format!("wmonad log: error: {usage}.\n{LOG_USAGE}"));
            return ExitCode::from(LOG_USAGE_EXIT);
        }
        Ok(Command::Run(run)) => Ok(run),
        Err(usage) => Err(usage),
    };
    let logging = start_logging(match run {
        Ok(Run {
            backend: Backend::Nested,
            ..
        }) => LogTo::StderrAndFile,
        Ok(_) | Err(_) => LogTo::Stderr,
    });
    let result = match run {
        Ok(Run {
            backend: Backend::Nested,
            build,
            wm,
        }) => wmonad_comp::nested::run(
            logging.filter().clone(),
            std::sync::Arc::clone(logging.hub()),
            wm,
            build,
        )
        .map_err(|e| e.to_string()),
        Ok(Run {
            backend: Backend::Headless(outputs),
            build,
            wm,
        }) => Headless::new(outputs)
            .and_then(|mut headless| {
                headless.set_log_filter(logging.filter().clone());
                headless.set_log_hub(std::sync::Arc::clone(logging.hub()));
                match (wm, build) {
                    (Some(command), Some(build)) => {
                        headless.supervise_wm_rebuilt_by(command, build);
                    }
                    (Some(command), None) => headless.supervise_wm(command),
                    (None, _) => {}
                }
                headless.run()
            })
            .map_err(|e| e.to_string()),
        Err(usage) => Err(usage),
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

#[cfg(test)]
mod tests {
    use test_assert::{assert_err, assert_matches};

    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    const fn alone(backend: Backend) -> Command {
        Command::Run(Run {
            backend,
            build: None,
            wm: None,
        })
    }

    #[test]
    fn version_flag() {
        assert_eq!(parse(&args(&["--version"])), Ok(Command::Version));
    }

    #[test]
    fn version_flag_with_more() {
        assert_err!(
            "the command read from a version flag with a backend",
            parse(&args(&["--version", "--nested"]))
        );
    }

    #[test]
    fn nested_flag() {
        assert_eq!(parse(&args(&["--nested"])), Ok(alone(Backend::Nested)));
    }

    #[test]
    fn headless_with_a_count() {
        assert_eq!(
            parse(&args(&["--headless", "3"])),
            Ok(alone(Backend::Headless(3)))
        );
    }

    #[test]
    fn a_wm_and_its_arguments_follow_the_backend() {
        assert_eq!(
            parse(&args(&["--nested", "--wm", "/bin/wm", "-v", "--wm"])),
            Ok(Command::Run(Run {
                backend: Backend::Nested,
                build: None,
                wm: Some(WmCommand {
                    program: OsString::from("/bin/wm"),
                    args: vec![OsString::from("-v"), OsString::from("--wm")],
                }),
            }))
        );
    }

    #[test]
    fn the_front_door_that_rebuilds_comes_before_the_wm() {
        assert_eq!(
            parse(&args(&[
                "--nested",
                "--build",
                "/bin/wmonad",
                "--wm",
                "/bin/wm"
            ])),
            Ok(Command::Run(Run {
                backend: Backend::Nested,
                build: Some(PathBuf::from("/bin/wmonad")),
                wm: Some(WmCommand {
                    program: OsString::from("/bin/wm"),
                    args: Vec::new(),
                }),
            }))
        );
    }

    #[test]
    fn a_build_flag_after_the_wm_is_the_wm_s_argument() {
        let Ok(Command::Run(run)) = parse(&args(&[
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
            parse(&args(&["--nested", "--build", ""]))
        );
        assert_err!(
            "the run read from a build flag with no program",
            parse(&args(&["--nested", "--build"]))
        );
    }

    #[test]
    fn a_wm_flag_without_a_program() {
        assert_err!(
            "the run read from a WM flag with no program",
            parse(&args(&["--headless", "1", "--wm"]))
        );
    }

    #[test]
    fn a_wm_flag_with_an_empty_program() {
        assert_err!(
            "the run read from a WM flag with an empty program",
            parse(&args(&["--nested", "--wm", ""]))
        );
    }

    #[test]
    fn something_else_after_the_backend() {
        assert_err!(
            "the run read from an unknown flag after the backend",
            parse(&args(&["--nested", "--verbose"]))
        );
    }

    #[test]
    fn headless_without_a_number() {
        assert_err!(
            "the backend read from a count that is no number",
            parse(&args(&["--headless", "two"]))
        );
    }

    #[test]
    fn log_alone_shows_everything_as_text() {
        assert_eq!(parse(&args(&["log"])), Ok(Command::Log(Query::default())));
    }

    #[test]
    fn log_reads_its_flags() {
        let Ok(Command::Log(query)) = parse(&args(&[
            "log", "--json", "--last", "3", "--since", "5m", "--follow",
        ])) else {
            panic!("log with every flag did not read as a log command");
        };
        assert!(query.json);
        assert_eq!(query.follow, Some(Following { filter: None }));
        assert_eq!(query.last, Some(3));
        assert_eq!(query.since, Some(parse_since("5m").unwrap()));
    }

    #[test]
    fn log_follows_with_a_filter_of_its_own() {
        for line in [
            &["log", "--follow", "--filter", "wm.layout=trace"][..],
            &["log", "--filter", "wm.layout=trace", "--follow"],
        ] {
            let parsed = parse(&args(line));
            let filter = assert_matches!(
                "the log command read with a filter",
                parsed,
                Ok(Command::Log(Query {
                    follow: Some(Following {
                        filter: Some(filter)
                    }),
                    ..
                })) => filter
            );
            assert_eq!(filter.to_string(), "off,wm.layout=trace");
        }
    }

    #[test]
    fn log_help() {
        assert_eq!(
            parse(&args(&["log", "--json", "--help"])),
            Ok(Command::LogHelp)
        );
    }

    #[test]
    fn log_flags_that_are_wrong() {
        for wrong in [
            &["log", "--last"][..],
            &["log", "--last", "many"],
            &["log", "--since", "5"],
            &["log", "--since"],
            &["log", "extra"],
            &["log", "--filter", "wm=trace"],
            &["log", "--follow", "--filter"],
            &["log", "--follow", "--filter", "wm.*=trace"],
        ] {
            assert_err!("a wrong log command line", parse(&args(wrong)));
        }
    }

    #[test]
    fn no_flag() {
        assert_err!("the backend read from no arguments", parse(&args(&[])));
    }
}
