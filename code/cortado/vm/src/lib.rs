//! cortado's virtual machine. Chapter 4: classes from the class path,
//! static methods, and an interpreter for everything they can do without
//! objects; chapter 5 adds the heap.
#![deny(unsafe_code)]

mod abort;
pub mod arith;
mod class;
mod interp;
mod natives;
mod op;
mod runtime;

pub use abort::{Abort, Kind};
pub use class::{Class, ClassId, ClassPath, Method};
pub use runtime::{Trace, Vm};

#[cfg(test)]
mod tests;
