//! The `wmonad-compositor` binary. It wires the other crates together and
//! holds no logic of its own. It is the only crate that links
//! `wmonad-backend`, the one crate that may hold `unsafe` code.

#![forbid(unsafe_code)]

mod console;

use std::ffi::OsString;
use std::process::ExitCode;

use tracing::error;
use wmonad_backend as _;
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{LogTo, start_logging};
use wmonad_comp::wm::supervisor::WmCommand;

/// How the compositor runs, from its command line.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum Backend {
    /// In a window on the host session.
    Nested,
    /// With this many virtual outputs and no screen.
    Headless(u32),
}

/// The command line: the backend, and the WM to supervise, if any.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
struct Run {
    backend: Backend,
    wm: Option<WmCommand>,
}

/// What the command line asks for.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum Command {
    /// Run a session.
    Run(Run),
    /// Print the versions and exit.
    Version,
}

/// The usage line.
const USAGE: &str =
    "usage: wmonad-compositor (--nested | --headless N) [--wm PROGRAM [ARG...]] | --version";

/// Read the command line after the program name.
fn parse(args: &[String]) -> Result<Command, String> {
    if let [flag] = args
        && flag == "--version"
    {
        return Ok(Command::Version);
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
    Ok(Command::Run(Run { backend, wm }))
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
            wm,
        }) => wmonad_comp::nested::run(
            logging.filter().clone(),
            std::sync::Arc::clone(logging.hub()),
            wm,
        )
        .map_err(|e| e.to_string()),
        Ok(Run {
            backend: Backend::Headless(outputs),
            wm,
        }) => Headless::new(outputs)
            .and_then(|mut headless| {
                headless.set_log_filter(logging.filter().clone());
                headless.set_log_hub(std::sync::Arc::clone(logging.hub()));
                if let Some(command) = wm {
                    headless.supervise_wm(command);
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
    use test_assert::assert_err;

    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    const fn alone(backend: Backend) -> Command {
        Command::Run(Run { backend, wm: None })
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
                wm: Some(WmCommand {
                    program: OsString::from("/bin/wm"),
                    args: vec![OsString::from("-v"), OsString::from("--wm")],
                }),
            }))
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
    fn no_flag() {
        assert_err!("the backend read from no arguments", parse(&args(&[])));
    }
}
