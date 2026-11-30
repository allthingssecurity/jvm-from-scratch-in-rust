//! What went wrong in a jimage file, and where.
use std::fmt;

/// A problem with the image: the byte offset in the file where it was
/// found, and the reason. Every error in this crate is one of these; no
/// input makes it panic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub offset: u64,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// The file could not be read (the operating system's message).
    Io(String),
    /// A structure needs `wanted` bytes; the file has `left` from here.
    Truncated { wanted: u64, left: u64 },
    /// The first four bytes are 0xCAFEDADA in neither byte order.
    BadMagic(u32),
    /// A version other than 1.0 (imageFile.hpp: MAJOR_VERSION 1,
    /// MINOR_VERSION 0).
    UnsupportedVersion { major: u16, minor: u16 },
    /// A header field that makes no sense (a table length of 0).
    BadHeader(&'static str),
    /// A location attribute of a kind that does not exist (kinds are 0 to
    /// 7), or one that runs past the end of the attribute data.
    BadAttribute(u8),
    /// A string offset outside the strings, a string with no terminating
    /// zero byte, or bytes that are not UTF-8.
    BadString,
    /// A redirect entry that points outside the table.
    BadRedirect(i32),
    /// The resource is compressed by this decompressor; Ubuntu's JDK has
    /// no compressed resources and cortado has no decompressor.
    Compressed(String),
}

impl Error {
    pub fn new(offset: u64, reason: Reason) -> Error {
        Error { offset, reason }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reason::Io(e) => write!(f, "{e}"),
            Reason::Truncated { wanted, left } => {
                write!(f, "truncated: need {wanted} bytes, {left} left")
            }
            Reason::BadMagic(m) => write!(f, "bad magic 0x{m:08x}"),
            Reason::UnsupportedVersion { major, minor } => {
                write!(f, "unsupported version {major}.{minor}")
            }
            Reason::BadHeader(why) => write!(f, "bad header: {why}"),
            Reason::BadAttribute(b) => {
                write!(f, "bad location attribute byte 0x{b:02x}")
            }
            Reason::BadString => write!(f, "bad string"),
            Reason::BadRedirect(r) => write!(f, "bad redirect {r}"),
            Reason::Compressed(d) => {
                write!(f, "compressed resource ({d}): not supported")
            }
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at byte {}: {}", self.offset, self.reason)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
