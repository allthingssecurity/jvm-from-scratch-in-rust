//! Modified UTF-8, the encoding of every string in a class file
//! (JVMS 4.4.7).
//!
//! It differs from standard UTF-8 in two ways: the character U+0000 is
//! written as the two bytes C0 80, so no string contains a zero byte, and
//! a character outside the Basic Multilingual Plane is written as its two
//! UTF-16 surrogates, three bytes each, instead of one 4-byte sequence.
//! So decoding yields UTF-16 code units, which is what a Java String
//! holds, and those may include a surrogate without its partner.

/// Decodes modified UTF-8 into UTF-16 code units. On malformed input,
/// returns the index of the first byte that is wrong.
pub fn decode(b: &[u8]) -> Result<Vec<u16>, usize> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&x) = b.get(i) {
        let unit = match x {
            // JVMS 4.4.7: "No byte may have the value (byte)0".
            0x01..=0x7f => {
                i += 1;
                u16::from(x)
            }
            0xc0..=0xdf => {
                let y = continuation(b, i + 1)?;
                i += 2;
                (u16::from(x & 0x1f) << 6) | y
            }
            0xe0..=0xef => {
                let y = continuation(b, i + 1)?;
                let z = continuation(b, i + 2)?;
                i += 3;
                (u16::from(x & 0x0f) << 12) | (y << 6) | z
            }
            // A zero byte, a continuation byte with no lead byte, or a
            // 4-byte lead byte (F0 to FF), which modified UTF-8 never uses.
            _ => return Err(i),
        };
        out.push(unit);
    }
    Ok(out)
}

fn continuation(b: &[u8], i: usize) -> Result<u16, usize> {
    match b.get(i) {
        Some(&c) if c & 0xc0 == 0x80 => Ok(u16::from(c & 0x3f)),
        _ => Err(i),
    }
}

/// A Rust string for UTF-16 code units. A surrogate without its partner
/// cannot be in a Rust string; it becomes U+FFFD.
pub fn to_string_lossy(units: &[u16]) -> String {
    char::decode_utf16(units.iter().copied())
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_and_the_two_byte_zero() {
        assert_eq!(decode(b"Hi").unwrap(), [0x48, 0x69]);
        assert_eq!(decode(&[0x41, 0xc0, 0x80, 0x42]).unwrap(), [65, 0, 66]);
    }

    #[test]
    fn supplementary_characters_are_surrogate_pairs() {
        // U+1F600 is D83D DE00 in UTF-16; each surrogate takes 3 bytes.
        let b = [0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80];
        let units = decode(&b).unwrap();
        assert_eq!(units, [0xd83d, 0xde00]);
        assert_eq!(to_string_lossy(&units), "\u{1f600}");
        // A lone surrogate is legal in a class file, not in a Rust str.
        assert_eq!(to_string_lossy(&units[..1]), "\u{fffd}");
    }

    #[test]
    fn malformed_bytes_are_located() {
        assert_eq!(decode(&[0x41, 0x00]), Err(1)); // a raw zero byte
        assert_eq!(decode(&[0xf0, 0x9f, 0x98, 0x80]), Err(0)); // UTF-8
        assert_eq!(decode(&[0x41, 0xc3]), Err(2)); // cut short
        assert_eq!(decode(&[0xe2, 0x28, 0xa1]), Err(1)); // not 10xxxxxx
        assert_eq!(decode(&[0x80]), Err(0)); // no lead byte
    }
}
