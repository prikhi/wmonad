//! The shared test vectors' checks (ADR 0007): each message's vector
//! decodes, from the bytes a reader is given and from the expected bytes,
//! to the same value, which encodes to the expected bytes exactly; and the
//! frame reader takes each invalid frame as its name says: it waits on one
//! cut short, reads one of an unknown type for the session to refuse
//! (`wmonad-comp`'s session ends on it), and refuses one over the cap. `crate::vectors` holds the
//! table `just gen` writes from `protocol/vectors/`.

use std::fmt::Debug;

use test_assert::bytes::unhex;
use test_assert::{
    assert_all, assert_err, assert_len, assert_matches, assert_not_elem, assert_ok, assert_one,
    assert_that, hint,
};

use crate::frame::{self, FrameError};
use crate::generated::session::FRAME_CAP;
use crate::vectors::{FRAME_TYPES, INVALID, UNKNOWN_TYPE, VALID};
use crate::wire::Message;

/// One message's vector.
pub(crate) struct Valid {
    /// Its file under `protocol/vectors/`, without `.cbor`.
    pub(crate) path: &'static str,
    /// The bytes a reader is given, as hex.
    pub(crate) given: &'static str,
    /// The canonical bytes of what they must decode to, as hex.
    pub(crate) expected: &'static str,
    /// Its check, for its message's type.
    pub(crate) check: fn(&[u8], &[u8]) -> Result<(), String>,
}

/// One invalid frame.
pub(crate) struct Invalid {
    /// How a reader must refuse it: `truncated`, `unknown-type` or
    /// `over-cap`.
    pub(crate) name: &'static str,
    /// The bytes after the magic, as hex.
    pub(crate) bytes: &'static str,
}

/// Whether `given` and `expected` decode to the same `M`, which encodes to
/// `expected`.
pub(crate) fn check<M: Message + PartialEq + Debug>(
    given: &[u8],
    expected: &[u8],
) -> Result<(), String> {
    let from_given = M::from_bytes(given).map_err(|err| format!("the given bytes: {err}"))?;
    let from_expected =
        M::from_bytes(expected).map_err(|err| format!("the expected bytes: {err}"))?;
    if from_given != from_expected {
        return Err(format!(
            "the given bytes decode to {from_given:?}, the expected ones to {from_expected:?}"
        ));
    }
    let again = from_expected
        .to_bytes()
        .map_err(|err| format!("encoding the value: {err}"))?;
    if again != expected {
        return Err(format!(
            "the value encodes to {again:02x?}, not the expected {expected:02x?}"
        ));
    }
    Ok(())
}

/// How the frame reader takes `bytes`.
fn read_frame(bytes: &[u8]) -> Result<Option<u32>, FrameError> {
    frame::take_frame(FRAME_CAP, bytes).map(|taken| taken.map(|(frame, _)| frame.number))
}

#[test]
fn vectors_every_one_decodes_to_its_expected_value() {
    let verdicts: Vec<(&str, Result<(), String>)> = VALID
        .iter()
        .map(|vector| {
            let verdict = (vector.check)(&unhex(vector.given), &unhex(vector.expected));
            (vector.path, verdict)
        })
        .collect();
    assert_that!("the vectors' verdicts", "at least one", &verdicts, |all| {
        !all.is_empty()
    });
    assert_all!(
        "the vectors' verdicts",
        "an Ok verdict for each",
        verdicts.as_slice(),
        |(_, verdict)| verdict.is_ok()
    );
}

#[test]
fn vectors_every_framed_message_has_one_of_this_version() {
    let version = format!(
        "{}.{}",
        crate::generated::version::MAJOR,
        crate::generated::version::MINOR
    );
    let here: Vec<&str> = VALID
        .iter()
        .map(|v| v.path)
        .filter(|path| path.starts_with(&format!("{version}/")))
        .collect();
    assert_len!("the vectors of this version", FRAME_TYPES.len(), &here);
}

#[test]
fn vectors_a_check_of_bytes_that_differ_from_their_value_fails() {
    // Positive control: the first vector passes.
    let first = &VALID[0];
    assert_ok!(
        "the check of the first vector",
        (first.check)(&unhex(first.given), &unhex(first.expected))
    );
    // The expected bytes of another message do not decode to it.
    let other = VALID.iter().find(|v| v.expected != first.expected).unwrap();
    assert_err!(
        "the check against another message's bytes",
        (first.check)(&unhex(first.given), &unhex(other.expected))
    );
}

/// How the frame reader takes the one invalid frame named `name`.
#[track_caller]
fn read_invalid(name: &str) -> Result<Option<u32>, FrameError> {
    let bytes = assert_one(
        &hint!("the invalid frames named").with(name),
        INVALID.iter().filter(|i| i.name == name).map(|i| i.bytes),
    );
    read_frame(&unhex(bytes))
}

#[test]
fn vectors_the_frame_reader_takes_each_invalid_frame_as_its_name_says() {
    let names: Vec<&str> = INVALID.iter().map(|i| i.name).collect();
    assert_eq!(names, ["over-cap", "truncated", "unknown-type"]);
    assert_eq!(read_invalid("truncated"), Ok(None), "truncated");
    assert_eq!(
        read_invalid("unknown-type"),
        Ok(Some(UNKNOWN_TYPE)),
        "unknown-type"
    );
    assert_not_elem!(
        "the frame types the schema names",
        &UNKNOWN_TYPE,
        FRAME_TYPES
    );
    assert_matches!(
        "the frame over the cap",
        read_invalid("over-cap"),
        Err(FrameError::OverCap { cap: FRAME_CAP, .. })
    );
}
