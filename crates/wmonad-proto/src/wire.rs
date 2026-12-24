//! The CBOR the generated codecs write and read (ADR 0007).
//!
//! A message is a CBOR map whose keys are the schema's field numbers. A
//! reader skips keys it does not know, so a newer peer may add optional
//! fields. A oneof is a message of its own whose map holds exactly one key,
//! and an enum is an unsigned integer. A variant or enum value the schema
//! does not name is a decode error: the version the peers agree on in the
//! hello keeps a correct peer from sending one. The generated code calls
//! the helpers here, and only [`Message`], [`Framed`] and the errors are
//! public.

use std::collections::BTreeMap;
use std::collections::TryReserveError;

use cbor4ii::core::dec::{self, Decode};
use cbor4ii::core::enc::{self, Encode};
use cbor4ii::core::types::{Array, Bytes, Map};
use cbor4ii::core::utils::{BufWriter, SliceReader};
use thiserror::Error;

/// Where encoded bytes go.
pub(crate) type Writer = BufWriter;
/// Where decoded bytes come from.
pub(crate) type Reader<'a> = SliceReader<'a>;

/// A message of the protocol, which goes on the wire as one CBOR map.
pub trait Message: Sized {
    /// The message's bytes.
    ///
    /// # Errors
    ///
    /// Fails when the message holds a variant or value this build only
    /// read and cannot write, or when memory runs out.
    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError>;

    /// The message in `bytes`, which must hold exactly one message.
    ///
    /// # Errors
    ///
    /// Fails when the bytes are not this message's CBOR: a value of the
    /// wrong type, a required key missing or given twice, a oneof without
    /// exactly one variant, or bytes left over.
    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError>;
}

/// A message that travels alone in a frame, under its own type number
/// (ADR 0034).
pub trait Framed: Message {
    /// The type number a frame that carries the message holds.
    const FRAME_TYPE: u32;
}

/// Why a message could not be written.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EncodeError {
    /// Memory ran out while writing.
    #[error("memory ran out while writing a message: {0}")]
    OutOfMemory(TryReserveError),
    /// The CBOR writer failed in a way this build does not know.
    #[error("the CBOR writer failed: {0}")]
    Writer(String),
}

/// Why bytes could not be read as a message.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DecodeError {
    /// The bytes are not the CBOR the schema asks for here.
    #[error("{at}: not the CBOR the schema asks for: {reason}")]
    Cbor {
        /// What was being read.
        at: &'static str,
        /// What the CBOR reader said.
        reason: String,
    },
    /// A key the message requires is missing.
    #[error("{message} lacks {field} (key {key}), which it requires")]
    Missing {
        /// The message.
        message: &'static str,
        /// The field.
        field: &'static str,
        /// The field's key.
        key: u32,
    },
    /// A key appears twice in one map.
    #[error("{message} holds key {key} twice")]
    Duplicate {
        /// The message.
        message: &'static str,
        /// The key.
        key: u32,
    },
    /// A oneof's map does not hold exactly one key.
    #[error("{message} must hold exactly one variant, and holds {found}")]
    NotOneVariant {
        /// The oneof's message.
        message: &'static str,
        /// How many keys it holds. A map without a length that holds more
        /// than one reports 2: reading stops at the second key.
        found: usize,
    },
    /// A oneof's key that the schema does not name. A peer that keeps to
    /// the agreed protocol version never sends one.
    #[error("{message} holds variant {key}, which the agreed protocol version does not have")]
    UnknownVariant {
        /// The oneof's message.
        message: &'static str,
        /// The key.
        key: u32,
    },
    /// An enum value that the schema does not name. A peer that keeps to the
    /// agreed protocol version never sends one.
    #[error("{enumeration} has no value {value} in the agreed protocol version")]
    UnknownValue {
        /// The enum.
        enumeration: &'static str,
        /// The value.
        value: u32,
    },
    /// Bytes follow the message.
    #[error("{count} bytes follow the message")]
    Trailing {
        /// How many.
        count: usize,
    },
}

/// A value the codecs write and read: a scalar, a list, a map, an enum or a
/// message.
pub(crate) trait Wire: Sized {
    /// Write the value.
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError>;
    /// Read one value.
    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError>;
}

/// Turn the CBOR reader's error into a [`DecodeError`] at `at`.
fn cbor<E: core::fmt::Debug>(at: &'static str) -> impl Fn(E) -> DecodeError {
    move |e| DecodeError::Cbor {
        at,
        reason: format!("{e:?}"),
    }
}

/// Turn the CBOR writer's error into an [`EncodeError`].
fn written(e: enc::Error<TryReserveError>) -> EncodeError {
    match e {
        enc::Error::Write(err) => EncodeError::OutOfMemory(err),
        other => EncodeError::Writer(format!("{other:?}")),
    }
}

/// Write one CBOR item with cbor4ii.
fn put(item: &impl Encode, w: &mut Writer) -> Result<(), EncodeError> {
    item.encode(w).map_err(written)
}

macro_rules! scalar {
    ($($t:ty),*) => {$(
        impl Wire for $t {
            fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
                put(self, w)
            }
            fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
                <$t>::decode(r).map_err(cbor(stringify!($t)))
            }
        }
    )*};
}

scalar!(bool, u32, u64, i32, i64, f32, f64);

impl Wire for String {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        put(&self.as_str(), w)
    }
    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Self::decode(r).map_err(cbor("string"))
    }
}

/// `bytes`: a CBOR byte string. The schema has no list of bytes of its own,
/// so `Vec<u8>` is always this.
impl Wire for Vec<u8> {
    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {
        put(&Bytes(self.as_slice()), w)
    }
    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Bytes::<Self>::decode(r).map(|b| b.0).map_err(cbor("bytes"))
    }
}

/// Start a map of `len` entries.
pub(crate) fn map_header(len: usize, w: &mut Writer) -> Result<(), EncodeError> {
    Map::bounded(len, w).map_err(written)
}

/// Write a key.
pub(crate) fn key(key: u32, w: &mut Writer) -> Result<(), EncodeError> {
    put(&key, w)
}

/// Read every entry of a message's map, handing each key to `entry`, which
/// reads the value or calls [`skip`]. The map may give its length or end
/// with a break.
pub(crate) fn entries(
    r: &mut Reader<'_>,
    message: &'static str,
    mut entry: impl FnMut(&mut Reader<'_>, u32) -> Result<(), DecodeError>,
) -> Result<(), DecodeError> {
    match Map::len(r).map_err(cbor(message))? {
        Some(len) => {
            for _ in 0..len {
                let key = u32::read(r)?;
                entry(r, key)?;
            }
        }
        None => {
            while !dec::is_break(r).map_err(cbor(message))? {
                let key = u32::read(r)?;
                entry(r, key)?;
            }
        }
    }
    Ok(())
}

/// Skip a value this build does not know: any well-formed CBOR item, of
/// every major type, with definite or indefinite lengths at any depth up to
/// [`SKIP_DEPTH`] (ADR 0034's CBOR profile).
pub(crate) fn skip(r: &mut Reader<'_>) -> Result<(), DecodeError> {
    let Ok(rest) = dec::Read::fill(r, usize::MAX);
    let length = item_length(rest.as_ref()).map_err(|reason| DecodeError::Cbor {
        at: "an unknown value",
        reason: reason.to_owned(),
    })?;
    dec::Read::advance(r, length);
    Ok(())
}

/// How deep [`skip`] follows arrays, maps, tags and indefinite strings
/// inside an unknown value.
pub(crate) const SKIP_DEPTH: usize = 256;

/// What an open container of an unknown value still holds.
enum Open {
    /// This many items more.
    Items(u64),
    /// Items until a break.
    UntilBreak,
}

/// How many bytes the one CBOR item at the start of `bytes` takes, or why it
/// is not one well-formed item.
fn item_length(bytes: &[u8]) -> Result<usize, &'static str> {
    let mut pos = 0_usize;
    let mut open = vec![Open::Items(1)];
    while let Some(top) = open.last_mut() {
        match top {
            Open::Items(0) => {
                open.pop();
                continue;
            }
            Open::Items(n) => *n -= 1,
            Open::UntilBreak => {}
        }
        let initial = *bytes.get(pos).ok_or("the bytes end inside an item")?;
        pos += 1;
        if initial == 0xff {
            if matches!(open.last(), Some(Open::UntilBreak)) {
                open.pop();
                continue;
            }
            return Err("a break outside an indefinite length");
        }
        let major = initial >> 5;
        let argument = match initial & 0x1f {
            info @ 0..=23 => Some(u64::from(info)),
            info @ 24..=27 => {
                let size = 1_usize << (info - 24);
                let field = bytes
                    .get(pos..pos + size)
                    .ok_or("the bytes end inside a head")?;
                pos += size;
                Some(field.iter().fold(0_u64, |n, b| (n << 8) | u64::from(*b)))
            }
            31 if (2..=5).contains(&major) => None,
            _ => return Err("a head with a reserved argument"),
        };
        let pushed = match (major, argument) {
            (0 | 1 | 7, _) => None,
            (2 | 3, Some(length)) => {
                let length = usize::try_from(length).map_err(|_too_long| "a string past memory")?;
                pos = pos
                    .checked_add(length)
                    .filter(|end| *end <= bytes.len())
                    .ok_or("the bytes end inside a string")?;
                None
            }
            (_, None) => Some(Open::UntilBreak),
            (4, Some(count)) => Some(Open::Items(count)),
            (5, Some(count)) => Some(Open::Items(count.saturating_mul(2))),
            (_, Some(_)) => Some(Open::Items(1)),
        };
        if let Some(container) = pushed {
            if open.len() > SKIP_DEPTH {
                return Err("an unknown value nests deeper than a reader follows");
            }
            open.push(container);
        }
    }
    Ok(pos)
}

/// Store a field's value, refusing a key seen before.
pub(crate) fn set<T>(
    slot: &mut Option<T>,
    value: T,
    message: &'static str,
    key: u32,
) -> Result<(), DecodeError> {
    if slot.is_some() {
        return Err(DecodeError::Duplicate { message, key });
    }
    *slot = Some(value);
    Ok(())
}

/// A required field's value, or the error that it is missing.
pub(crate) fn required<T>(
    slot: Option<T>,
    message: &'static str,
    field: &'static str,
    key: u32,
) -> Result<T, DecodeError> {
    slot.ok_or(DecodeError::Missing {
        message,
        field,
        key,
    })
}

/// Write a list.
pub(crate) fn write_list<T: Wire>(items: &[T], w: &mut Writer) -> Result<(), EncodeError> {
    Array::bounded(items.len(), w).map_err(written)?;
    items.iter().try_for_each(|item| item.write(w))
}

/// Read a list, which may give its length or end with a break.
pub(crate) fn read_list<T: Wire>(r: &mut Reader<'_>) -> Result<Vec<T>, DecodeError> {
    let mut items = Vec::new();
    match Array::len(r).map_err(cbor("a list"))? {
        Some(len) => {
            for _ in 0..len {
                items.push(T::read(r)?);
            }
        }
        None => {
            while !dec::is_break(r).map_err(cbor("a list"))? {
                items.push(T::read(r)?);
            }
        }
    }
    Ok(items)
}

/// Write a map, in key order.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no message of the protocol holds a map yet; the fixture's do"
    )
)]
pub(crate) fn write_map<K: Wire, V: Wire>(
    map: &BTreeMap<K, V>,
    w: &mut Writer,
) -> Result<(), EncodeError> {
    map_header(map.len(), w)?;
    for (k, v) in map {
        k.write(w)?;
        v.write(w)?;
    }
    Ok(())
}

/// Read a map, refusing a key given twice.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no message of the protocol holds a map yet; the fixture's do"
    )
)]
pub(crate) fn read_map<K: Wire + Ord, V: Wire>(
    r: &mut Reader<'_>,
) -> Result<BTreeMap<K, V>, DecodeError> {
    let mut map = BTreeMap::new();
    let mut entry = |reader: &mut Reader<'_>| -> Result<(), DecodeError> {
        let k = K::read(reader)?;
        let v = V::read(reader)?;
        if map.insert(k, v).is_some() {
            return Err(DecodeError::Cbor {
                at: "a map",
                reason: "a key given twice".to_owned(),
            });
        }
        Ok(())
    };
    match Map::len(r).map_err(cbor("a map"))? {
        Some(len) => {
            for _ in 0..len {
                entry(r)?;
            }
        }
        None => {
            while !dec::is_break(r).map_err(cbor("a map"))? {
                entry(r)?;
            }
        }
    }
    Ok(map)
}

/// Whether a oneof's map gave its length, and so needs no break at its end.
#[derive(Clone, Copy)]
pub(crate) struct UnionEnd {
    indefinite: bool,
}

/// Start reading a oneof's map: its one key.
pub(crate) fn union_start(
    r: &mut Reader<'_>,
    message: &'static str,
) -> Result<(u32, UnionEnd), DecodeError> {
    let indefinite = match Map::len(r).map_err(cbor(message))? {
        Some(1) => false,
        Some(found) => return Err(DecodeError::NotOneVariant { message, found }),
        None => {
            if dec::is_break(r).map_err(cbor(message))? {
                return Err(DecodeError::NotOneVariant { message, found: 0 });
            }
            true
        }
    };
    Ok((u32::read(r)?, UnionEnd { indefinite }))
}

/// Finish reading a oneof's map: a map without a length must end now.
pub(crate) fn union_end(
    r: &mut Reader<'_>,
    end: UnionEnd,
    message: &'static str,
) -> Result<(), DecodeError> {
    if end.indefinite && !dec::is_break(r).map_err(cbor(message))? {
        return Err(DecodeError::NotOneVariant { message, found: 2 });
    }
    Ok(())
}

/// The bytes of one value.
pub(crate) fn to_bytes<T: Wire>(value: &T) -> Result<Vec<u8>, EncodeError> {
    let mut w = Writer::new(Vec::new());
    value.write(&mut w)?;
    Ok(w.into_inner())
}

/// The one value in `bytes`.
pub(crate) fn from_bytes<T: Wire>(bytes: &[u8]) -> Result<T, DecodeError> {
    let mut r = Reader::new(bytes);
    let value = T::read(&mut r)?;
    let Ok(rest) = dec::Read::fill(&mut r, usize::MAX);
    match rest.as_ref().len() {
        0 => Ok(value),
        count => Err(DecodeError::Trailing { count }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_of_each_kind_is_measured_whole() {
        for (bytes, length) in [
            (&[0x17][..], 1),
            (&[0x18, 0xff, 0x00][..], 2),
            (&[0x3b, 0, 0, 0, 0, 0, 0, 0, 1][..], 9),
            (&[0x42, 1, 2, 0x00][..], 3),
            (&[0x5f, 0x41, 1, 0xff, 0x00][..], 4),
            (&[0x7f, 0x61, b'a', 0xff][..], 4),
            (&[0x82, 0x01, 0x81, 0x02, 0x00][..], 4),
            (&[0x9f, 0x01, 0x9f, 0xff, 0xff][..], 5),
            (&[0xa1, 0x01, 0xa0][..], 3),
            (&[0xbf, 0x01, 0x02, 0xff][..], 4),
            (&[0xc1, 0x00][..], 2),
            (&[0xdb, 0, 0, 1, 0, 0, 0, 0, 0, 0x00][..], 10),
            (&[0xf7][..], 1),
            (&[0xf8, 0xff][..], 2),
            (&[0xf9, 0x3e, 0x00][..], 3),
            (&[0xfb, 0, 0, 0, 0, 0, 0, 0, 0][..], 9),
        ] {
            assert_eq!(item_length(bytes), Ok(length), "{bytes:02x?}");
        }
    }

    #[test]
    fn an_item_that_is_not_well_formed_is_refused() {
        for (bytes, why) in [
            (&[][..], "the bytes end inside an item"),
            (&[0x19, 0x01][..], "the bytes end inside a head"),
            (&[0x43, 1, 2][..], "the bytes end inside a string"),
            (&[0x82, 0x01][..], "the bytes end inside an item"),
            (&[0xff][..], "a break outside an indefinite length"),
            (&[0x81, 0xff][..], "a break outside an indefinite length"),
            (&[0x1c][..], "a head with a reserved argument"),
            (&[0x1f][..], "a head with a reserved argument"),
            (&[0xdf][..], "a head with a reserved argument"),
        ] {
            assert_eq!(item_length(bytes), Err(why), "{bytes:02x?}");
        }
    }

    #[test]
    fn an_unknown_value_nests_only_so_deep() {
        // Positive control: as deep as a reader follows.
        let mut deep = vec![0x81; SKIP_DEPTH];
        deep.push(0x00);
        assert_eq!(item_length(&deep), Ok(SKIP_DEPTH + 1));
        let mut deeper = vec![0x81; SKIP_DEPTH + 1];
        deeper.push(0x00);
        assert_eq!(
            item_length(&deeper),
            Err("an unknown value nests deeper than a reader follows")
        );
    }

    #[test]
    fn a_skip_moves_the_reader_past_one_item() {
        let bytes = [0x9f, 0xf8, 0x20, 0xff, 0x07];
        let mut r = Reader::new(&bytes);
        skip(&mut r).unwrap();
        let Ok(rest) = dec::Read::fill(&mut r, usize::MAX);
        assert_eq!(rest.as_ref(), [0x07]);
        let mut bad = Reader::new(&[0xff]);
        assert!(matches!(
            skip(&mut bad),
            Err(DecodeError::Cbor {
                at: "an unknown value",
                ..
            })
        ));
    }
}
