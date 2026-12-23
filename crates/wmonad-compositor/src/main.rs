//! The `wmonad-compositor` binary. It wires the other crates together and
//! holds no logic of its own. It is the only crate that links
//! `wmonad-backend`, the one crate that may hold `unsafe` code.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use tracing::error;
use wmonad_backend as _;
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{LogTo, start_logging};

/// How the compositor runs, from its command line.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum Backend {
    /// In a window on the host session.
    Nested,
    /// With this many virtual outputs and no screen.
    Headless(u32),
}

/// Read the backend from the arguments after the program name.
fn parse(args: &[String]) -> Result<Backend, String> {
    match args {
        [flag] if flag == "--nested" => Ok(Backend::Nested),
        [flag, count] if flag == "--headless" => count
            .parse()
            .map(Backend::Headless)
            .map_err(|err| format!("--headless takes a number of outputs, not '{count}': {err}")),
        _ => Err("usage: wmonad-compositor --nested | --headless N".to_owned()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let backend = parse(&args);
    let logging = start_logging(match backend {
        Ok(Backend::Nested) => LogTo::StderrAndFile,
        Ok(Backend::Headless(_)) | Err(_) => LogTo::Stderr,
    });
    let result = match backend {
        Ok(Backend::Nested) => {
            wmonad_comp::nested::run(logging.filter().clone()).map_err(|e| e.to_string())
        }
        Ok(Backend::Headless(outputs)) => Headless::new(outputs)
            .and_then(|mut headless| {
                headless.set_log_filter(logging.filter().clone());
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

    #[test]
    fn nested_flag() {
        assert_eq!(parse(&args(&["--nested"])), Ok(Backend::Nested));
    }

    #[test]
    fn headless_with_a_count() {
        assert_eq!(parse(&args(&["--headless", "3"])), Ok(Backend::Headless(3)));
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
