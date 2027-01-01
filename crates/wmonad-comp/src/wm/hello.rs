//! The compositor's side of the hello on the WM's socket
//! (`docs/adr/0034-the-transport-and-a-frozen-hello.md`).
//!
//! The WM speaks first: the magic, then its `Hello`, which lists each
//! protocol major it speaks with the highest minor of it. The compositor
//! decides. It agrees on the highest major both sides speak, at the lower
//! of the two highest minors, and answers with the magic, `HelloAck` and
//! `SessionStart`; with no shared major it answers with the magic and
//! `HelloRefused`. A hello that does not come as it should is a failed WM
//! start.

use std::collections::BTreeSet;

use thiserror::Error;
use wmonad_proto::EncodeError;
use wmonad_proto::frame::{self, FrameError, HELLO_CAP, MAGIC};
use wmonad_proto::generated::session::{Hello, HelloAck, HelloRefused, HelloVersion, SessionStart};
use wmonad_proto::generated::version;

/// Why the WM's hello is a failed start.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HelloError {
    /// The magic or the hello frame is not what it should be: another
    /// magic, a frame over the hello cap, a first frame that is not a
    /// `Hello`, or one that does not decode.
    #[error("the WM's hello: {0}")]
    Frame(#[from] FrameError),
    /// The hello lists no version.
    #[error("the WM's hello lists no protocol version")]
    NoVersion,
    /// The hello lists one major twice.
    #[error("the WM's hello lists protocol major {0} twice")]
    MajorTwice(u32),
}

/// The compositor's answer to a hello.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Both sides speak this version.
    Ack(HelloAck),
    /// No major is shared.
    Refused(HelloRefused),
}

/// The versions this compositor speaks: the schema's own, as `just gen`
/// derives it.
#[must_use]
pub fn ours() -> Vec<HelloVersion> {
    vec![HelloVersion {
        major: version::MAJOR,
        max_minor: version::MINOR,
    }]
}

/// The WM's hello from the start of its stream, and the bytes after it, or
/// `None` while it has not all come.
///
/// # Errors
///
/// A failed start: another magic, a hello frame that is not one, or a
/// hello that lists no version or a major twice.
pub fn read_hello(bytes: &[u8]) -> Result<Option<(Hello, &[u8])>, HelloError> {
    let Some(after_magic) = frame::take_magic(bytes)? else {
        return Ok(None);
    };
    let Some((first, rest)) = frame::take_frame(HELLO_CAP, after_magic)? else {
        return Ok(None);
    };
    let hello: Hello = first.message()?;
    if hello.versions.is_empty() {
        return Err(HelloError::NoVersion);
    }
    let mut seen = BTreeSet::new();
    for v in &hello.versions {
        if !seen.insert(v.major) {
            return Err(HelloError::MajorTwice(v.major));
        }
    }
    Ok(Some((hello, rest)))
}

/// The answer to `hello` from a compositor that speaks `ours`: the highest
/// major both lists name, at the lower of their highest minors.
///
/// A refusal names `restart`, this session's restart chord as a user
/// writes it, when one is reserved.
#[must_use]
pub fn agree(hello: &Hello, ours: &[HelloVersion], restart: Option<&str>) -> Answer {
    let shared = ours
        .iter()
        .filter_map(|o| {
            hello
                .versions
                .iter()
                .find(|w| w.major == o.major)
                .map(|w| (o.major, o.max_minor.min(w.max_minor)))
        })
        .max_by_key(|&(major, _)| major);
    match shared {
        Some((major, minor)) => Answer::Ack(HelloAck { major, minor }),
        None => Answer::Refused(HelloRefused {
            reason: refusal(hello, ours, restart),
        }),
    }
}

/// The most majors a refusal names of each side, so its reason stays far
/// below the hello cap whatever the WM lists.
const NAMED: usize = 8;

/// What a refusal's reason tells the WM to do, after the majors it names,
/// and the next step of the refused hello's diagnostic. The restart chord
/// rebuilds the config and restarts the WM. Restarting the session covers
/// an updated wmonad. The two version commands name the installed and the
/// running compositor's versions.
pub(crate) fn refusal_advice(restart: Option<&str>) -> String {
    restart.map_or_else(
        || {
            "Restart the session, which starts an updated wmonad and rebuilds the config. Compare the installed and the running compositor's versions with `wmonad version` and `wmonad msg version`."
                .to_owned()
        },
        |chord| {
            format!(
                "If wmonad was updated, restart the session; otherwise press {chord} to rebuild the config and restart the WM. Compare the installed and the running compositor's versions with `wmonad version` and `wmonad msg version`."
            )
        },
    )
}

/// What a refusal's `reason` says the two sides speak, without its advice
/// to the WM: its first sentence.
#[must_use]
pub(crate) fn mismatch_of(reason: &str) -> &str {
    reason
        .find(". ")
        .map_or(reason, |end| reason.get(..=end).unwrap_or(reason))
}

/// Why a hello was refused, naming both sides' majors and what to do next.
fn refusal(hello: &Hello, ours: &[HelloVersion], restart: Option<&str>) -> String {
    let majors = |versions: &[HelloVersion]| {
        let named: Vec<String> = versions
            .iter()
            .take(NAMED)
            .map(|v| v.major.to_string())
            .collect();
        let more = versions.len().saturating_sub(NAMED);
        if more == 0 {
            named.join(", ")
        } else {
            format!("{} and {more} more", named.join(", "))
        }
    };
    format!(
        "the WM speaks protocol major {} and this compositor speaks protocol major {}, so they share none. {}",
        majors(&hello.versions),
        majors(ours),
        refusal_advice(restart)
    )
}

/// The compositor's answer on the wire, in one write: the magic and
/// `HelloAck` with `start` after it, or the magic and `HelloRefused`.
///
/// # Errors
///
/// When a message does not encode.
pub fn answer_bytes(answer: &Answer, start: &SessionStart) -> Result<Vec<u8>, EncodeError> {
    let mut out = MAGIC.to_vec();
    match answer {
        Answer::Ack(ack) => {
            out.extend(frame::encode_frame(ack)?);
            out.extend(frame::encode_frame(start)?);
        }
        Answer::Refused(refused) => out.extend(frame::encode_frame(refused)?),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use test_assert::bytes::{hex, unhex};
    use test_assert::{
        assert_contains, assert_matches, assert_not_contains, assert_ok, assert_some, hint,
    };
    use wmonad_test_support::wm::{FakeWm, session_start, version};

    use super::*;

    fn hello(versions: Vec<HelloVersion>) -> Hello {
        Hello {
            versions,
            build: None,
        }
    }

    #[test]
    fn the_highest_shared_major_at_the_lower_minor_is_agreed() {
        let ours = [version(1, 4), version(2, 1)];
        let ack = |major, minor| Answer::Ack(HelloAck { major, minor });
        assert_eq!(agree(&hello(vec![version(1, 2)]), &ours, None), ack(1, 2));
        assert_eq!(agree(&hello(vec![version(1, 9)]), &ours, None), ack(1, 4));
        assert_eq!(
            agree(&hello(vec![version(2, 0), version(1, 9)]), &ours, None),
            ack(2, 0)
        );
        assert_eq!(
            agree(&hello(vec![version(1, 9), version(3, 0)]), &ours, None),
            ack(1, 4)
        );
    }

    #[test]
    fn no_shared_major_is_refused_naming_both_sides_and_the_restart_chord() {
        let refused = assert_matches!(
            "the answer to a hello that shares no major",
            agree(
                &hello(vec![version(2, 0), version(3, 1)]),
                &[version(1, 0)],
                Some("alt+q")
            ),
            Answer::Refused(refused) => refused
        );
        assert_contains!(
            "the refusal's reason",
            "the WM speaks protocol major 2, 3 and this compositor speaks protocol major 1",
            &refused.reason
        );
        assert_contains!(
            "the refusal's reason",
            "If wmonad was updated, restart the session; otherwise press alt+q",
            &refused.reason
        );
        assert_contains!(
            "the refusal's reason",
            "`wmonad version` and `wmonad msg version`",
            &refused.reason
        );
        assert_contains!(
            "the refusal's reason",
            "installed and the running compositor's versions",
            &refused.reason
        );
        assert_not_contains!("the refusal's reason", "wmonad doctor", &refused.reason);
        assert_not_contains!("the refusal's reason", "wmonad build", &refused.reason);
    }

    #[test]
    fn a_refusal_with_no_restart_chord_tells_the_user_to_restart_the_session() {
        let refused = assert_matches!(
            "the answer to a hello that shares no major with no restart chord",
            agree(&hello(vec![version(2, 0)]), &[version(1, 0)], None),
            Answer::Refused(refused) => refused
        );
        assert_contains!(
            "the refusal's reason",
            "Restart the session, which starts an updated wmonad and rebuilds the config",
            &refused.reason
        );
        assert_contains!(
            "the refusal's reason",
            "`wmonad version` and `wmonad msg version`",
            &refused.reason
        );
        assert_not_contains!("the refusal's reason", "wmonad doctor", &refused.reason);
    }

    #[test]
    fn a_refusals_mismatch_is_its_reason_without_the_advice() {
        let refused = assert_matches!(
            "the answer to a hello that shares no major",
            agree(&hello(vec![version(2, 0)]), &[version(1, 0)], Some("alt+q")),
            Answer::Refused(refused) => refused
        );
        assert_eq!(
            mismatch_of(&refused.reason),
            "the WM speaks protocol major 2 and this compositor speaks protocol major 1, so they share none."
        );
        // A reason without the advice is its own mismatch.
        assert_eq!(mismatch_of("no shared major."), "no shared major.");
    }

    #[test]
    fn a_refusal_names_at_most_eight_majors_of_a_side() {
        let many: Vec<HelloVersion> = (2..=20).map(|major| version(major, 0)).collect();
        let refused = assert_matches!(
            "the answer to a hello of nineteen majors that shares none",
            agree(&hello(many), &[version(1, 0)], None),
            Answer::Refused(refused) => refused
        );
        assert_contains!(
            "the refusal's reason",
            "major 2, 3, 4, 5, 6, 7, 8, 9 and 11 more and",
            &refused.reason
        );
    }

    #[test]
    fn a_whole_hello_is_read_and_a_part_waits() {
        let sent = hello(vec![version(1, 0)]);
        let mut bytes = FakeWm::hello_bytes(vec![version(1, 0)]);
        bytes.extend(b"after");
        let whole = assert_ok!("the hello read from all its bytes", read_hello(&bytes));
        let (read, rest) = assert_some!("the hello read from all its bytes", whole);
        assert_eq!((read, rest), (sent, b"after".as_slice()));
        for end in 0..bytes.len() - 5 {
            let part = assert_ok(
                &hint!("the hello read from a part of its bytes").with(format!("{end} bytes")),
                read_hello(&bytes[..end]),
            );
            assert_eq!(part, None, "{end} bytes");
        }
    }

    #[test]
    fn a_hello_that_is_not_one_is_a_failed_start() {
        assert_eq!(
            read_hello(&FakeWm::hello_bytes(Vec::new())),
            Err(HelloError::NoVersion)
        );
        assert_eq!(
            read_hello(&FakeWm::hello_bytes(vec![version(1, 0), version(1, 2)])),
            Err(HelloError::MajorTwice(1))
        );
        assert_matches!(
            "the hello read from another magic",
            read_hello(b"wmnx"),
            Err(HelloError::Frame(FrameError::BadMagic(_)))
        );
        let mut ack = MAGIC.to_vec();
        ack.extend(frame::encode_frame(&HelloAck { major: 1, minor: 0 }).unwrap());
        assert_matches!(
            "the hello read from an ack's frame",
            read_hello(&ack),
            Err(HelloError::Frame(FrameError::WrongType {
                expected: 1,
                found: 2
            }))
        );
        let mut huge = MAGIC.to_vec();
        huge.extend((HELLO_CAP + 1).to_be_bytes());
        assert_matches!(
            "the hello read from a length over the cap",
            read_hello(&huge),
            Err(HelloError::Frame(FrameError::OverCap { .. }))
        );
    }

    /// The WM's hello and the compositor's answers, as the Haskell
    /// runtime's tests (`HelloTest`) hold them, so both sides write and
    /// read the same bytes. Each was worked out by hand from RFC 8949.
    #[test]
    fn the_hello_and_its_answers_are_these_bytes() {
        // The magic, then a frame of 10 bytes: [1, {1: [{1: 1, 2: 0}]}].
        let hello_hex = "776d6e640000000a8201a10181a201010200";
        let sent = hello(vec![version(1, 0)]);
        assert_eq!(hex(&FakeWm::hello_bytes(vec![version(1, 0)])), hello_hex);
        let frozen = unhex(hello_hex);
        let read = assert_ok!("the hello read from its frozen bytes", read_hello(&frozen));
        assert_eq!(read.map(|(h, _)| h), Some(sent));
        // The magic, [2, {1: 1, 2: 0}], then [4, {1: 7, 2: 1, 3: {1: true,
        // 2: false}, 4: {1: 2000, 2: 1766000000000}}].
        let ack = assert_ok!(
            "the bytes of an ack and its session start",
            answer_bytes(
                &Answer::Ack(HelloAck { major: 1, minor: 0 }),
                &session_start()
            )
        );
        assert_eq!(
            hex(&ack),
            concat!(
                "776d6e64",
                "00000007",
                "8202a201010200",
                "0000001d",
                "8204a40107020103a201f502f404a2011907d0021b0000019b2dcd7c00",
            )
        );
        // The magic, then [3, {1: "no"}]; no session start follows.
        let refused = Answer::Refused(HelloRefused {
            reason: "no".to_owned(),
        });
        let refusal = assert_ok!(
            "the bytes of a refusal",
            answer_bytes(&refused, &session_start())
        );
        assert_eq!(hex(&refusal), "776d6e64000000078203a101626e6f");
    }
}
