//! cortado's virtual machine: classes from the class path, an interpreter,
//! (from chapter 5) a heap of objects and arrays, and (from chapter 6)
//! virtual and interface calls through vtables and itables, and (from
//! chapter 7) exceptions. `unsafe` code lives in `heap` only.
#![deny(unsafe_code)]

mod abort;
pub mod arith;
mod class;
mod exception;
mod heap;
mod interp;
mod link;
mod natives;
mod npe;
mod object;
mod op;
mod runtime;

pub use abort::{Abort, Kind};
pub use class::{Class, ClassId, ClassPath, Method};
pub use runtime::{DEFAULT_HEAP, Trace, Vm};

#[cfg(test)]
mod tests;
