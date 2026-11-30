//! What went wrong in a class file, and where.
use std::fmt;

/// A class file the parser refused: the byte offset where the problem was
/// found and the reason. Every parse error in this crate is one of these;
/// none of them is a panic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub offset: usize,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// The structure needs `wanted` more bytes; only `left` remain.
    Truncated { wanted: usize, left: usize },
    /// The first four bytes are not 0xCAFEBABE (JVMS 4.1).
    BadMagic(u32),
    /// A version this JVM does not implement (JVMS 4.1: 45 to 65).
    UnsupportedVersion { major: u16, minor: u16 },
    /// A constant pool tag that JVMS Table 4.4-B does not define.
    BadTag(u8),
    /// A constant pool index that is out of range or names the wrong
    /// kind of entry.
    BadIndex { index: u16, want: &'static str },
    /// Bytes that are not modified UTF-8 (JVMS 4.4.7).
    BadUtf8,
    /// A field or method descriptor that breaks the grammar of JVMS 4.3.
    BadDescriptor(String),
    /// Bytes left over at the end of an attribute or of the file.
    ExtraBytes(usize),
    /// Any other structural rule of JVMS chapter 4, named.
    Invalid(&'static str),
}

impl Error {
    pub fn new(offset: usize, reason: Reason) -> Error {
        Error { offset, reason }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reason::Truncated { wanted, left } => {
                write!(f, "truncated: need {wanted} bytes, {left} left")
            }
            Reason::BadMagic(m) => write!(f, "bad magic 0x{m:08x}"),
            Reason::UnsupportedVersion { major, minor } => {
                write!(f, "unsupported version {major}.{minor}")
            }
            Reason::BadTag(t) => write!(f, "bad constant pool tag {t}"),
            Reason::BadIndex { index, want } => {
                write!(f, "constant pool index {index} is not {want}")
            }
            Reason::BadUtf8 => write!(f, "malformed modified UTF-8"),
            Reason::BadDescriptor(d) => write!(f, "bad descriptor {d:?}"),
            Reason::ExtraBytes(n) => write!(f, "{n} bytes too many"),
            Reason::Invalid(why) => write!(f, "{why}"),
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
