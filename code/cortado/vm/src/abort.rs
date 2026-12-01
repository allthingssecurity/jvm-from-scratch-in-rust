//! What goes wrong while cortado runs a Java program.
//!
//! When the JVMS says "throw ArithmeticException", the VM code that finds
//! the problem returns an `Abort` of kind `Exception`, naming the class and
//! HotSpot's message. Since chapter 7 the interpreter turns it into a Java
//! object and throws it (exception.rs); an exception no frame catches comes
//! back as kind `Thrown`. A case cortado does not implement yet is an
//! `Abort` that names the chapter that implements it, and stops the VM.
use crate::heap::Ref;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Abort {
    pub kind: Kind,
    /// The innermost Java frames, as `Class.method(pc N)`: at most 1024,
    /// HotSpot's default MaxJavaStackTraceDepth.
    pub stack: Vec<String>,
    /// How many frames there were in all.
    pub depth: usize,
    /// Chapter 19: the exception's cause, when HotSpot gives one (a class
    /// loader's ClassNotFoundException under a NoClassDefFoundError).
    pub cause: Option<Box<Abort>>,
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
    /// A Java exception that no frame caught: the thread is over.
    Thrown(Ref),
}

impl Abort {
    pub fn exception(class: &'static str, message: impl Into<String>) -> Abort {
        Abort {
            kind: Kind::Exception(class, message.into()),
            stack: Vec::new(),
            depth: 0,
            cause: None,
        }
    }

    /// athrow of the exception object `r`.
    pub fn thrown(r: Ref) -> Abort {
        Abort {
            kind: Kind::Thrown(r),
            stack: Vec::new(),
            depth: 0,
            cause: None,
        }
    }

    pub fn unsupported(what: impl Into<String>, chapter: u32) -> Abort {
        Abort {
            kind: Kind::Unsupported(what.into(), chapter),
            stack: Vec::new(),
            depth: 0,
            cause: None,
        }
    }

    /// The name of the exception, if this abort stands for one.
    pub fn exception_class(&self) -> Option<&'static str> {
        match self.kind {
            Kind::Exception(c, _) => Some(c),
            _ => None,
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
            // Chapter 0: something no chapter of this book implements.
            Kind::Unsupported(what, 0) => {
                write!(f, "{what} is not implemented")
            }
            Kind::Unsupported(what, ch) => {
                write!(f, "{what} is not implemented yet (chapter {ch})")
            }
            Kind::Thrown(r) => write!(f, "an exception (object at {r})"),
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
