//! The `wmonad-compositor` binary. It wires the other crates together and
//! holds no logic of its own. It is the only crate that links the two crates
//! that may hold `unsafe` code.

#![forbid(unsafe_code)]

use std::io::IsTerminal;
use std::process::ExitCode;

use tracing::error;
use tracing_subscriber::EnvFilter;
use wmonad_backend as _;
use wmonad_comp::headless::Headless;
use wmonad_spawn as _;

/// How the compositor runs, from its command line.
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
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_env("WMONAD_LOG").unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match parse(&args) {
        Ok(Backend::Nested) => wmonad_comp::nested::run().map_err(|e| e.to_string()),
        Ok(Backend::Headless(outputs)) => Headless::new(outputs)
            .and_then(Headless::run)
            .map_err(|e| e.to_string()),
        Err(usage) => Err(usage),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            error!(%err, "the compositor stopped");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn nested_flag() {
        assert!(matches!(parse(&args(&["--nested"])), Ok(Backend::Nested)));
    }

    #[test]
    fn headless_with_a_count() {
        assert!(matches!(
            parse(&args(&["--headless", "3"])),
            Ok(Backend::Headless(3))
        ));
    }

    #[test]
    fn headless_without_a_number() {
        assert!(parse(&args(&["--headless", "two"])).is_err());
    }

    #[test]
    fn no_flag() {
        assert!(parse(&args(&[])).is_err());
    }
}
