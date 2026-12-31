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
//! That is the session's filter, which the file and the other sinks keep
//! to. The log's producers make what the session's filter or a log
//! follower's lets through: the effective filter, their union. The hub
//! then gives each record to those it is for.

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
    /// The live filter, with the log followers' filters, would hold more
    /// targets than it keeps.
    #[error(
        "the session's filter and the log followers' hold at most {LIVE_TARGETS} targets together; reset it, or name fewer"
    )]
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

/// The most targets the effective filter keeps, the session's and the log
/// followers' together, so a loop of changes cannot make each callsite
/// check slower without end.
pub const LIVE_TARGETS: usize = 256;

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

impl Change {
    /// The directives of a log follower's own filter: what it names, and
    /// nothing else. With no directive that sets the default, a target it
    /// does not name adds nothing.
    #[must_use]
    pub fn interest(self) -> Directives {
        Directives {
            default: self.default.unwrap_or(LevelFilter::OFF),
            targets: self.targets,
        }
    }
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

    /// The same directives with no level more verbose than `most`: each
    /// level above it becomes `most`, and a quieter one stays.
    #[must_use]
    pub fn at_most(&self, most: LevelFilter) -> Self {
        Self {
            default: self.default.min(most),
            targets: self
                .targets
                .iter()
                .map(|(target, lvl)| (target.clone(), (*lvl).min(most)))
                .collect(),
        }
    }

    /// The most verbose level any directive allows.
    #[must_use]
    pub fn most_verbose(&self) -> LevelFilter {
        self.targets
            .iter()
            .map(|(_, lvl)| *lvl)
            .fold(self.default, LevelFilter::max)
    }

    /// Whether a record at `level` for `target` passes these directives.
    #[must_use]
    pub fn lets(&self, level: tracing::Level, target: &str) -> bool {
        level <= self.level_for(target)
    }

    /// The directives that let a record through when `self` or `other`
    /// does: for every target, the more verbose of the two levels. Each
    /// target either names gets the level both give it; a target neither
    /// names falls under one of those or under the louder default, as it
    /// did in both.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        let mut targets: Vec<(Target, LevelFilter)> = Vec::new();
        for (target, _) in self.targets.iter().chain(&other.targets) {
            if !targets.iter().any(|(known, _)| known == target) {
                let lvl = self
                    .level_for(target.as_str())
                    .max(other.level_for(target.as_str()));
                targets.push((target.clone(), lvl));
            }
        }
        Self {
            default: self.default.max(other.default),
            targets,
        }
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
/// runs, and the log followers' filters, which the hub sets. Clones share
/// one filter.
#[derive(Clone, Debug)]
pub struct LiveFilter {
    inner: Arc<RwLock<Live>>,
}

#[derive(Debug)]
struct Live {
    /// What the compositor started with, which a reset restores.
    base: Directives,
    /// What the session keeps now.
    now: Directives,
    /// The union of the log followers' own filters, if one has a filter.
    followers: Option<Directives>,
    /// What the producers make: `now`, with `followers` when there are
    /// some. Made again on each change to either.
    effective: Directives,
}

/// `now` with `followers`.
fn with_followers(now: &Directives, followers: Option<&Directives>) -> Directives {
    followers.map_or_else(|| now.clone(), |theirs| now.union(theirs))
}

/// `now` with `followers`, or a refusal when that holds more than
/// [`LIVE_TARGETS`] targets.
fn capped(now: &Directives, followers: Option<&Directives>) -> Result<Directives, DirectiveError> {
    let effective = with_followers(now, followers);
    if effective.targets.len() > LIVE_TARGETS {
        return Err(DirectiveError::TooMany);
    }
    Ok(effective)
}

impl LiveFilter {
    /// A filter that starts from `base`.
    #[must_use]
    pub fn new(base: Directives) -> Self {
        Self {
            inner: Arc::new(RwLock::new(Live {
                now: base.clone(),
                effective: base.clone(),
                followers: None,
                base,
            })),
        }
    }

    /// What the session keeps now.
    #[must_use]
    pub fn current(&self) -> Directives {
        self.inner
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .now
            .clone()
    }

    /// What the producers make now: the session's filter, with the log
    /// followers' when they have some.
    #[must_use]
    pub fn effective(&self) -> Directives {
        self.inner
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .effective
            .clone()
    }

    /// Apply `change` on top of what the session keeps now, and return the
    /// result.
    ///
    /// # Errors
    ///
    /// Refuses a change that would leave more than [`LIVE_TARGETS`]
    /// targets with the followers' filters, and keeps the filter as it
    /// was.
    pub fn change(&self, change: &Change) -> Result<Directives, DirectiveError> {
        let (now, effective) = {
            let mut live = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            let mut next = live.now.clone();
            if let Some(default) = change.default {
                next.default = default;
            }
            for (target, lvl) in &change.targets {
                next.targets.retain(|(known, _)| known != target);
                next.targets.push((target.clone(), *lvl));
            }
            live.effective = capped(&next, live.followers.as_ref())?;
            live.now = next;
            (live.now.clone(), live.effective.clone())
        };
        applied(&effective);
        Ok(now)
    }

    /// Go back to what the compositor started with, and return it.
    pub fn reset(&self) -> Directives {
        let (now, effective) = {
            let mut live = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            live.now = live.base.clone();
            // Uncapped: the base and the followers' filters are each
            // bounded, and a reset is never refused.
            live.effective = with_followers(&live.now, live.followers.as_ref());
            (live.now.clone(), live.effective.clone())
        };
        applied(&effective);
        now
    }

    /// Set the union of the log followers' own filters, as one joins.
    /// Only the hub calls this, as followers come and go.
    ///
    /// # Errors
    ///
    /// Refuses followers' filters that would leave more than
    /// [`LIVE_TARGETS`] targets with the session's, and keeps the filter
    /// as it was.
    pub(crate) fn try_set_followers(
        &self,
        followers: Option<Directives>,
    ) -> Result<(), DirectiveError> {
        let effective = {
            let mut live = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            live.effective = capped(&live.now, followers.as_ref())?;
            live.followers = followers;
            live.effective.clone()
        };
        applied(&effective);
        Ok(())
    }

    /// Whether the live filter would take `followers` as the union of the
    /// log followers' own filters, without setting it.
    ///
    /// # Errors
    ///
    /// As [`LiveFilter::try_set_followers`] would refuse them.
    pub(crate) fn fits(&self, followers: &Directives) -> Result<(), DirectiveError> {
        let live = self.inner.read().unwrap_or_else(PoisonError::into_inner);
        capped(&live.now, Some(followers)).map(drop)
    }

    /// Set the union of the log followers' own filters, `None` when no
    /// follower has one, as one leaves: never refused, since it holds no
    /// more than before. Setting the union it has changes nothing.
    pub(crate) fn set_followers(&self, followers: Option<Directives>) {
        let effective = {
            let mut live = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            // An unchanged union needs no rebuild of the callsites' cache.
            if live.followers == followers {
                return;
            }
            live.effective = with_followers(&live.now, followers.as_ref());
            live.followers = followers;
            live.effective.clone()
        };
        applied(&effective);
    }

    // This maps the target and takes the lock on every call, which is fine
    // because `callsite_enabled` caches the answer per callsite and only a
    // change asks again. A `log`-crate line is checked with its own
    // metadata first (`tracing_log`'s `dispatch_record`), so its origin
    // decides, not the bridge's `log` callsite.
    fn allows(&self, meta: &Metadata<'_>) -> bool {
        let target = Target::from_module_path(meta.module_path().unwrap_or_else(|| meta.target()));
        self.lets(*meta.level(), target.as_str())
    }

    /// Whether a producer makes a record at `level` for `target` now: the
    /// effective filter lets it through.
    #[must_use]
    pub fn lets(&self, level: tracing::Level, target: &str) -> bool {
        let live = self.inner.read().unwrap_or_else(PoisonError::into_inner);
        live.effective.lets(level, target)
    }

    /// Whether the session keeps a record at `level` for `target` now: its
    /// own filter lets it through.
    #[must_use]
    pub fn keeps(&self, level: tracing::Level, target: &str) -> bool {
        let live = self.inner.read().unwrap_or_else(PoisonError::into_inner);
        live.now.lets(level, target)
    }
}

/// Whether `meta` is one of wmonad's spans whose ids the hub gives the
/// records made inside it: `manage` and `window` (`docs/agents/logging.md`).
/// Such a span is on whatever the filter says, so every record the filter
/// lets through inside it gets its ids.
fn carries_ids(meta: &Metadata<'_>) -> bool {
    meta.is_span()
        && matches!(meta.name(), "manage" | "window")
        && meta.target().starts_with("wmonad_")
}

impl<S: Subscriber> Filter<S> for LiveFilter {
    fn enabled(&self, meta: &Metadata<'_>, _cx: &Context<'_, S>) -> bool {
        carries_ids(meta) || self.allows(meta)
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        // Each change rebuilds this cache, so a callsite asks again then.
        if carries_ids(meta) || self.allows(meta) {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    /// The most verbose level any record can pass at, and at least `info`,
    /// the level of the spans that carry ids, unless the filter lets
    /// nothing through.
    fn max_level_hint(&self) -> Option<LevelFilter> {
        let most = self
            .inner
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .effective
            .most_verbose();
        Some(if most == LevelFilter::OFF {
            most
        } else {
            most.max(LevelFilter::INFO)
        })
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

        use super::super::hub::Hub;
        use super::super::layer::HubLayer;
        use crate::clock::SystemClock;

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

        use super::super::hub::Hub;
        use super::super::layer::HubLayer;
        use crate::clock::SystemClock;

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

    /// Directives over a few short targets, so that two of them overlap.
    fn some_directives() -> impl proptest::strategy::Strategy<Value = Directives> {
        use proptest::prelude::*;
        let level = prop_oneof![
            Just(LevelFilter::OFF),
            Just(LevelFilter::ERROR),
            Just(LevelFilter::WARN),
            Just(LevelFilter::INFO),
            Just(LevelFilter::DEBUG),
            Just(LevelFilter::TRACE),
        ];
        let target = proptest::sample::select(vec![
            "comp", "comp.a", "comp.a.b", "comp.b", "wm", "wm.a", "wm.a.b",
        ]);
        (
            level.clone(),
            proptest::collection::vec((target, level), 0..5),
        )
            .prop_map(|(default, targets)| Directives {
                default,
                targets: targets
                    .into_iter()
                    .map(|(t, l)| (Target::new(t).unwrap(), l))
                    .collect(),
            })
    }

    proptest::proptest! {
        /// For every target, the union lets through the more verbose of
        /// the two levels, targets that neither names included.
        #[test]
        fn a_union_lets_through_what_either_lets_through(
            a in some_directives(),
            b in some_directives(),
        ) {
            let both = a.union(&b);
            for target in [
                "comp", "comp.a", "comp.a.b", "comp.a.b.c", "comp.ab", "comp.b",
                "comp.c", "wm", "wm.a", "wm.a.b", "wm.b", "smithay", "user.x",
            ] {
                proptest::prop_assert_eq!(
                    both.level_for(target),
                    a.level_for(target).max(b.level_for(target)),
                    "{}", target
                );
            }
        }
    }

    #[test]
    fn a_followers_interest_names_only_what_it_names() {
        assert_eq!(
            change("wm.layout=trace").interest().to_string(),
            "off,wm.layout=trace"
        );
        assert_eq!(
            change("debug,wm=trace").interest().to_string(),
            "debug,wm=trace"
        );
    }

    #[test]
    fn followers_raise_what_producers_make_but_not_what_the_session_keeps() {
        let live = LiveFilter::new(parsed("warn,comp.input=debug"));
        live.try_set_followers(Some(change("wm.layout=trace").interest()))
            .unwrap();
        assert!(live.lets(tracing::Level::TRACE, "wm.layout.tall"));
        assert!(!live.keeps(tracing::Level::TRACE, "wm.layout.tall"));
        // Positive control: what the session keeps, both make and keep.
        assert!(live.lets(tracing::Level::DEBUG, "comp.input"));
        assert!(live.keeps(tracing::Level::DEBUG, "comp.input"));
        assert_eq!(live.current().to_string(), "warn,comp.input=debug");
        assert_eq!(
            live.effective().to_string(),
            "warn,comp.input=debug,wm.layout=trace"
        );
        // A change and a reset of the session's filter keep the followers'.
        live.change(&change("error")).unwrap();
        assert_eq!(
            live.effective().to_string(),
            "error,comp.input=debug,wm.layout=trace"
        );
        live.reset();
        assert!(live.lets(tracing::Level::TRACE, "wm.layout"));
        live.set_followers(None);
        assert!(!live.lets(tracing::Level::TRACE, "wm.layout"));
        assert_eq!(live.effective(), live.current());
    }

    #[test]
    fn followers_and_the_session_keep_at_most_so_many_targets_together() {
        let many = |from: usize, count: usize| -> Change {
            change(
                &(from..from + count)
                    .map(|n| format!("wm.t{n}=trace"))
                    .collect::<Vec<_>>()
                    .join(","),
            )
        };
        let live = LiveFilter::new(parsed("info,comp.a=debug"));
        // Positive control: the followers may fill what the session leaves.
        live.try_set_followers(Some(many(0, LIVE_TARGETS - 1).interest()))
            .unwrap();
        assert_eq!(
            live.try_set_followers(Some(many(0, LIVE_TARGETS).interest())),
            Err(DirectiveError::TooMany)
        );
        // The refused followers changed nothing.
        assert!(!live.lets(tracing::Level::TRACE, &format!("wm.t{}", LIVE_TARGETS - 1)));
        assert!(live.lets(tracing::Level::TRACE, "wm.t0"));
        // A session change that would go past the most with them is refused.
        assert_eq!(
            live.change(&change("comp.b=debug")),
            Err(DirectiveError::TooMany)
        );
        assert_eq!(live.current().to_string(), "info,comp.a=debug");
    }

    #[test]
    fn the_hint_is_the_most_verbose_level() {
        assert_eq!(parsed("warn,comp=trace").most_verbose(), LevelFilter::TRACE);
        assert_eq!(parsed("off").most_verbose(), LevelFilter::OFF);
    }

    #[test]
    fn the_hint_counts_the_followers_filters() {
        let live = LiveFilter::new(parsed("warn"));
        let hint = |filter: &LiveFilter| {
            <LiveFilter as Filter<tracing_subscriber::Registry>>::max_level_hint(filter)
        };
        // At least info, the level of the spans that carry ids.
        assert_eq!(hint(&live), Some(LevelFilter::INFO));
        live.try_set_followers(Some(change("wm=trace").interest()))
            .unwrap();
        assert_eq!(hint(&live), Some(LevelFilter::TRACE));
    }

    #[test]
    fn the_hint_is_off_when_nothing_passes() {
        let live = LiveFilter::new(parsed("off"));
        assert_eq!(
            <LiveFilter as Filter<tracing_subscriber::Registry>>::max_level_hint(&live),
            Some(LevelFilter::OFF)
        );
    }

    #[test]
    fn at_most_lowers_only_the_levels_above_it() {
        assert_eq!(
            parsed("trace,wm=debug,wm.layout=warn,user=off,comp=info")
                .at_most(LevelFilter::INFO)
                .to_string(),
            "info,wm=info,wm.layout=warn,user=off,comp=info"
        );
        // Positive control: a filter at or under the most is kept whole.
        assert_eq!(
            parsed("warn,wm=error").at_most(LevelFilter::INFO),
            parsed("warn,wm=error")
        );
    }
}
