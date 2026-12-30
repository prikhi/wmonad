//! Reading a flight-recorder trace back, for tests of what a dump wrote
//! (`docs/architecture.md`, section 4.6).

use std::path::Path;

pub use cbor4ii::core::Value;
use cbor4ii::core::dec::{Decode, Read};
use cbor4ii::core::utils::SliceReader;
use test_assert::{assert_ok, hint};

/// Every CBOR item of a trace's bytes, its header first, in order.
///
/// # Panics
///
/// When the bytes do not end where their last whole item ends.
#[must_use]
#[track_caller]
pub fn items(bytes: &[u8]) -> Vec<Value> {
    let mut reader = SliceReader::new(bytes);
    let mut found = Vec::new();
    loop {
        let left = assert_ok!("the bytes left to read", reader.fill(1));
        if left.as_ref().is_empty() {
            return found;
        }
        let hint = hint!("the trace item at").with(found.len());
        found.push(assert_ok(&hint, Value::decode(&mut reader)));
    }
}

/// Every CBOR item of the trace file at `path`, as [`items`] reads them.
///
/// # Panics
///
/// When the file cannot be read, or as [`items`] does.
#[must_use]
#[track_caller]
pub fn read(path: &Path) -> Vec<Value> {
    let bytes = assert_ok!("the trace file's bytes", std::fs::read(path));
    items(&bytes)
}

/// The field `key` of a trace's header map.
///
/// # Panics
///
/// When `header` is no map, or has no field `key`.
#[must_use]
#[track_caller]
pub fn field<'a>(header: &'a Value, key: &str) -> &'a Value {
    let Value::Map(fields) = header else {
        panic!("the trace's header: Got {header:?}, Expected a map");
    };
    let found = fields
        .iter()
        .find(|(name, _)| *name == Value::Text(key.to_owned()))
        .map(|(_, value)| value);
    let hint = hint!("the header's field").with(key);
    test_assert::assert_some(&hint, found)
}

/// A text value.
#[must_use]
pub fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

/// An unsigned integer value.
#[must_use]
pub fn int(value: u64) -> Value {
    Value::Integer(value.into())
}
