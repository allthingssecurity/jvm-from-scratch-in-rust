//! Reading Java class files (JVMS chapter 4).
//!
//! `ClassFile::parse` turns the bytes of a class file into Rust values or
//! an `Error` with the offset of the problem. It never panics and never
//! reads out of bounds, whatever the input; there is no `unsafe` here.
#![forbid(unsafe_code)]

pub mod annotation;
pub mod attribute;
pub mod bytecode;
mod class;
pub mod constant;
pub mod descriptor;
mod error;
pub mod jfmt;
pub mod mutf8;
mod reader;
pub mod stackmap;

pub use attribute::Attribute;
pub use class::{ClassFile, MAX_MAJOR, Member, access};
pub use constant::{Constant, ConstantPool};
pub use error::{Error, Reason, Result};

/// The first four bytes of every class file (JVMS 4.1).
pub const MAGIC: u32 = 0xCAFE_BABE;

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
mod tests;
