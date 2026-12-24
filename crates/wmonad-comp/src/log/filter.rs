//! The log filter: which records the compositor keeps, by their dotted
//! target (`docs/agents/logging.md`, "Targets").
//!
//! A filter is a list of directives, such as `info,comp.input=debug`. A
//! directive without a target sets the default level. A directive with a
//! target matches that target and the ones below it, by whole segments:
//! `comp.in` matches `comp.in.keys` but not `comp.input`. The most
//! specific matching directive wins. The filter reads the same dotted
//! target the hub records, so a directive names the target a record shows.
//!
//! The live filter starts from `WMONAD_LOG`, or the built-in default, and
//! `wmonad msg log-level` changes or resets it while the compositor runs.

use std::fmt;
use std::str::FromStr;
use std::sync::{Arc, PoisonError, RwLock};

use thiserror::Error;
use tracing::level_filters::LevelFilter;
use tracing::subscriber::Interest;
use tracing::{Metadata, Subscriber};
use tracing_log::{AsLog as _, log};
use tracing_subscriber::layer::{Context, Filter};

use super::record::{Target, TargetError};

/// A parsed filter: a default level and the levels of some targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Directives {
    default: LevelFilter,
    /// Each target with its level, in the order written, a later one
    /// replacing an earlier one for the same target.
    targets: Vec<(Target, LevelFilter)>,
}

/// Why a filter could not be parsed. It names the directive at fault.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum DirectiveError {
    /// The target starts with no root a record's target has, so the
    /// directive would match nothing, as a Rust module path such as
    /// `wmonad_comp=debug` does.
    #[error("{directive:?}: a target starts with comp, smithay, wm or user")]
    Root {
        /// The directive.
        directive: String,
    },
    /// The live filter would hold more targets than it keeps.
    #[error("the filter holds at most {LIVE_TARGETS} targets; reset it, or name fewer")]
    TooMany,
    /// The level is not one of `off`, `error`, `warn`, `info`, `debug` and
    /// `trace`.
    #[error("{directive:?}: {level:?} is not a level (off, error, warn, info, debug or trace)")]
    Level {
        /// The directive.
        directive: String,
        /// What stands where the level should be.
        level: String,
    },
    /// The directive filters by a span, a field or a pattern, which this
    /// filter does not do.
    #[error(
        "{directive:?}: spans, fields and patterns are not supported; write target=level with a dotted target"
    )]
    Pattern {
        /// The directive.
        directive: String,
    },
    /// The target is not a dotted target.
    #[error("{directive:?}: {reason}")]
    Target {
        /// The directive.
        directive: String,
        /// Why the target is not one.
        reason: TargetError,
    },
}

/// The first segment every record's target has (`docs/agents/logging.md`,
/// "Targets").
const ROOTS: [&str; 4] = ["comp", "smithay", "wm", "user"];

/// The most targets a live filter keeps, so a loop of changes cannot make
/// each callsite check slower without end.
pub(crate) const LIVE_TARGETS: usize = 256;

/// The characters of `tracing`'s span, field and regex directives, none of
/// which a dotted target holds.
const PATTERN: [char; 14] = [
    '[', ']', '{', '}', '(', ')', '*', '?', '^', '$', '|', '\\', '+', ':',
];

fn level(text: &str) -> Option<LevelFilter> {
    Some(match text.to_ascii_lowercase().as_str() {
        "off" => LevelFilter::OFF,
        "error" => LevelFilter::ERROR,
        "warn" => LevelFilter::WARN,
        "info" => LevelFilter::INFO,
        "debug" => LevelFilter::DEBUG,
        "trace" => LevelFilter::TRACE,
        _ => return None,
    })
}

/// A change to a live filter: the directives of `wmonad msg log-level`. A
/// directive without a target changes the default; the targets it names
/// change, and every other target keeps its level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    default: Option<LevelFilter>,
    targets: Vec<(Target, LevelFilter)>,
}

impl FromStr for Directives {
    type Err = DirectiveError;

    /// Parse a comma-separated list of directives. With no directive that
    /// sets the default, the default is `info`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let change: Change = text.parse()?;
        Ok(Self {
            default: change.default.unwrap_or(LevelFilter::INFO),
            targets: change.targets,
        })
    }
}

impl FromStr for Change {
    type Err = DirectiveError;

    /// Parse a comma-separated list of directives.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut out = Self {
            default: None,
            targets: Vec::new(),
        };
        for raw in text.split(',') {
            let directive = raw.trim();
            // An empty directive, as after a trailing comma, says nothing.
            if directive.is_empty() {
                continue;
            }
            if directive.contains(PATTERN) {
                return Err(DirectiveError::Pattern {
                    directive: directive.to_owned(),
                });
            }
            let bad_level = |found: &str| DirectiveError::Level {
                directive: directive.to_owned(),
                level: found.to_owned(),
            };
            match directive.split_once('=') {
                None => out.default = Some(level(directive).ok_or_else(|| bad_level(directive))?),
                Some((target, written)) => {
                    let lvl = level(written.trim()).ok_or_else(|| bad_level(written.trim()))?;
                    let target = Target::new(target.trim().to_owned()).map_err(|reason| {
                        DirectiveError::Target {
                            directive: directive.to_owned(),
                            reason,
                        }
                    })?;
                    let root = target.as_str().split('.').next().unwrap_or_default();
                    if !ROOTS.contains(&root) {
                        return Err(DirectiveError::Root {
                            directive: directive.to_owned(),
                        });
                    }
                    out.targets.retain(|(known, _)| known != &target);
                    out.targets.push((target, lvl));
                }
            }
        }
        Ok(out)
    }
}

impl fmt::Display for Directives {
    /// The directives as a filter would be written: the default level, then
    /// each target's.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", name(self.default))?;
        for (target, lvl) in &self.targets {
            write!(f, ",{}={}", target.as_str(), name(*lvl))?;
        }
        Ok(())
    }
}

const fn name(lvl: LevelFilter) -> &'static str {
    match lvl {
        LevelFilter::OFF => "off",
        LevelFilter::ERROR => "error",
        LevelFilter::WARN => "warn",
        LevelFilter::INFO => "info",
        LevelFilter::DEBUG => "debug",
        _ => "trace",
    }
}

impl Directives {
    /// Every target at `default`.
    #[must_use]
    pub const fn new(default: LevelFilter) -> Self {
        Self {
            default,
            targets: Vec::new(),
        }
    }

    /// The level for a record of `target`: the level of the directive with
    /// the longest target that matches it by whole segments, or the
    /// default.
    #[must_use]
    pub fn level_for(&self, target: &str) -> LevelFilter {
        self.targets
            .iter()
            .filter(|(known, _)| covers(known.as_str(), target))
            .max_by_key(|(known, _)| known.as_str().len())
            .map_or(self.default, |(_, lvl)| *lvl)
    }

    /// The level of a target no directive names.
    #[must_use]
    pub const fn default_level(&self) -> LevelFilter {
        self.default
    }

    /// Each target with its level, in the order written.
    #[must_use]
    pub fn targets(&self) -> &[(Target, LevelFilter)] {
        &self.targets
    }

    /// The most verbose level any directive allows.
    #[must_use]
    pub fn most_verbose(&self) -> LevelFilter {
        self.targets
            .iter()
            .map(|(_, lvl)| *lvl)
            .fold(self.default, LevelFilter::max)
    }
}

/// Make a change seen: callsites ask the filter again, and the `log`
/// crate, which drops a line above its own maximum before tracing sees it,
/// takes the new most verbose level. Starting the subscriber set that
/// maximum once, from the first filter.
fn applied(now: &Directives) {
    tracing::callsite::rebuild_interest_cache();
    log::set_max_level(now.most_verbose().as_log());
}

/// Whether `directive` names `target` or a target above it, by whole
/// segments.
fn covers(directive: &str, target: &str) -> bool {
    target
        .strip_prefix(directive)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The compositor's filter, which `wmonad msg log-level` changes while it
/// runs. Clones share one filter.
#[derive(Clone, Debug)]
pub struct LiveFilter {
    inner: Arc<RwLock<Live>>,
}

#[derive(Debug)]
struct Live {
    /// What the compositor started with, which a reset restores.
    base: Directives,
    /// What it filters by now.
    now: Directives,
    /// How many times it was set: 1 at the start, and one more for each
    /// change or reset.
    generation: u64,
}

impl LiveFilter {
    /// A filter that starts from `base`.
    #[must_use]
    pub fn new(base: Directives) -> Self {
        Self {
            inner: Arc::new(RwLock::new(Live {
                now: base.clone(),
                base,
                generation: 1,
            })),
        }
    }

    /// What the filter keeps now.
    #[must_use]
    pub fn current(&self) -> Directives {
        self.inner
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .now
            .clone()
    }

    /// What the filter keeps now, with its generation, read together.
    #[must_use]
    pub fn current_with_generation(&self) -> (u64, Directives) {
        let live = self.inner.read().unwrap_or_else(PoisonError::into_inner);
        (live.generation, live.now.clone())
    }

    /// Apply `change` on top of what the filter keeps now, and return the
    /// result. The generation rises.
    ///
    /// # Errors
    ///
    /// Refuses a change that would leave more than [`LIVE_TARGETS`]
    /// targets, and keeps the filter as it was.
    pub fn change(&self, change: &Change) -> Result<Directives, DirectiveError> {
        let now = {
            let mut live = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            let mut next = live.now.clone();
            if let Some(default) = change.default {
                next.default = default;
            }
            for (target, lvl) in &change.targets {
                next.targets.retain(|(known, _)| known != target);
                next.targets.push((target.clone(), *lvl));
            }
            if next.targets.len() > LIVE_TARGETS {
                return Err(DirectiveError::TooMany);
            }
            live.now = next;
            live.generation += 1;
            live.now.clone()
        };
        applied(&now);
        Ok(now)
    }

    /// Go back to what the compositor started with, and return it. The
    /// generation rises.
    pub fn reset(&self) -> Directives {
        let now = {
            let mut live = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            live.now = live.base.clone();
            live.generation += 1;
            live.now.clone()
        };
        applied(&now);
        now
    }

    // This maps the target and takes the lock on every call, which is fine
    // because `callsite_enabled` caches the answer per callsite and only a
    // change asks again. A `log`-crate line is checked with its own
    // metadata first (`tracing_log`'s `dispatch_record`), so its origin
    // decides, not the bridge's `log` callsite.
    fn allows(&self, meta: &Metadata<'_>) -> bool {
        let target = Target::from_module_path(meta.module_path().unwrap_or_else(|| meta.target()));
        let live = self.inner.read().unwrap_or_else(PoisonError::into_inner);
        *meta.level() <= live.now.level_for(target.as_str())
    }
}

impl<S: Subscriber> Filter<S> for LiveFilter {
    fn enabled(&self, meta: &Metadata<'_>, _cx: &Context<'_, S>) -> bool {
        self.allows(meta)
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        // Each change rebuilds this cache, so a callsite asks again then.
        if self.allows(meta) {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(
            self.inner
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .now
                .most_verbose(),
        )
    }
}

#[cfg(test)]
mod tests {
    use test_assert::assert_matches;

    use super::*;

    #[track_caller]
    fn parsed(text: &str) -> Directives {
        text.parse().unwrap()
    }

    #[track_caller]
    fn change(text: &str) -> Change {
        text.parse().unwrap()
    }

    #[test]
    fn a_target_matches_whole_segments() {
        let d = parsed("warn,comp.in=trace");
        assert_eq!(d.level_for("comp.in"), LevelFilter::TRACE);
        assert_eq!(d.level_for("comp.in.keys"), LevelFilter::TRACE);
        assert_eq!(d.level_for("comp.input"), LevelFilter::WARN);
        assert_eq!(d.level_for("comp"), LevelFilter::WARN);
        assert_eq!(d.level_for("smithay.comp.in"), LevelFilter::WARN);
    }

    #[test]
    fn the_most_specific_directive_wins() {
        let d = parsed("comp=error,comp.input=debug,comp.input.keys=off");
        assert_eq!(d.level_for("comp.output"), LevelFilter::ERROR);
        assert_eq!(d.level_for("comp.input.pointer"), LevelFilter::DEBUG);
        assert_eq!(d.level_for("comp.input.keys.repeat"), LevelFilter::OFF);
        // With no default directive, the default is info.
        assert_eq!(d.level_for("smithay"), LevelFilter::INFO);
    }

    #[test]
    fn a_later_directive_replaces_an_earlier_one() {
        let d = parsed("comp=error,debug,comp=trace");
        assert_eq!(d.to_string(), "debug,comp=trace");
    }

    #[test]
    fn directives_show_as_a_filter() {
        assert_eq!(
            parsed("comp.input=DEBUG, warn").to_string(),
            "warn,comp.input=debug"
        );
        assert_eq!(parsed("info").to_string(), "info");
    }

    #[test]
    fn spans_fields_and_patterns_are_refused() {
        // Positive control: a plain dotted directive parses.
        parsed("comp.input=debug");
        for directive in [
            "comp[span]=debug",
            "comp{field=1}=debug",
            "comp.in.*=debug",
            "wmonad_comp::input=debug",
            "comp.(in|out)=debug",
            "^comp=debug",
        ] {
            assert_eq!(
                directive.parse::<Directives>(),
                Err(DirectiveError::Pattern {
                    directive: directive.to_owned()
                }),
                "{directive}"
            );
        }
    }

    #[test]
    fn a_bad_level_or_target_names_the_directive() {
        assert_eq!(
            "comp=loud".parse::<Directives>(),
            Err(DirectiveError::Level {
                directive: "comp=loud".to_owned(),
                level: "loud".to_owned()
            })
        );
        assert_eq!(
            "quiet".parse::<Directives>(),
            Err(DirectiveError::Level {
                directive: "quiet".to_owned(),
                level: "quiet".to_owned()
            })
        );
        assert_matches!(
            "the directives parsed from an upper-case target",
            "Comp=debug".parse::<Directives>(),
            Err(DirectiveError::Target { .. })
        );
        // A Rust module path, or a name with no root, would match nothing.
        for directive in ["wmonad_comp=debug", "info=debug", "input=debug"] {
            assert_eq!(
                directive.parse::<Directives>(),
                Err(DirectiveError::Root {
                    directive: directive.to_owned()
                }),
                "{directive}"
            );
        }
        // Positive control: each root parses.
        parsed("comp=debug,smithay=debug,wm=debug,user=debug");
    }

    #[test]
    fn empty_directives_say_nothing() {
        assert_eq!(parsed("").to_string(), "info");
        assert_eq!(parsed("debug,").to_string(), "debug");
        assert_eq!(parsed("comp=warn,,trace").to_string(), "trace,comp=warn");
    }

    #[test]
    fn a_live_filter_keeps_at_most_so_many_targets() {
        let live = LiveFilter::new(parsed("info"));
        let many = |from: usize, count: usize| -> String {
            (from..from + count)
                .map(|n| format!("comp.t{n}=debug"))
                .collect::<Vec<_>>()
                .join(",")
        };
        // Positive control: exactly the most is kept.
        live.change(&change(&many(0, LIVE_TARGETS))).unwrap();
        assert_eq!(
            live.change(&change(&many(LIVE_TARGETS, 1))),
            Err(DirectiveError::TooMany)
        );
        // Changing a target the filter holds already adds none.
        live.change(&change("comp.t0=trace")).unwrap();
        assert_eq!(live.current().level_for("comp.t0"), LevelFilter::TRACE);
        assert_eq!(live.reset().to_string(), "info");
    }

    #[test]
    fn a_live_filter_changes_and_resets() {
        let live = LiveFilter::new(parsed("warn,comp.input=debug"));
        assert_eq!(
            live.change(&change("comp.output=trace"))
                .unwrap()
                .to_string(),
            "warn,comp.input=debug,comp.output=trace"
        );
        assert_eq!(
            live.change(&change("error,comp.input=off"))
                .unwrap()
                .to_string(),
            "error,comp.output=trace,comp.input=off"
        );
        assert_eq!(
            live.current().level_for("comp.input.keys"),
            LevelFilter::OFF
        );
        assert_eq!(live.reset().to_string(), "warn,comp.input=debug");
        assert_eq!(live.current().to_string(), "warn,comp.input=debug");
    }

    /// The filter on the hub's layer in a real subscriber: a live change
    /// reaches callsites that already asked, and a reset undoes it. This
    /// module's own log lines have the target `comp.log.filter.tests`.
    #[test]
    fn a_live_change_reaches_a_running_subscriber() {
        use tracing_subscriber::layer::{Layer as _, SubscriberExt};

        use super::super::hub::{Hub, SystemClock};
        use super::super::layer::HubLayer;

        let hub = Hub::new(SystemClock::new());
        let live = LiveFilter::new(parsed("warn,comp.log.filter.tests=info"));
        let subscriber = tracing_subscriber::registry()
            .with(HubLayer::new(Arc::clone(&hub)).with_filter(live.clone()));
        let emit = |n: u64| {
            tracing::debug!(n, "debug line");
            tracing::info!(n, "info line");
        };
        tracing::subscriber::with_default(subscriber, || {
            emit(1);
            live.change(&change("comp.log.filter=debug,comp.log.filter.tests=debug"))
                .unwrap();
            emit(2);
            live.reset();
            emit(3);
        });
        let seen: Vec<(String, String)> = hub
            .ring()
            .iter()
            .map(|r| {
                let n = r
                    .draft()
                    .fields
                    .iter()
                    .find(|(k, _)| k == "n")
                    .map_or_else(String::new, |(_, v)| format!("{v:?}"));
                (r.draft().message.clone(), n)
            })
            .collect();
        let at = |m: &str, n: u64| {
            (
                m.to_owned(),
                format!("{:?}", super::super::record::Value::Uint(n)),
            )
        };
        assert_eq!(
            seen,
            [
                at("info line", 1),
                at("debug line", 2),
                at("info line", 2),
                at("info line", 3)
            ]
        );
    }

    /// A `log`-crate line, as Smithay's dependencies write them, is filtered
    /// by the module it came from, as the hub records it, and not as the
    /// bridge's own `log` target.
    #[test]
    fn a_log_crate_line_is_filtered_by_its_origin() {
        use tracing_subscriber::layer::{Layer as _, SubscriberExt};

        use super::super::hub::{Hub, SystemClock};
        use super::super::layer::HubLayer;

        let hub = Hub::new(SystemClock::new());
        let live = LiveFilter::new(parsed("warn,smithay.calloop=debug"));
        let subscriber =
            tracing_subscriber::registry().with(HubLayer::new(Arc::clone(&hub)).with_filter(live));
        let log_line = |module: &'static str, text: &str| {
            tracing_log::format_trace(
                &log::Record::builder()
                    .level(log::Level::Debug)
                    .target(module)
                    .module_path_static(Some(module))
                    .args(format_args!("{text}"))
                    .build(),
            )
            .unwrap();
        };
        tracing::subscriber::with_default(subscriber, || {
            log_line("calloop::sources", "kept");
            log_line("other::thing", "dropped");
        });
        let seen: Vec<(String, String)> = hub
            .ring()
            .iter()
            .map(|r| {
                (
                    r.draft().target.as_str().to_owned(),
                    r.draft().message.clone(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [("smithay.calloop.sources".to_owned(), "kept".to_owned())]
        );
    }

    #[test]
    fn the_hint_is_the_most_verbose_level() {
        assert_eq!(parsed("warn,comp=trace").most_verbose(), LevelFilter::TRACE);
        assert_eq!(parsed("off").most_verbose(), LevelFilter::OFF);
    }

    #[test]
    fn each_change_and_reset_raises_the_generation() {
        let live = LiveFilter::new(parsed("info"));
        assert_eq!(live.current_with_generation(), (1, parsed("info")));
        live.change(&change("wm=debug")).unwrap();
        assert_eq!(live.current_with_generation(), (2, parsed("info,wm=debug")));
        live.reset();
        assert_eq!(live.current_with_generation(), (3, parsed("info")));
        // A refused change keeps the generation.
        let many: String = (0..=LIVE_TARGETS)
            .map(|n| format!("comp.t{n}=debug"))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(live.change(&change(&many)), Err(DirectiveError::TooMany));
        assert_eq!(live.current_with_generation().0, 3);
    }
}
