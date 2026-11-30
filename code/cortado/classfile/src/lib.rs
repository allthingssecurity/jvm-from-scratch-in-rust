//! Reading Java class files (JVMS chapter 4).
//!
//! Chapter 2 reads only the first eight bytes: the magic number and the
//! version. Chapter 3 grows this crate into a parser for the whole file.
#![forbid(unsafe_code)]

use std::fmt;

/// The first four bytes of every class file (JVMS 4.1).
pub const MAGIC: u32 = 0xCAFE_BABE;

/// The fixed start of a class file (JVMS 4.1): `magic`, `minor_version`,
/// `major_version`, all big-endian.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub magic: u32,
    pub minor: u16,
    pub major: u16,
}

/// Why a file is not a class file. The parser returns this instead of
/// panicking, whatever bytes it is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The file ends before the eight bytes of the header.
    Truncated { len: usize },
    /// The first four bytes are not 0xCAFEBABE.
    BadMagic(u32),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Truncated { len } => {
                write!(f, "truncated: {len} bytes, a header needs 8")
            }
            Error::BadMagic(m) => {
                write!(f, "bad magic 0x{m:08x}, expected 0x{MAGIC:08x}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// Reads the header. `get` and `try_into` check the length, so a short
/// file is an error, never an out-of-bounds panic.
pub fn read_header(bytes: &[u8]) -> Result<Header, Error> {
    let b: [u8; 8] = bytes
        .get(..8)
        .and_then(|s| s.try_into().ok())
        .ok_or(Error::Truncated { len: bytes.len() })?;
    let magic = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    if magic != MAGIC {
        return Err(Error::BadMagic(magic));
    }
    Ok(Header {
        magic,
        minor: u16::from_be_bytes([b[4], b[5]]),
        major: u16::from_be_bytes([b[6], b[7]]),
    })
}

/// The Java release whose class files carry this major version
/// (JVMS Table 4.1-A): 45 is JDK 1.1, 52 is Java 8, 65 is Java 21.
pub fn java_release(major: u16) -> Option<String> {
    match major {
        45 => Some("JDK 1.1".to_string()),
        46..=48 => Some(format!("JDK 1.{}", major - 44)),
        49 => Some("Java SE 5.0".to_string()),
        50..=65 => Some(format!("Java SE {}", major - 44)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_java_21_header() {
        let b = [0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65, 0, 0x1d];
        let h = read_header(&b).unwrap();
        assert_eq!((h.magic, h.minor, h.major), (MAGIC, 0, 65));
        assert_eq!(java_release(h.major).unwrap(), "Java SE 21");
    }

    #[test]
    fn short_or_foreign_files_are_errors() {
        assert_eq!(
            read_header(&[0xca, 0xfe]),
            Err(Error::Truncated { len: 2 })
        );
        let elf = [0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
        assert_eq!(read_header(&elf), Err(Error::BadMagic(0x7f45_4c46)));
    }

    #[test]
    fn release_names() {
        assert_eq!(java_release(52).unwrap(), "Java SE 8");
        assert_eq!(java_release(61).unwrap(), "Java SE 17");
        assert_eq!(java_release(49).unwrap(), "Java SE 5.0");
        assert_eq!(java_release(46).unwrap(), "JDK 1.2");
        assert_eq!(java_release(66), None);
    }
}
