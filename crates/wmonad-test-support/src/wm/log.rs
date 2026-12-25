//! The log messages of a fake WM: the records it sends and the filters it
//! is sent, built in one place so a field the schema adds changes one
//! line.

use wmonad_proto::generated::log::{Level, LogDirective, LogFilterSet, LogRecord, Threshold};

/// A record at `level` on `target` saying `message`, with no fields, no
/// event, no windows and no location. A test that needs one of those sets
/// it with `..record(..)`.
#[must_use]
pub fn record(level: Level, target: &str, message: &str) -> LogRecord {
    LogRecord {
        level,
        target: target.to_owned(),
        message: message.to_owned(),
        fields: Vec::new(),
        event: None,
        windows: Vec::new(),
        location: None,
    }
}

/// The filter of generation `generation` with `default` and one directive
/// per pair of target and threshold, in order.
#[must_use]
pub fn filter_set(
    generation: u64,
    default: Threshold,
    directives: &[(&str, Threshold)],
) -> LogFilterSet {
    LogFilterSet {
        filter_generation: generation,
        default,
        directives: directives
            .iter()
            .map(|&(target, threshold)| LogDirective {
                target: target.to_owned(),
                threshold,
            })
            .collect(),
    }
}
