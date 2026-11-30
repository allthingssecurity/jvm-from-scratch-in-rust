//! What stops a Java program in cortado before chapter 7 can throw.
//!
//! When the JVMS says "throw ArithmeticException", a JVM throws it and the
//! program may catch it. cortado has no exceptions until chapter 7, so for
//! now each such case ends the program with an `Abort` that names the
//! exception HotSpot would throw, with HotSpot's message, and the stack of
//! Java frames it happened in. A case cortado does not implement yet is an
//! `Abort` too, one that names the chapter that implements it.
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Abort {
    pub kind: Kind,
    /// The innermost Java frames, as `Class.method(pc N)`: at most 1024,
    /// HotSpot's default MaxJavaStackTraceDepth.
    pub stack: Vec<String>,
    /// How many frames there were in all.
    pub depth: usize,
}

/// Frames an abort prints; the rest are counted.
const SHOWN: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// The exception a JVM throws here (`java.lang.ArithmeticException`)
    /// and its message.
    Exception(&'static str, String),
    /// Something cortado does not do yet, and the chapter that adds it.
    Unsupported(String, u32),
}

impl Abort {
    pub fn exception(class: &'static str, message: impl Into<String>) -> Abort {
        Abort {
            kind: Kind::Exception(class, message.into()),
            stack: Vec::new(),
            depth: 0,
        }
    }

    pub fn unsupported(what: impl Into<String>, chapter: u32) -> Abort {
        Abort {
            kind: Kind::Unsupported(what.into(), chapter),
            stack: Vec::new(),
            depth: 0,
        }
    }

    /// The name of the exception, if this abort stands for one.
    pub fn exception_class(&self) -> Option<&'static str> {
        match self.kind {
            Kind::Exception(c, _) => Some(c),
            Kind::Unsupported(..) => None,
        }
    }
}

/// JVMS 6.5 idiv, irem, ldiv, lrem: a zero divisor throws this.
pub fn division_by_zero() -> Abort {
    Abort::exception("java.lang.ArithmeticException", "/ by zero")
}

impl fmt::Display for Abort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            Kind::Exception(class, msg) if msg.is_empty() => {
                write!(f, "{class}")
            }
            Kind::Exception(class, msg) => write!(f, "{class}: {msg}"),
            Kind::Unsupported(what, ch) => {
                write!(f, "{what} is not implemented yet (chapter {ch})")
            }
        }?;
        for frame in self.stack.iter().take(SHOWN) {
            write!(f, "\n\tat {frame}")?;
        }
        if self.depth > SHOWN {
            write!(f, "\n\t... ({} frames in all)", self.depth)?;
        }
        Ok(())
    }
}
