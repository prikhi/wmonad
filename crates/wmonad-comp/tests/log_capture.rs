//! The shared capture filters records as the compositor does: by dotted
//! target, whole segments, the most specific directive first. It is a test
//! binary of its own, for the reason `control_log.rs` gives.

use wmonad_comp::log::Level;
use wmonad_test_support::log::capture;

/// A module whose records get a target of their own,
/// `smithay.log_capture.chatty`, as a crate that is not wmonad's does.
mod chatty {
    pub(crate) fn log() {
        tracing::debug!("chatty detail");
    }
}

/// The level, target and message of each record `filter` lets through.
#[track_caller]
fn seen(filter: &str) -> Vec<(Level, String, String)> {
    capture(filter, || {
        chatty::log();
        tracing::debug!("quiet detail");
        tracing::warn!("quiet warning");
    })
    .iter()
    .map(|record| {
        let draft = record.draft();
        (draft.level, draft.target.to_string(), draft.message.clone())
    })
    .collect()
}

#[test]
fn a_capture_filters_by_dotted_target() {
    let record =
        |level, target: &str, message: &str| (level, target.to_owned(), message.to_owned());
    let warning = record(Level::Warn, "smithay.log_capture", "quiet warning");
    assert_eq!(
        seen("warn,smithay.log_capture.chatty=debug"),
        [
            record(Level::Debug, "smithay.log_capture.chatty", "chatty detail"),
            warning.clone(),
        ]
    );
    // Positive control: without the directive for its target, the chatty
    // record is held back too.
    assert_eq!(seen("warn"), [warning]);
}
