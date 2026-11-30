//! cortado's virtual machine: classes from the class path, an interpreter,
//! (from chapter 5) a heap of objects and arrays, and (from chapter 6)
//! virtual and interface calls through vtables and itables, (from
//! chapter 7) exceptions, and (from chapter 8) class loaders, java.base
//! from lib/modules, linking and initialization, and (from chapter 9) the
//! verifier. `unsafe` code lives in `heap` only.
#![deny(unsafe_code)]

mod abort;
pub mod arith;
mod class;
mod exception;
mod heap;
mod init;
mod interp;
mod link;
mod loader;
mod natives;
mod npe;
mod object;
mod op;
mod runtime;
mod verify;
mod vtype;

pub use abort::{Abort, Kind};
pub use class::{BootPath, Class, ClassId, ClassPath, Loader, Method};
pub use runtime::{DEFAULT_HEAP, Trace, Verify, Vm};

#[cfg(test)]
mod tests;
