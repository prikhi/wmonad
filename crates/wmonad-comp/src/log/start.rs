//! Starting the compositor's logging: the filter, the subscriber, the
//! sinks and the panic hook.

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use jiff::tz::TimeZone;
use tracing::warn;
use tracing_subscriber::layer::{Layer as _, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;

use super::super::clock::Clock;
use super::filter::{Directives, LiveFilter};
use super::hub::{Caps, Hub, flush_on_panic};
use super::jsonl::{JsonlCaps, JsonlSink, log_dir};
use super::layer::HubLayer;
use super::sink::Sink;
use super::stderr::{StderrSink, use_color, zone_or_utc};

/// The filter when `WMONAD_LOG` is unset or not a valid filter.
pub const DEFAULT_FILTER: &str = "info";
/// How long closing waits, in all, for the sinks at exit.
pub const CLOSE_WAIT: Duration = Duration::from_secs(2);

/// Where a run's records go besides the ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogTo {
    /// Stderr only: headless runs and tests leave the state directory
    /// alone.
    Stderr,
    /// Stderr and the session file: nested runs.
    StderrAndFile,
}

/// The parts of the environment logging reads.
#[derive(Clone, Debug)]
pub struct LogEnv {
    /// `WMONAD_LOG`: the filter.
    pub wmonad_log: Option<OsString>,
    /// `NO_COLOR`.
    pub no_color: Option<OsString>,
    /// `XDG_STATE_HOME`.
    pub xdg_state_home: Option<OsString>,
    /// `HOME`.
    pub home: Option<OsString>,
    /// `XDG_RUNTIME_DIR`, where a running session's control socket is.
    pub xdg_runtime_dir: Option<OsString>,
    /// `WAYLAND_DISPLAY`, the running session's display, which names its
    /// control socket.
    pub wayland_display: Option<OsString>,
    /// Whether stderr is a terminal.
    pub stderr_is_terminal: bool,
    /// The time zone stderr shows, read once at startup.
    pub zone: TimeZone,
    /// Why `zone` is UTC, when the system's zone could not be found.
    pub zone_note: Option<String>,
}

impl Default for LogEnv {
    /// Nothing set, not a terminal, and UTC.
    fn default() -> Self {
        Self {
            wmonad_log: None,
            no_color: None,
            xdg_state_home: None,
            home: None,
            xdg_runtime_dir: None,
            wayland_display: None,
            stderr_is_terminal: false,
            zone: TimeZone::UTC,
            zone_note: None,
        }
    }
}

impl LogEnv {
    /// Read this process's environment.
    #[must_use]
    pub fn from_process() -> Self {
        let (zone, zone_note) = zone_or_utc(TimeZone::try_system());
        Self {
            wmonad_log: std::env::var_os("WMONAD_LOG"),
            no_color: std::env::var_os("NO_COLOR"),
            xdg_state_home: std::env::var_os("XDG_STATE_HOME"),
            home: std::env::var_os("HOME"),
            xdg_runtime_dir: std::env::var_os("XDG_RUNTIME_DIR"),
            wayland_display: std::env::var_os("WAYLAND_DISPLAY"),
            stderr_is_terminal: super::stderr::stderr_is_terminal(),
            zone,
            zone_note,
        }
    }
}

/// The sinks for a run, and notes about the ones that could not start.
#[derive(Default)]
pub struct SessionSinks {
    /// The sinks, stderr first.
    pub sinks: Vec<Box<dyn Sink>>,
    /// Why a sink was left out.
    pub notes: Vec<String>,
}

impl std::fmt::Debug for SessionSinks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.sinks.iter().map(|s| s.name()).collect();
        f.debug_struct("SessionSinks")
            .field("sinks", &names)
            .field("notes", &self.notes)
            .finish()
    }
}

/// The sinks for a run. When the session file cannot be opened, the run
/// logs to stderr only and says why.
#[must_use]
pub fn session_sinks(to: LogTo, env: &LogEnv) -> SessionSinks {
    let color = use_color(env.stderr_is_terminal, env.no_color.as_deref());
    let mut out = SessionSinks {
        sinks: vec![Box::new(StderrSink::stderr(color, env.zone.clone()))],
        notes: env.zone_note.iter().cloned().collect(),
    };
    if to == LogTo::StderrAndFile {
        match log_dir(env.xdg_state_home.as_deref(), env.home.as_deref()) {
            None => out.notes.push(
                "no log file: neither XDG_STATE_HOME nor HOME is an absolute path".to_owned(),
            ),
            Some(dir) => match JsonlSink::open(&dir, JsonlCaps::default()) {
                Ok(sink) => out.sinks.push(Box::new(sink)),
                Err(err) => out.notes.push(format!("no log file: {err}")),
            },
        }
    }
    out
}

/// The running logging. Dropping it lets the sinks write what they hold,
/// waiting at most [`CLOSE_WAIT`].
#[derive(Debug)]
pub struct Logging {
    hub: Arc<Hub>,
    filter: LiveFilter,
}

impl Logging {
    /// The hub, for records from the WM and for `wmonad log`.
    #[must_use]
    pub const fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }

    /// The live filter, which `wmonad msg log-level` changes.
    #[must_use]
    pub const fn filter(&self) -> &LiveFilter {
        &self.filter
    }
}

impl Drop for Logging {
    fn drop(&mut self) {
        self.hub.close(CLOSE_WAIT);
    }
}

/// Start logging for the whole process: the filter from `WMONAD_LOG`, the
/// subscriber with the hub's layer, the `log` crate bridge, the sinks and
/// the panic hook.
///
/// Call it once, first thing, with the process's one `clock`, which the
/// compositor started after it also reads.
#[must_use]
pub fn start_logging(to: LogTo, clock: Arc<dyn Clock>) -> Logging {
    let env = LogEnv::from_process();
    let (directives, bad_filter) = filter(env.wmonad_log.as_ref());
    let live = LiveFilter::new(directives);
    let hub = Hub::filtered(clock, Caps::default(), live.clone());
    let installed = tracing_subscriber::registry()
        .with(HubLayer::new(Arc::clone(&hub)).with_filter(live.clone()))
        .try_init();
    let sinks = session_sinks(to, &env);
    let attached = hub.attach(sinks.sinks);
    flush_on_panic(&hub);
    if let Err(err) = attached {
        warn!(%err, "could not attach the log sinks");
    }
    if let Some(bad) = bad_filter {
        warn!(%bad, using = DEFAULT_FILTER, "WMONAD_LOG is not a valid filter");
    }
    if let Err(err) = installed {
        warn!(%err, "could not install the log subscriber");
    }
    for note in sinks.notes {
        warn!("{note}");
    }
    Logging { hub, filter: live }
}

/// The directives from `WMONAD_LOG`, and the value with why it was not
/// valid when it was not.
fn filter(value: Option<&OsString>) -> (Directives, Option<String>) {
    let default = || Directives::new(tracing::level_filters::LevelFilter::INFO);
    match value.map(|v| v.to_str().ok_or_else(|| v.to_string_lossy().into_owned())) {
        None => (default(), None),
        Some(Err(lossy)) => (default(), Some(lossy)),
        Some(Ok(text)) => text.parse().map_or_else(
            |err| (default(), Some(format!("{text} ({err})"))),
            |d| (d, None),
        ),
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_some, assert_starts_with};
    use tracing::level_filters::LevelFilter;

    use super::*;

    #[test]
    fn a_valid_filter_is_used() {
        let value = OsString::from("debug,smithay=warn");
        let (directives, bad) = filter(Some(&value));
        assert_eq!(bad, None);
        assert_eq!(directives.to_string(), "debug,smithay=warn");
    }

    /// The directive names the dotted target the hub records, which a
    /// module path such as `wmonad_comp::input::keys` maps to.
    #[test]
    fn a_dotted_directive_matches_the_recorded_target() {
        let value = OsString::from("warn,comp.input=debug");
        let (directives, _) = filter(Some(&value));
        let recorded = super::super::record::Target::from_module_path("wmonad_comp::input::keys");
        assert_eq!(recorded.as_str(), "comp.input.keys");
        assert_eq!(directives.level_for(recorded.as_str()), LevelFilter::DEBUG);
        assert_eq!(directives.level_for("comp.output"), LevelFilter::WARN);
    }

    #[test]
    fn a_bad_filter_is_reported_with_its_reason() {
        let value = OsString::from("comp=loud");
        let (directives, bad) = filter(Some(&value));
        let bad = assert_some!("the report of a bad filter", bad);
        assert_starts_with!("the report of a bad filter", "comp=loud (", &bad);
        assert_contains!("the report of a bad filter", "not a level", &bad);
        assert_eq!(directives.to_string(), DEFAULT_FILTER);
    }

    #[test]
    fn a_regex_filter_is_reported_not_ignored() {
        let value = OsString::from("wmonad_comp::input=debug");
        let (_, bad) = filter(Some(&value));
        let bad = assert_some!("the report of a regex filter", bad);
        assert_contains!("the report of a regex filter", "not supported", &bad);
    }

    #[test]
    fn no_filter_is_not_reported() {
        assert_eq!(filter(None).1, None);
    }
}
