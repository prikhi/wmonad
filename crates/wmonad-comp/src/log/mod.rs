//! The compositor's log hub (`docs/architecture.md`, section 9;
//! `docs/agents/logging.md`).
//!
//! One hub numbers every record from both processes and keeps the newest
//! in a ring. A `tracing` layer feeds it the compositor's events, and the
//! WM's records enter through [`Hub::record`]. Each sink gets the records
//! on its own thread: colored text on stderr, and JSON lines in the
//! session file for nested runs.

#[cfg(test)]
pub(crate) mod capture;
mod filter;
mod flood;
mod follow;
mod format;
#[cfg(test)]
mod golden;
mod hub;
mod jsonl;
mod layer;
mod live;
mod read;
mod record;
mod show;
mod sink;
mod start;
mod stderr;
mod streak;

pub use filter::{Change, DirectiveError, Directives, LIVE_TARGETS, LiveFilter};
pub use flood::{Due, FloodGuard, FloodPolicy, ResetCause};
pub use follow::{Follow, Follower};
pub use format::{TextStyle, json_line, push_escape, text_line};
pub use hub::{
    AttachError, Caps, FlushTicket, FlushTimedOut, FollowError, FollowerId, Hub, PANIC_WAIT,
    QUEUE_BYTES, QUEUE_RECORDS, RING_BYTES, RING_RECORDS, flush_on_panic,
};
pub(crate) use jsonl::state_dir;
pub use jsonl::{JsonlCaps, JsonlError, JsonlSink, KEEP_FILES, LATEST, ROTATE_BYTES, log_dir};
pub use layer::HubLayer;
pub use live::{
    Ended, Found, LogError, Note, SessionWatch, find_session, follow_sessions, show_live, show_log,
};
pub use read::{ReadError, Stored, read_line};
pub use record::{
    Draft, Level, Location, LogRecord, MESSAGE_MAX, Process, TARGET_MAX, Target, TargetError, Value,
};
pub use show::{
    LatestError, Query, ShowError, Shown, SinceError, latest_log, parse_since, show, show_latest,
};
pub use sink::{QueueCaps, Sink};
pub use start::{
    CLOSE_WAIT, DEFAULT_FILTER, LogEnv, LogTo, Logging, SessionSinks, session_sinks, start_logging,
};
pub use stderr::{StderrSink, use_color, zone_or_utc};
pub use streak::{FAILURE_QUIET, FailureStreak, FailureWake, StreakEnded, StreakLog};
