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
    // Checked before the pairs are cut: a character of several bytes would
    // be cut in two. The failure is raised outside the closure, which does
    // not track its caller.
    let stray = text
        .chars()
        .find(|character| !character.is_ascii_hexdigit());
    if let Some(stray) = stray {
        panic!(
            "the hexadecimal text: Got {text:?}, Expected hexadecimal digits only, and found {stray:?}"
        );
    }
    let (pairs, odd) = text.as_bytes().as_chunks::<2>();
    assert!(
        odd.is_empty(),
        "the hexadecimal text: Got {text:?}, Expected two digits for each byte, and found an odd digit at the end"
    );
    pairs
        .iter()
        .map(|pair| digit(pair[0]) * 16 + digit(pair[1]))
        .collect()
}

/// The value of one hexadecimal digit, and 0 for any other character.
const fn digit(character: u8) -> u8 {
    match character {
        b'0'..=b'9' => character - b'0',
        b'a'..=b'f' => character - b'a' + 10,
        b'A'..=b'F' => character - b'A' + 10,
        _ => 0,
    }
}
