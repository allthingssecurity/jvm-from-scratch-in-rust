//! Jar files and what is inside them: the zip format's central directory
//! (PKWARE's APPNOTE.TXT), inflate (RFC 1951) with zlib's wrapper (RFC
//! 1950), and the two checksums java.util.zip offers, CRC-32 and
//! Adler-32.
//!
//! HotSpot reads jar files through the JDK's libzip.so, which is zlib.
//! Since JDK 9 the JDK's ZipFile reads the central directory in Java and
//! calls C only to inflate; cortado's java.util.zip natives (chapter 20)
//! stand on this crate, and so does the class path when it names a jar.
//!
//! Like the classfile and jimage crates, this one never panics and never
//! reads out of bounds, whatever the input: every problem is an `Error`
//! that says what was wrong and at which offset. There is no `unsafe`.
#![forbid(unsafe_code)]

mod archive;
mod checksum;
mod inflate;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(dead_code)] // made by the JDK; not every number is checked
#[allow(clippy::useless_concat)] // one concat! per stream, however short
mod vectors;

pub use archive::{Archive, Entry};
pub use checksum::{Adler32, Crc32, adler32, crc32};
pub use inflate::{Inflater, Progress, inflate_raw};

/// What was wrong, and where: a byte offset in the input (the deflate
/// stream, or the zip file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub offset: u64,
    pub what: String,
}

impl Error {
    pub(crate) fn at(offset: u64, what: impl Into<String>) -> Error {
        Error {
            offset,
            what: what.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (at offset {})", self.what, self.offset)
    }
}

impl std::error::Error for Error {}
