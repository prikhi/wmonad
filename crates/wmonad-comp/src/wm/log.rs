//! The compositor's half of the `log` family with a joined WM
//! (`docs/architecture.md`, section 4.5; `docs/agents/logging.md`): the
//! filter the WM is sent, and the WM's records, merged into the hub.
//!
//! The WM gets the live filter's default and its directives for `wm` and
//! `user` targets, the only roots its records have, under the generation
//! the caller gives it. Each record of a batch becomes a record of the WM
//! in the hub, whatever filter generation it was made under: the WM
//! filtered it already. A target outside `wm` and `user`, one that is no target, or
//! `wm.stderr`, which only the WM's captured stderr has, comes in as `wm`,
//! with the target it had as a field, so no record is lost to a WM's
//! mistake and none poses as another source.

use std::borrow::Cow;

use tracing::level_filters::LevelFilter;
use wmonad_proto::generated::log::{
    Level as WireLevel, LogBatch, LogDirective, LogFilterSet, LogRecord as WireRecord, LogValue,
    Threshold,
};

use crate::log::{Directives, Draft, Level, Location, Target, Value};

/// The roots a WM's records have.
const WM_ROOTS: [&str; 2] = ["wm", "user"];

/// The target of the WM's captured stderr, which no record of the WM may
/// have.
pub(crate) const STDERR_TARGET: &str = "wm.stderr";

/// The field that keeps a target the WM may not use.
pub const BAD_TARGET_FIELD: &str = "wm_target";

/// The filter to send the WM: the default and the `wm` and `user`
/// directives of `directives`, as generation `generation`.
#[must_use]
pub fn filter_set(generation: u64, directives: &Directives) -> LogFilterSet {
    LogFilterSet {
        filter_generation: generation,
        default: threshold(directives.default_level()),
        directives: directives
            .targets()
            .iter()
            .filter(|(target, _)| under_wm_roots(target.as_str()))
            .map(|(target, level)| LogDirective {
                target: target.as_str().to_owned(),
                threshold: threshold(*level),
            })
            .collect(),
    }
}

/// Whether `directives` let a record of the WM through above `most`.
///
/// That is a `wm` or `user` target whose level is above it, by its own
/// directive, one above it, or the default. A directive for another root
/// never matters.
#[must_use]
pub fn wm_above(directives: &Directives, most: LevelFilter) -> bool {
    WM_ROOTS
        .iter()
        .any(|root| directives.level_for(root) > most)
        || directives
            .targets()
            .iter()
            .any(|(target, level)| under_wm_roots(target.as_str()) && *level > most)
}

/// The WM's records of `batch`, as drafts for the hub, oldest first, and
/// how many of them had a target the WM may not use.
#[must_use]
pub fn drafts(batch: LogBatch) -> (Vec<Draft>, usize) {
    let mut bad = 0;
    let drafts = batch
        .records
        .into_iter()
        .map(|record| {
            let (draft, ok) = draft(record);
            if !ok {
                bad += 1;
            }
            draft
        })
        .collect();
    (drafts, bad)
}

/// The compositor's warnings about a batch: one for the `dropped` records
/// the WM's queue had no room for, and one for the `bad` records whose
/// target the WM may not use, each when there were any.
#[must_use]
pub fn warnings(dropped: u64, bad: usize) -> Vec<Draft> {
    let mut out = Vec::new();
    if dropped > 0 {
        let mut draft = Draft::new(
            Level::Warn,
            comp_target(),
            "the WM dropped log records: its queue was full, or a record was too big to send even cut".to_owned(),
        );
        draft
            .fields
            .push(("dropped".to_owned(), Value::Uint(dropped)));
        out.push(draft);
    }
    if bad > 0 {
        let mut draft = Draft::new(
            Level::Warn,
            comp_target(),
            format!(
                "the WM logged under targets outside wm and user; they show under wm with {BAD_TARGET_FIELD}"
            ),
        );
        draft.fields.push((
            "records".to_owned(),
            Value::Uint(u64::try_from(bad).unwrap_or(u64::MAX)),
        ));
        out.push(draft);
    }
    out
}

/// The target of the compositor's own records about the WM's log.
fn comp_target() -> Target {
    Target::from_module_path(module_path!())
}

/// One record as a draft, and whether its target was one the WM may use.
fn draft(record: WireRecord) -> (Draft, bool) {
    let checked = Target::new(record.target.clone())
        .ok()
        .filter(|target| under_wm_roots(target.as_str()) && !under(STDERR_TARGET, target.as_str()));
    let ok = checked.is_some();
    let target = checked.unwrap_or_else(wm_target);
    let mut out = Draft::new(level(record.level), target, record.message);
    if !ok {
        out.fields
            .push((BAD_TARGET_FIELD.to_owned(), Value::Text(record.target)));
    }
    out.fields.extend(
        record
            .fields
            .into_iter()
            .map(|field| (field.name, value(field.value))),
    );
    out.event = record.event;
    out.windows = record.windows;
    out.location = record.location.map(|location| Location {
        file: Cow::Owned(location.file),
        line: location.line,
    });
    (out, ok)
}

/// The target `wm`, which every target the WM may use is under.
fn wm_target() -> Target {
    Target::new("wm").unwrap_or_else(|_| Target::from_module_path("wmonad_comp::wm"))
}

/// Whether `target` is `wm`, `user` or below one of them.
fn under_wm_roots(target: &str) -> bool {
    WM_ROOTS.contains(&target.split('.').next().unwrap_or_default())
}

/// Whether `target` is `parent` or below it, by whole segments.
fn under(parent: &str, target: &str) -> bool {
    target
        .strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

const fn level(level: WireLevel) -> Level {
    match level {
        WireLevel::Error => Level::Error,
        WireLevel::Warn => Level::Warn,
        WireLevel::Info => Level::Info,
        WireLevel::Debug => Level::Debug,
        WireLevel::Trace => Level::Trace,
    }
}

fn value(value: LogValue) -> Value {
    match value {
        LogValue::Text(text) => Value::Text(text),
        LogValue::Int(int) => Value::Int(int),
        LogValue::Uint(uint) => Value::Uint(uint),
        LogValue::Flag(flag) => Value::Bool(flag),
    }
}

const fn threshold(level: LevelFilter) -> Threshold {
    match level {
        LevelFilter::OFF => Threshold::Off,
        LevelFilter::ERROR => Threshold::Error,
        LevelFilter::WARN => Threshold::Warn,
        LevelFilter::INFO => Threshold::Info,
        LevelFilter::DEBUG => Threshold::Debug,
        _ => Threshold::Trace,
    }
}

#[cfg(test)]
mod tests {
    use wmonad_proto::generated::log::{LogField, LogLocation};

    use super::*;

    #[track_caller]
    fn parsed(text: &str) -> Directives {
        text.parse().expect("the directives parse")
    }

    fn record(target: &str) -> WireRecord {
        WireRecord {
            level: WireLevel::Debug,
            target: target.to_owned(),
            message: "laid out".to_owned(),
            fields: vec![
                LogField {
                    name: "windows".to_owned(),
                    value: LogValue::Uint(3),
                },
                LogField {
                    name: "layout".to_owned(),
                    value: LogValue::Text("tall".to_owned()),
                },
                LogField {
                    name: "delta".to_owned(),
                    value: LogValue::Int(-1),
                },
                LogField {
                    name: "mirrored".to_owned(),
                    value: LogValue::Flag(true),
                },
            ],
            event: Some(7),
            windows: vec![1, 2],
            location: Some(LogLocation {
                file: "src/WMonad/Layout.hs".to_owned(),
                line: 42,
            }),
        }
    }

    fn batch(records: Vec<WireRecord>) -> LogBatch {
        LogBatch {
            records,
            dropped: 0,
            filter_generation: 1,
        }
    }

    #[test]
    fn the_wm_gets_the_default_and_its_own_directives() {
        let set = filter_set(
            3,
            &parsed("warn,comp.input=debug,wm.layout=trace,user=off,smithay=error"),
        );
        assert_eq!(
            set,
            LogFilterSet {
                filter_generation: 3,
                default: Threshold::Warn,
                directives: vec![
                    LogDirective {
                        target: "wm.layout".to_owned(),
                        threshold: Threshold::Trace,
                    },
                    LogDirective {
                        target: "user".to_owned(),
                        threshold: Threshold::Off,
                    },
                ],
            }
        );
    }

    #[test]
    fn only_the_wms_own_levels_decide_whether_it_logs_above_a_level() {
        for (text, above) in [
            ("debug", true),
            ("info,wm.layout=debug", true),
            ("info,user.mine=trace", true),
            ("warn,wm=debug", true),
            // Positive controls: the WM's roots at info or quieter.
            ("info", false),
            ("debug,wm=info,user=info", false),
            ("trace,wm=warn,user=off,comp=trace,smithay=trace", false),
        ] {
            assert_eq!(wm_above(&parsed(text), LevelFilter::INFO), above, "{text}");
        }
    }

    #[test]
    fn each_level_maps_to_its_threshold() {
        for (text, wanted) in [
            ("off", Threshold::Off),
            ("error", Threshold::Error),
            ("warn", Threshold::Warn),
            ("info", Threshold::Info),
            ("debug", Threshold::Debug),
            ("trace", Threshold::Trace),
        ] {
            assert_eq!(filter_set(1, &parsed(text)).default, wanted, "{text}");
        }
    }

    #[test]
    fn a_record_keeps_its_level_target_fields_and_place() {
        let (drafts, bad) = drafts(batch(vec![record("wm.layout.tall")]));
        assert_eq!(bad, 0);
        let mut wanted = Draft::new(
            Level::Debug,
            Target::new("wm.layout.tall").expect("a target"),
            "laid out".to_owned(),
        );
        wanted.fields = vec![
            ("windows".to_owned(), Value::Uint(3)),
            ("layout".to_owned(), Value::Text("tall".to_owned())),
            ("delta".to_owned(), Value::Int(-1)),
            ("mirrored".to_owned(), Value::Bool(true)),
        ];
        wanted.event = Some(7);
        wanted.windows = vec![1, 2];
        wanted.location = Some(Location {
            file: Cow::Borrowed("src/WMonad/Layout.hs"),
            line: 42,
        });
        assert_eq!(drafts, vec![wanted]);
    }

    #[test]
    fn each_level_maps_from_the_wire() {
        for (wire, wanted) in [
            (WireLevel::Error, Level::Error),
            (WireLevel::Warn, Level::Warn),
            (WireLevel::Info, Level::Info),
            (WireLevel::Debug, Level::Debug),
            (WireLevel::Trace, Level::Trace),
        ] {
            let mut one = record("user");
            one.level = wire;
            assert_eq!(drafts(batch(vec![one])).0[0].level, wanted);
        }
    }

    #[test]
    fn a_target_outside_the_wm_roots_comes_in_as_wm() {
        // Positive control: `user.mine` is a target the WM may use.
        let (drafts, bad) = drafts(batch(vec![
            record("comp.input"),
            record("Not A Target"),
            record("user.mine"),
            record("wm.stderr"),
            record("wm.stderr.more"),
            record("wm.stderrs"),
        ]));
        assert_eq!(bad, 4);
        let targets: Vec<&str> = drafts.iter().map(|d| d.target.as_str()).collect();
        assert_eq!(targets, ["wm", "wm", "user.mine", "wm", "wm", "wm.stderrs"]);
        assert_eq!(
            drafts[0].fields[0],
            (
                BAD_TARGET_FIELD.to_owned(),
                Value::Text("comp.input".to_owned())
            )
        );
        assert_eq!(
            drafts[1].fields[0],
            (
                BAD_TARGET_FIELD.to_owned(),
                Value::Text("Not A Target".to_owned())
            )
        );
        assert_eq!(drafts[2].fields[0].0, "windows");
    }

    #[test]
    fn a_batch_warns_of_its_dropped_and_bad_records() {
        // Positive control: a clean batch warns of nothing.
        assert_eq!(warnings(0, 0), Vec::new());
        let both = warnings(3, 2);
        let shown: Vec<(&str, &str)> = both
            .iter()
            .map(|d| (d.target.as_str(), d.fields[0].0.as_str()))
            .collect();
        assert_eq!(
            shown,
            [("comp.wm.log", "dropped"), ("comp.wm.log", "records")]
        );
        assert_eq!(both[0].fields[0].1, Value::Uint(3));
        assert_eq!(both[1].fields[0].1, Value::Uint(2));
        assert!(both.iter().all(|d| d.level == Level::Warn));
        assert_eq!(warnings(1, 0).len(), 1);
        assert_eq!(warnings(0, 1)[0].fields[0].0, "records");
    }

    #[test]
    fn records_keep_their_order() {
        let mut first = record("wm.a");
        first.message = "first".to_owned();
        let mut second = record("wm.b");
        second.message = "second".to_owned();
        let messages: Vec<String> = drafts(batch(vec![first, second]))
            .0
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert_eq!(messages, ["first", "second"]);
    }
}
