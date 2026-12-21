//! The `wmonad-compositor` binary. It wires the other crates together and
//! holds no logic of its own. It is the only crate that links the two crates
//! that may hold `unsafe` code.

#![forbid(unsafe_code)]

use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::SystemTime;

use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use wmonad_backend as _;
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{
    HubLayer, JsonlSink, LogHub, Rotation, SINK_QUEUE, Sink, SinkThread, StderrSink, state_log_dir,
};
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

/// Where a nested run's log file went, to log once logging works.
enum LogFile {
    /// The run writes no log file.
    None,
    /// The run writes this file.
    Writing(PathBuf),
    /// Neither `XDG_STATE_HOME` nor `HOME` is an absolute path.
    NoStateDir,
    /// The file in this directory could not open.
    Failed(PathBuf, io::Error),
}

/// Open the JSONL sink under the XDG state directory, and add it to
/// `sinks`.
fn open_log_file(sinks: &mut Vec<Box<dyn Sink>>) -> LogFile {
    let Some(dir) = state_log_dir(|name| std::env::var(name).ok()) else {
        return LogFile::NoStateDir;
    };
    match JsonlSink::open(&dir, Rotation::SESSION) {
        Ok(sink) => {
            let path = sink.current();
            sinks.push(Box::new(sink));
            LogFile::Writing(path)
        }
        Err(err) => LogFile::Failed(dir, err),
    }
}

/// Start the log hub and its sinks, and send `tracing` events to it.
///
/// Every run writes text to stderr. A nested run also writes JSON lines
/// under the XDG state directory. Headless runs are for tests, so they
/// leave the user's state directory alone.
fn start_logging(nested: bool) -> LogHub {
    let mut sinks: Vec<Box<dyn Sink>> = vec![Box::new(StderrSink::new())];
    let file = if nested {
        open_log_file(&mut sinks)
    } else {
        LogFile::None
    };
    let hub = LogHub::new();
    let filter = EnvFilter::try_from_env("WMONAD_LOG").unwrap_or_else(|_| "info".into());
    tracing_subscriber::registry()
        .with(filter)
        .with(HubLayer::new(hub.clone()))
        .init();
    match SinkThread::spawn(sinks, SINK_QUEUE, SystemTime::now) {
        Ok(thread) => hub.attach(thread),
        // The ring still keeps every record.
        Err(err) => {
            error!(%err, "the log writer did not start, so no log reaches stderr or a file");
        }
    }
    match file {
        LogFile::None => {}
        LogFile::Writing(path) => info!(path = %path.display(), "writing the log file"),
        LogFile::NoStateDir => {
            warn!("no log file: neither XDG_STATE_HOME nor HOME is an absolute path");
        }
        LogFile::Failed(dir, err) => {
            warn!(dir = %dir.display(), %err, "the log file did not open, so logs go to stderr only");
        }
    }
    hub
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let backend = parse(&args);
    let hub = start_logging(matches!(backend, Ok(Backend::Nested)));
    let result = match backend {
        Ok(Backend::Nested) => wmonad_comp::nested::run().map_err(|e| e.to_string()),
        Ok(Backend::Headless(outputs)) => Headless::new(outputs)
            .and_then(Headless::run)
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
    // Write what the sinks still hold before the process ends.
    hub.close();
    code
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
