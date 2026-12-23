//! The bytes the compositor and the WM exchange on their socket (ADR 0034).
//!
//! Each side starts its stream once with [`MAGIC`]. Then come frames: a
//! four-byte length in network byte order, then that many bytes of body, a
//! CBOR array of the message's type number and its map. A hello frame holds
//! at most [`HELLO_CAP`] bytes; a later frame holds at most the agreed
//! major version's cap, `FRAME_CAP` of the session family.
//!
//! Everything here is pure: the socket's reader hands it what it has read,
//! and it says what is whole, what to wait for, and what is wrong.

use cbor4ii::core::dec::{self, Decode, IgnoredAny};
use cbor4ii::core::enc::Encode;
use cbor4ii::core::types::Array;
use thiserror::Error;

use crate::wire::{DecodeError, EncodeError, Framed, Reader, Writer};

/// The four bytes, `wmnd` in ASCII, that start each side's stream.
pub const MAGIC: [u8; 4] = *b"wmnd";

/// The most bytes a hello frame's body may hold, frozen: 1 MiB.
pub const HELLO_CAP: u32 = 1_048_576;

/// Why bytes are not the frames they should be.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FrameError {
    /// The stream starts with these bytes, not the magic.
    #[error("the stream starts with {0:02x?}, not the magic `wmnd`")]
    BadMagic(Vec<u8>),
    /// A frame's length is zero.
    #[error("a frame's length is zero")]
    ZeroLength,
    /// A frame's length is over the cap.
    #[error("a frame of {length} bytes is over the cap of {cap}")]
    OverCap {
        /// The length the frame gives.
        length: u32,
        /// The cap.
        cap: u32,
    },
    /// A body is not an array of a type number and a map.
    #[error("a frame's body is not an array of a type number and a map: {0}")]
    NotAFrame(String),
    /// A frame holds another type than the one asked for.
    #[error("the frame holds type {found}, where type {expected} was asked for")]
    WrongType {
        /// The type asked for.
        expected: u32,
        /// The type the frame holds.
        found: u32,
    },
    /// The message in a frame does not decode.
    #[error("the frame's message does not decode: {0}")]
    Message(#[source] DecodeError),
}

/// One whole frame, not yet read as a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame<'a> {
    /// The type number it holds, which names its message.
    pub number: u32,
    /// Its body: the array of the type number and the message's map.
    pub body: &'a [u8],
}

/// The bytes after the magic: `None` while fewer than four bytes have come
/// and they start the magic.
///
/// # Errors
///
/// [`FrameError::BadMagic`] as soon as the bytes cannot start the magic.
pub fn take_magic(bytes: &[u8]) -> Result<Option<&[u8]>, FrameError> {
    let start = &bytes[..bytes.len().min(MAGIC.len())];
    if !MAGIC.starts_with(start) {
        return Err(FrameError::BadMagic(start.to_vec()));
    }
    Ok(bytes
        .get(MAGIC.len()..)
        .filter(|_| start.len() == MAGIC.len()))
}

/// A message as one frame: its length, then its type number and its map.
///
/// # Errors
///
/// Fails as [`Message::to_bytes`](crate::Message::to_bytes) does, or when
/// the body is longer than a length can say.
pub fn encode_frame<M: Framed>(message: &M) -> Result<Vec<u8>, EncodeError> {
    let mut header = Writer::new(Vec::new());
    Array::bounded(2, &mut header)
        .and_then(|()| M::FRAME_TYPE.encode(&mut header))
        .map_err(|e| EncodeError::Writer(format!("{e:?}")))?;
    let mut body = header.into_inner();
    body.extend(message.to_bytes()?);
    let length = u32::try_from(body.len())
        .map_err(|e| EncodeError::Writer(format!("a frame is longer than 4 GiB: {e}")))?;
    let mut frame = length.to_be_bytes().to_vec();
    frame.extend(body);
    Ok(frame)
}

/// The first frame of `bytes` and the bytes after it, or `None` while the
/// frame has not all come.
///
/// # Errors
///
/// A zero length, a length over `cap` (at once, before its body comes), or
/// a body that does not start as an array of two items and a type number.
pub fn take_frame(cap: u32, bytes: &[u8]) -> Result<Option<(Frame<'_>, &[u8])>, FrameError> {
    let Some((prefix, after)) = bytes.split_first_chunk::<4>() else {
        return Ok(None);
    };
    let length = u32::from_be_bytes(*prefix);
    if length == 0 {
        return Err(FrameError::ZeroLength);
    }
    if length > cap {
        return Err(FrameError::OverCap { length, cap });
    }
    let Some((body, rest)) = usize::try_from(length)
        .ok()
        .and_then(|length| after.split_at_checked(length))
    else {
        return Ok(None);
    };
    let mut r = Reader::new(body);
    let number = header(&mut r)?;
    Ok(Some((Frame { number, body }, rest)))
}

impl Frame<'_> {
    /// The frame's message, which must be of the type asked for.
    ///
    /// # Errors
    ///
    /// Another type than `M`'s, a body that is not two items, or a message
    /// that does not decode or has bytes after it.
    pub fn message<M: Framed>(&self) -> Result<M, FrameError> {
        if self.number != M::FRAME_TYPE {
            return Err(FrameError::WrongType {
                expected: M::FRAME_TYPE,
                found: self.number,
            });
        }
        let mut r = Reader::new(self.body);
        let indefinite = array_of_two(&mut r)?;
        type_number(&mut r)?;
        if indefinite {
            second_item(&mut r)?;
        }
        let Ok(rest) = dec::Read::fill(&mut r, usize::MAX);
        let rest = rest.as_ref();
        if !indefinite {
            return M::from_bytes(rest).map_err(FrameError::Message);
        }
        // The map, then the break that ends an array without a length. The
        // message decodes first, so a map that does not decode is refused
        // for its own fault, as `WMonad.Runtime.Frame` refuses it.
        let mut item = Reader::new(rest);
        if let Err(err) = IgnoredAny::decode(&mut item) {
            return Err(FrameError::Message(DecodeError::Cbor {
                at: "a frame's message",
                reason: format!("{err:?}"),
            }));
        }
        let Ok(after) = dec::Read::fill(&mut item, usize::MAX);
        let after = after.as_ref();
        let map = &rest[..rest.len() - after.len()];
        let message = M::from_bytes(map).map_err(FrameError::Message)?;
        match after.split_first() {
            Some((&BREAK, [])) => Ok(message),
            Some((&BREAK, trailing)) => Err(FrameError::Message(DecodeError::Trailing {
                count: trailing.len(),
            })),
            Some(_) => Err(not_a_frame("the array holds more than two items")),
            None => Err(FrameError::Message(DecodeError::Cbor {
                at: "a frame's array",
                reason: "the bytes end before the array's break".to_owned(),
            })),
        }
    }
}

/// The byte that ends an array without a length.
const BREAK: u8 = 0xff;

fn not_a_frame(why: &str) -> FrameError {
    FrameError::NotAFrame(why.to_owned())
}

/// The start of a body: its type number.
fn header(r: &mut Reader<'_>) -> Result<u32, FrameError> {
    let indefinite = array_of_two(r)?;
    let number = type_number(r)?;
    if indefinite {
        second_item(r)?;
    }
    Ok(number)
}

/// The start of an array of two items: whether it has no length.
fn array_of_two(r: &mut Reader<'_>) -> Result<bool, FrameError> {
    match Array::len(r).map_err(|e| FrameError::NotAFrame(format!("{e:?}")))? {
        Some(2) => Ok(false),
        None => Ok(true),
        Some(other) => Err(FrameError::NotAFrame(format!(
            "the body is an array of {other} items, not 2"
        ))),
    }
}

/// A type number: an unsigned integer that fits 32 bits.
fn type_number(r: &mut Reader<'_>) -> Result<u32, FrameError> {
    u32::decode(r).map_err(|e| FrameError::NotAFrame(format!("the type number: {e:?}")))
}

/// In an array without a length, a second item must follow the type.
fn second_item(r: &mut Reader<'_>) -> Result<(), FrameError> {
    if dec::is_break(r).map_err(|e| FrameError::NotAFrame(format!("{e:?}")))? {
        return Err(not_a_frame("the array holds one item, not 2"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use test_assert::bytes::{hex, unhex};
    use test_assert::{assert_matches, assert_ok, assert_some, hint};

    use super::*;
    use crate::generated::session::{Hello, HelloAck, HelloRefused, HelloVersion};

    /// A frame of `body`, given as hexadecimal.
    #[track_caller]
    fn framed(body: &str) -> Vec<u8> {
        let body = unhex(body);
        let mut frame = u32::try_from(body.len()).unwrap().to_be_bytes().to_vec();
        frame.extend(body);
        frame
    }

    fn hello() -> Hello {
        Hello {
            versions: vec![HelloVersion {
                major: 1,
                max_minor: 3,
            }],
            build: Some("b".to_owned()),
        }
    }

    /// The whole first frame of `bytes` and what follows it.
    #[track_caller]
    fn taken(bytes: &[u8]) -> (Frame<'_>, &[u8]) {
        let whole = assert_ok!(
            "the frame taken from the bytes",
            take_frame(HELLO_CAP, bytes)
        );
        assert_some!("the frame taken from the bytes", whole)
    }

    #[test]
    fn a_frame_is_its_length_then_its_type_and_its_map() {
        // 13 bytes of body: [1, {1: [{1: 1, 2: 3}], 2: "b"}], the hello's
        // frozen bytes; `FrameTest` holds the same.
        let bytes = encode_frame(&hello()).unwrap();
        assert_eq!(hex(&bytes), "0000000d8201a20181a201010203026162");
        let mut more = bytes;
        more.push(0xff);
        let (frame, rest) = taken(&more);
        assert_eq!((frame.number, rest), (1, &[0xff][..]));
        assert_eq!(frame.message::<Hello>(), Ok(hello()));
    }

    #[test]
    fn a_frame_is_whole_only_once_all_its_bytes_have_come() {
        let bytes = encode_frame(&hello()).unwrap();
        for n in 0..bytes.len() {
            assert_eq!(take_frame(HELLO_CAP, &bytes[..n]), Ok(None), "{n} bytes");
        }
        // Positive control: all of it is a frame.
        assert_eq!(taken(&bytes).1.len(), 0);
    }

    #[test]
    fn a_zero_length_or_a_length_over_the_cap_is_refused_at_once() {
        assert_eq!(
            take_frame(HELLO_CAP, &unhex("00000000")),
            Err(FrameError::ZeroLength)
        );
        // One byte over the hello's cap, refused before its body comes.
        assert_eq!(
            take_frame(HELLO_CAP, &unhex("00100001")),
            Err(FrameError::OverCap {
                length: 1_048_577,
                cap: HELLO_CAP
            })
        );
        // Positive control: at the cap, it waits for the body, and takes it.
        assert_eq!(take_frame(HELLO_CAP, &unhex("00100000")), Ok(None));
        let mut at_cap = unhex("001000008201");
        at_cap.resize(4 + 1_048_576, 0);
        assert_eq!(taken(&at_cap).0.number, 1);
    }

    #[test]
    fn a_frame_reads_only_as_the_message_its_type_names() {
        let bytes = encode_frame(&hello()).unwrap();
        assert_eq!(
            taken(&bytes).0.message::<HelloAck>(),
            Err(FrameError::WrongType {
                expected: 2,
                found: 1
            })
        );
    }

    #[test]
    fn a_body_that_is_not_a_type_and_a_map_is_refused() {
        for body in [
            "8301a0a0",               // three items
            "8101",                   // one item
            "9f01ff",                 // one item, without a length
            "82",                     // the header cut short
            "826178a0",               // a text type
            "8220a0",                 // a negative type
            "821b0000000000000001a0", // a type in eight bytes
            "a0",                     // a map, no array
        ] {
            assert_matches!(
                hint: hint!("the frame taken from the body").with(body),
                take_frame(HELLO_CAP, &framed(body)),
                Err(FrameError::NotAFrame(_))
            );
        }
    }

    #[test]
    fn bytes_after_the_message_are_refused() {
        let bytes = framed("8203a101626e6f00");
        assert_eq!(
            taken(&bytes).0.message::<HelloRefused>(),
            Err(FrameError::Message(DecodeError::Trailing { count: 1 }))
        );
    }

    #[test]
    fn an_array_without_a_length_reads_the_same() {
        let bytes = framed("9f03a101626e6fff");
        assert_eq!(
            taken(&bytes).0.message::<HelloRefused>(),
            Ok(HelloRefused {
                reason: "no".to_owned()
            })
        );
        // A message that does not decode is refused for its own fault.
        let bad = framed("9f03a0ff");
        assert_matches!(
            "the message read from a map without its reason",
            taken(&bad).0.message::<HelloRefused>(),
            Err(FrameError::Message(DecodeError::Missing { .. }))
        );
        // Bytes after the break, and a missing break, are the message's
        // fault, as `FrameTest` holds them too.
        let after = framed("9f03a101626e6fff00");
        assert_eq!(
            taken(&after).0.message::<HelloRefused>(),
            Err(FrameError::Message(DecodeError::Trailing { count: 1 }))
        );
        let unended = framed("9f03a101626e6f");
        assert_matches!(
            "the message read from an array without its break",
            taken(&unended).0.message::<HelloRefused>(),
            Err(FrameError::Message(_))
        );
        let longer = framed("9f03a101626e6fa0ff");
        assert_matches!(
            "the message read from an array of three items",
            taken(&longer).0.message::<HelloRefused>(),
            Err(FrameError::NotAFrame(_))
        );
    }

    #[test]
    fn a_type_number_may_take_one_to_four_bytes() {
        for number in ["01", "1801", "190001", "1a00000001"] {
            let bytes = framed(&format!("82{number}a0"));
            assert_eq!(taken(&bytes).0.number, 1, "{number}");
        }
    }

    #[test]
    fn the_stream_starts_with_the_magic() {
        assert_eq!(&MAGIC, b"wmnd");
        assert_eq!(take_magic(b"wm"), Ok(None));
        // Refused as soon as the bytes cannot start the magic.
        assert_eq!(take_magic(b"xy"), Err(FrameError::BadMagic(b"xy".to_vec())));
        assert_eq!(take_magic(b"wmndxy"), Ok(Some(&b"xy"[..])));
        assert_eq!(
            take_magic(b"xmnd"),
            Err(FrameError::BadMagic(b"xmnd".to_vec()))
        );
    }
}
