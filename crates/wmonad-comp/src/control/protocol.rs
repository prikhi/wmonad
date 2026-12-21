//! The control socket's wire format: one JSON object per line, decoded and
//! encoded by hand. The schema generator emits only CBOR, so nothing here
//! is generated.

use serde_json::{Value, json};

/// The longest request line the socket reads, in bytes, without its
/// newline.
pub(crate) const MAX_LINE: usize = 16 * 1024;

/// A request a control client can send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Request {
    /// The running compositor's version.
    Version,
    /// End the session.
    Quit,
    /// The outputs and windows the compositor holds.
    DumpState,
}

/// Every request, by the name a client sends in its `request` field.
const REQUESTS: [(&str, Request); 3] = [
    ("version", Request::Version),
    ("quit", Request::Quit),
    ("dump-state", Request::DumpState),
];

/// Why the compositor refused a request line or a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The line is not a JSON object with only a string `request` field.
    Malformed(String),
    /// The `request` field names no request this compositor knows.
    Unknown(String),
    /// The line is longer than `MAX_LINE`.
    TooLong,
    /// This many clients are connected already, the most the socket serves.
    Busy(usize),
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
        let request = REQUESTS
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, request)| *request)
            .ok_or_else(|| Refusal::Unknown(name.clone()))?;
        fields
            .keys()
            .find(|key| *key != "request")
            .map_or(Ok(request), |extra| {
                Err(Refusal::Malformed(format!(
                    "{name} takes no field named {extra}"
                )))
            })
    }
}

impl Refusal {
    /// The error reply for this refusal.
    pub(crate) fn reply(&self) -> Value {
        match self {
            Self::Malformed(message) => json!({"error": "malformed", "message": message}),
            Self::Unknown(name) => {
                let known: Vec<&str> = REQUESTS.iter().map(|(known, _)| *known).collect();
                json!({
                    "error": "unknown-request",
                    "request": name,
                    "message": format!("the requests are: {}", known.join(", ")),
                })
            }
            Self::TooLong => json!({
                "error": "too-long",
                "message": format!("a request line has at most {MAX_LINE} bytes"),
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
    use super::*;

    fn decode(line: &str) -> Result<Request, Refusal> {
        Request::decode(line.as_bytes())
    }

    fn is_malformed(result: &Result<Request, Refusal>) -> bool {
        matches!(result, Err(Refusal::Malformed(_)))
    }

    #[test]
    fn every_request_decodes_by_its_name() {
        assert_eq!(decode(r#"{"request":"version"}"#), Ok(Request::Version));
        assert_eq!(decode(r#"{"request":"quit"}"#), Ok(Request::Quit));
        assert_eq!(
            decode(r#"{"request":"dump-state"}"#),
            Ok(Request::DumpState)
        );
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
        assert!(is_malformed(&decode("version")));
        assert!(is_malformed(&decode(r#"{"request":"version""#)));
        assert!(is_malformed(&Request::decode(b"\xff\xfe")));
    }

    #[test]
    fn a_request_is_an_object_with_a_string_name() {
        assert!(is_malformed(&decode(r#"["version"]"#)));
        assert!(is_malformed(&decode(r#"{"request":7}"#)));
        assert!(is_malformed(&decode(r#"{"name":"version"}"#)));
    }

    #[test]
    fn an_extra_field_is_malformed() {
        assert!(is_malformed(&decode(r#"{"request":"version","all":true}"#)));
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
        assert!(message.contains("version, quit, dump-state"), "{message}");
    }

    #[test]
    fn refusals_reply_with_their_error_kind() {
        assert_eq!(
            Refusal::Malformed("x".to_owned()).reply()["error"],
            "malformed"
        );
        assert_eq!(Refusal::TooLong.reply()["error"], "too-long");
        assert_eq!(Refusal::Busy(128).reply()["error"], "busy");
    }
}
