//! cortado's virtual machine: classes from the class path, an interpreter,
//! and (from chapter 5) a heap of objects and arrays. `unsafe` code lives
//! in `heap` only.
#![deny(unsafe_code)]

mod abort;
pub mod arith;
mod class;
mod heap;
mod interp;
mod natives;
mod object;
mod op;
mod runtime;

pub use abort::{Abort, Kind};
pub use class::{Class, ClassId, ClassPath, Method};
pub use runtime::{DEFAULT_HEAP, Trace, Vm};

#[cfg(test)]
mod tests;
