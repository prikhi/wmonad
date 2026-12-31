//! The control socket's wire format: one JSON object per line, decoded and
//! encoded by hand. The schema generator emits only CBOR, so nothing here
//! is generated.

use serde_json::{Map, Value, json};

use crate::log::{Change, DirectiveError, Directives, Follow};

/// The longest request line the socket reads, in bytes, without its
/// newline.
pub(crate) const MAX_LINE: usize = 16 * 1024;

/// A request a control client can send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Request {
    /// The running compositor's version.
    Version,
    /// End the session.
    Quit,
    /// The outputs and windows the compositor holds.
    DumpState,
    /// Show, change or reset the live log filter.
    LogLevel(LogLevel),
    /// Answer once nothing the WM decides is pending.
    Settled,
    /// Write the flight recorder's ring to a trace file.
    DumpTrace,
    /// The diagnostic ring, newest last, and how many it dropped.
    Errors,
    /// The records the log ring holds, and with `Follow::Live` each new
    /// one: `{"request":"log"}`, `{"request":"log","follow":true}`. A
    /// `filter`, such as `{"request":"log","follow":true,"filter":"wm.layout=trace"}`,
    /// narrows them to what it lets through.
    Log(Follow, Option<Directives>),
}

/// What a `log-level` request does to the live log filter. Each answers
/// with the filter as it is after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LogLevel {
    /// Change nothing: `{"request":"log-level"}`.
    Show,
    /// Apply these directives: `{"request":"log-level","set":"comp.input=debug"}`.
    Set(Change),
    /// Go back to the filter the compositor started with:
    /// `{"request":"log-level","reset":true}`.
    Reset,
}

/// The kinds of request, each with the name a client sends in its
/// `request` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Version,
    Quit,
    DumpState,
    LogLevel,
    Settled,
    Log,
    DumpTrace,
    Errors,
}

impl Kind {
    /// Every kind, in the order the unknown-request reply lists them.
    const ALL: [Self; 8] = [
        Self::Version,
        Self::Quit,
        Self::DumpState,
        Self::LogLevel,
        Self::Settled,
        Self::Log,
        Self::DumpTrace,
        Self::Errors,
    ];

    /// The name a client sends.
    const fn name(self) -> &'static str {
        match self {
            Self::Version => "version",
            Self::Quit => "quit",
            Self::DumpState => "dump-state",
            Self::LogLevel => "log-level",
            Self::Settled => "settled",
            Self::Log => "log",
            Self::DumpTrace => "dump-trace",
            Self::Errors => "errors",
        }
    }

    /// The fields the request takes beside `request`.
    const fn takes(self) -> &'static [&'static str] {
        match self {
            Self::LogLevel => &["set", "reset"],
            Self::Log => &["follow", "filter"],
            Self::Version
            | Self::Quit
            | Self::DumpState
            | Self::Settled
            | Self::DumpTrace
            | Self::Errors => &[],
        }
    }

    /// The kind a client names, if any.
    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// Why the compositor refused a request line or a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The line is not a JSON object with only a string `request` field.
    Malformed(String),
    /// The `request` field names no request this compositor knows.
    Unknown(String),
    /// The line is longer than `MAX_LINE`.
    TooLong,
    /// A `log-level` directive does not parse.
    Directive(DirectiveError),
    /// This many clients are connected already, the most the socket serves.
    Busy(usize),
    /// A `log` request to a compositor that keeps no log ring.
    NoLog,
    /// A `log` request whose follower could not start.
    Follower(String),
}

impl Request {
    /// Decode one request line, without its newline.
    pub(crate) fn decode(line: &[u8]) -> Result<Self, Refusal> {
        let malformed = |why: &str| Refusal::Malformed(why.to_owned());
        if line.len() > MAX_LINE {
            return Err(Refusal::TooLong);
        }
        let value: Value = serde_json::from_slice(line)
            .map_err(|err| Refusal::Malformed(format!("the line is not JSON: {err}")))?;
        let Value::Object(fields) = value else {
            return Err(malformed("a request is a JSON object"));
        };
        let name = match fields.get("request") {
            Some(Value::String(name)) => name,
            Some(_) => return Err(malformed("the request field is a string")),
            None => return Err(malformed("a request has a request field")),
        };
        let kind = Kind::named(name).ok_or_else(|| Refusal::Unknown(name.clone()))?;
        if let Some(extra) = fields
            .keys()
            .find(|key| *key != "request" && !kind.takes().contains(&key.as_str()))
        {
            return Err(Refusal::Malformed(format!(
                "{name} takes no field named {extra}"
            )));
        }
        Ok(match kind {
            Kind::Version => Self::Version,
            Kind::Quit => Self::Quit,
            Kind::DumpState => Self::DumpState,
            Kind::Settled => Self::Settled,
            Kind::DumpTrace => Self::DumpTrace,
            Kind::Errors => Self::Errors,
            Kind::Log => {
                let (how, filter) = follow(&fields)?;
                Self::Log(how, filter)
            }
            Kind::LogLevel => Self::LogLevel(log_level(&fields)?),
        })
    }
}

/// The `log` request's follow and filter, from its `follow` and `filter`
/// fields. A target the filter does not name is not shown.
fn follow(fields: &Map<String, Value>) -> Result<(Follow, Option<Directives>), Refusal> {
    let malformed = |why: &str| Refusal::Malformed(why.to_owned());
    let stays = match fields.get("follow") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err(malformed("follow is true or false")),
    };
    let filter = match fields.get("filter") {
        None => None,
        Some(Value::String(text)) => Some(
            text.parse::<Change>()
                .map_err(Refusal::Directive)?
                .interest(),
        ),
        Some(_) => {
            return Err(malformed(
                "filter is a string of directives, such as wm.layout=trace",
            ));
        }
    };
    let how = if stays { Follow::Live } else { Follow::Ring };
    Ok((how, filter))
}

/// The `log-level` request's change, from its `set` or `reset` field.
fn log_level(fields: &Map<String, Value>) -> Result<LogLevel, Refusal> {
    let malformed = |why: &str| Refusal::Malformed(why.to_owned());
    match (fields.get("set"), fields.get("reset")) {
        (None, None) => Ok(LogLevel::Show),
        (Some(Value::String(text)), None) => {
            text.parse().map(LogLevel::Set).map_err(Refusal::Directive)
        }
        (Some(_), None) => Err(malformed(
            "set is a string of directives, such as comp.input=debug",
        )),
        (None, Some(Value::Bool(true))) => Ok(LogLevel::Reset),
        (None, Some(_)) => Err(malformed("reset is true")),
        (Some(_), Some(_)) => Err(malformed("log-level takes set or reset, not both")),
    }
}

impl Refusal {
    /// The error reply for this refusal.
    pub(crate) fn reply(&self) -> Value {
        match self {
            Self::Malformed(message) => json!({"error": "malformed", "message": message}),
            Self::Unknown(name) => {
                json!({
                    "error": "unknown-request",
                    "request": name,
                    "message": format!("the requests are: {}", Kind::ALL.map(Kind::name).join(", ")),
                })
            }
            Self::Directive(err) => json!({"error": "directive", "message": err.to_string()}),
            Self::TooLong => json!({
                "error": "too-long",
                "message": format!("a request line has at most {MAX_LINE} bytes"),
            }),
            Self::NoLog => json!({
                "error": "no-log",
                "message": "this compositor keeps no log ring",
            }),
            Self::Follower(why) => json!({
                "error": "follower",
                "message": format!("could not start a log follower: {why}"),
            }),
            Self::Busy(limit) => json!({
                "error": "busy",
                "message": format!(
                    "{limit} control clients are connected, the most the compositor \
                     serves. Close one, or try again."
                ),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_matches, assert_some, hint};
    use tracing::level_filters::LevelFilter;

    use super::*;

    fn decode(line: &str) -> Result<Request, Refusal> {
        Request::decode(line.as_bytes())
    }

    /// The line was refused as malformed.
    #[track_caller]
    fn assert_malformed(result: &Result<Request, Refusal>) {
        assert_matches!(
            "the request decoded from the line",
            result,
            Err(Refusal::Malformed(_))
        );
    }

    #[test]
    fn each_kind_is_found_by_its_own_name_and_no_two_share_one() {
        for kind in Kind::ALL {
            assert_eq!(Kind::named(kind.name()), Some(kind));
        }
        let mut names = Kind::ALL.map(Kind::name).to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Kind::ALL.len());
    }

    #[test]
    fn all_holds_every_kind() {
        // A new kind does not compile here until this match names it, and
        // then the count it gives must grow with ALL.
        let kinds = |kind: Kind| match kind {
            Kind::Version
            | Kind::Quit
            | Kind::DumpState
            | Kind::LogLevel
            | Kind::Settled
            | Kind::Log
            | Kind::DumpTrace
            | Kind::Errors => 8,
        };
        assert_eq!(Kind::ALL.len(), kinds(Kind::Version));
    }

    #[test]
    fn every_request_decodes_by_its_name() {
        assert_eq!(decode(r#"{"request":"version"}"#), Ok(Request::Version));
        assert_eq!(decode(r#"{"request":"quit"}"#), Ok(Request::Quit));
        assert_eq!(
            decode(r#"{"request":"dump-state"}"#),
            Ok(Request::DumpState)
        );
        assert_eq!(decode(r#"{"request":"settled"}"#), Ok(Request::Settled));
        assert_eq!(decode(r#"{"request":"errors"}"#), Ok(Request::Errors));
        assert_eq!(
            decode(r#"{"request":"dump-trace"}"#),
            Ok(Request::DumpTrace)
        );
        assert_eq!(
            decode(r#"{"request":"log"}"#),
            Ok(Request::Log(Follow::Ring, None))
        );
    }

    #[test]
    fn log_takes_follow_as_true_or_false() {
        assert_eq!(
            decode(r#"{"request":"log","follow":true}"#),
            Ok(Request::Log(Follow::Live, None))
        );
        assert_eq!(
            decode(r#"{"request":"log","follow":false}"#),
            Ok(Request::Log(Follow::Ring, None))
        );
        assert_malformed(&decode(r#"{"request":"log","follow":"yes"}"#));
        assert_malformed(&decode(r#"{"request":"log","last":3}"#));
    }

    #[test]
    fn a_follower_takes_a_filter_of_its_own() {
        let named = assert_matches!(
            "the request decoded from a follow with a filter",
            decode(r#"{"request":"log","follow":true,"filter":"wm.layout=trace"}"#),
            Ok(Request::Log(Follow::Live, Some(directives))) => directives
        );
        assert_eq!(named.level_for("wm.layout.tall"), LevelFilter::TRACE);
        // A target it does not name adds nothing.
        assert_eq!(named.level_for("comp"), LevelFilter::OFF);
        // A default it names counts.
        let with_default = assert_matches!(
            "the request decoded from a follow with a default",
            decode(r#"{"request":"log","follow":true,"filter":"debug"}"#),
            Ok(Request::Log(Follow::Live, Some(directives))) => directives
        );
        assert_eq!(with_default.level_for("comp"), LevelFilter::DEBUG);
    }

    #[test]
    fn a_filter_narrows_the_ring_too_and_needs_good_directives() {
        assert_matches!(
            "the request decoded from a ring with a filter",
            decode(r#"{"request":"log","filter":"wm=trace"}"#),
            Ok(Request::Log(Follow::Ring, Some(_)))
        );
        assert_malformed(&decode(r#"{"request":"log","follow":true,"filter":3}"#));
        assert_matches!(
            "the request decoded from a follower's regex filter",
            decode(r#"{"request":"log","follow":true,"filter":"wm.*=trace"}"#),
            Err(Refusal::Directive(DirectiveError::Pattern { .. }))
        );
    }

    #[test]
    fn log_level_shows_sets_or_resets() {
        assert_eq!(
            decode(r#"{"request":"log-level"}"#),
            Ok(Request::LogLevel(LogLevel::Show))
        );
        assert_eq!(
            decode(r#"{"request":"log-level","set":"comp.input=debug"}"#),
            Ok(Request::LogLevel(LogLevel::Set(
                "comp.input=debug".parse().unwrap()
            )))
        );
        assert_eq!(
            decode(r#"{"request":"log-level","reset":true}"#),
            Ok(Request::LogLevel(LogLevel::Reset))
        );
        assert_malformed(&decode(
            r#"{"request":"log-level","set":"debug","reset":true}"#,
        ));
        assert_malformed(&decode(r#"{"request":"log-level","reset":false}"#));
        assert_malformed(&decode(r#"{"request":"log-level","set":3}"#));
        assert_malformed(&decode(r#"{"request":"log-level","level":"debug"}"#));
        assert_malformed(&decode(r#"{"request":"version","set":"debug"}"#));
    }

    #[test]
    fn a_regex_directive_is_a_directive_error_not_a_no_op() {
        let refused = decode(r#"{"request":"log-level","set":"wmonad_comp::input=debug"}"#);
        let refusal = assert_matches!(
            "the request decoded from a regex directive",
            refused,
            Err(refusal @ Refusal::Directive(DirectiveError::Pattern { .. })) => refusal
        );
        let reply = refusal.reply();
        assert_eq!(reply["error"], "directive");
        let message = assert_some(
            &hint!("the message, as text, of the reply").with(&reply),
            reply.get("message").and_then(Value::as_str),
        );
        assert_contains!("the reply's message", "wmonad_comp::input", message);
    }

    #[test]
    fn spaces_around_the_json_are_allowed() {
        assert_eq!(
            decode(r#"  { "request" : "version" }  "#),
            Ok(Request::Version)
        );
    }

    #[test]
    fn a_line_that_is_not_json_is_malformed() {
        assert_malformed(&decode("version"));
        assert_malformed(&decode(r#"{"request":"version""#));
        assert_malformed(&Request::decode(b"\xff\xfe"));
    }

    #[test]
    fn a_request_is_an_object_with_a_string_name() {
        assert_malformed(&decode(r#"["version"]"#));
        assert_malformed(&decode(r#"{"request":7}"#));
        assert_malformed(&decode(r#"{"name":"version"}"#));
    }

    #[test]
    fn an_extra_field_is_malformed() {
        assert_malformed(&decode(r#"{"request":"version","all":true}"#));
    }

    #[test]
    fn an_unknown_name_is_named_in_the_refusal() {
        assert_eq!(
            decode(r#"{"request":"exec"}"#),
            Err(Refusal::Unknown("exec".to_owned()))
        );
    }

    #[test]
    fn the_longest_line_is_read_and_a_longer_one_refused() {
        let pad = |len: usize| {
            let head = r#"{"request":"version"}"#;
            format!("{head}{}", " ".repeat(len - head.len()))
        };
        assert_eq!(decode(&pad(MAX_LINE)), Ok(Request::Version));
        assert_eq!(decode(&pad(MAX_LINE + 1)), Err(Refusal::TooLong));
    }

    #[test]
    fn an_unknown_request_reply_lists_the_known_ones() {
        let reply = Refusal::Unknown("exec".to_owned()).reply();
        assert_eq!(reply["error"], "unknown-request");
        assert_eq!(reply["request"], "exec");
        let message = reply["message"].as_str().unwrap_or_default();
        assert_contains!(
            "the message of the reply to an unknown request",
            "version, quit, dump-state",
            message
        );
    }

    #[test]
    fn refusals_reply_with_their_error_kind() {
        assert_eq!(
            Refusal::Malformed("x".to_owned()).reply()["error"],
            "malformed"
        );
        assert_eq!(Refusal::TooLong.reply()["error"], "too-long");
        assert_eq!(Refusal::Busy(128).reply()["error"], "busy");
        assert_eq!(Refusal::NoLog.reply()["error"], "no-log");
        assert_eq!(
            Refusal::Follower("x".to_owned()).reply()["error"],
            "follower"
        );
    }
}
