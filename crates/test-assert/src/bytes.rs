//! Bytes written as hexadecimal, for tests that hold a wire format to
//! known bytes.

/// The sixteen hexadecimal digits, in order.
const DIGITS: &[u8; 16] = b"0123456789abcdef";

/// The bytes as lower-case hexadecimal, two digits a byte.
///
/// ```
/// assert_eq!(test_assert::bytes::hex(&[0x00, 0xa1, 0xff]), "00a1ff");
/// ```
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .flat_map(|byte| {
            [
                DIGITS[usize::from(byte >> 4)],
                DIGITS[usize::from(byte & 0x0f)],
            ]
        })
        .map(char::from)
        .collect()
}

/// Hexadecimal as bytes, two digits a byte.
///
/// ```
/// assert_eq!(test_assert::bytes::unhex("00a1ff"), [0x00, 0xa1, 0xff]);
/// ```
///
/// # Panics
///
/// When the text has an odd number of digits, or a character that is no
/// hexadecimal digit. Bytes that a test dropped without a word would let
/// it pass for another reason.
#[must_use]
#[track_caller]
pub fn unhex(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the hexadecimal text: Got {text:?} ({} characters), Expected two digits for each byte",
        text.len()
    );
    let (pairs, _) = text.as_bytes().as_chunks::<2>();
    let mut bytes = Vec::with_capacity(pairs.len());
    // A loop, not a closure: a closure does not track its caller, so a
    // failure inside one would name a line of this file.
    for pair in pairs {
        match (digit(pair[0]), digit(pair[1])) {
            (Some(high), Some(low)) => bytes.push(high * 16 + low),
            _ => panic!(
                "the hexadecimal text: Got {text:?}, Expected hexadecimal digits only, and found {:?}",
                String::from_utf8_lossy(pair)
            ),
        }
    }
    bytes
}

/// The value of one hexadecimal digit.
const fn digit(character: u8) -> Option<u8> {
    match character {
        b'0'..=b'9' => Some(character - b'0'),
        b'a'..=b'f' => Some(character - b'a' + 10),
        b'A'..=b'F' => Some(character - b'A' + 10),
        _ => None,
    }
}
