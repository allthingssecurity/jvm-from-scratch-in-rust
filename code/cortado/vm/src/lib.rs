//! cortado's virtual machine: classes from the class path, an interpreter,
//! (from chapter 5) a heap of objects and arrays, and (from chapter 6)
//! virtual and interface calls through vtables and itables, (from
//! chapter 7) exceptions, and (from chapter 8) class loaders, java.base
//! from lib/modules, linking and initialization, and (from chapter 9) the
//! verifier, and (from chapter 10) the boot of java.base: Strings, Class
//! objects, the natives in Rust, real exceptions, and (from chapter 11)
//! invokedynamic and method handles, and (from chapter 12) modules,
//! reflection and JNI, and (from chapter 13) a garbage collector, (from
//! chapter 15) threads, (from chapter 16) a template JIT, (from chapter
//! 17) an optimizing JIT, and (chapter 20) jar files, java.util.zip and
//! NIO's sockets and epoll. `unsafe` code lives in `heap`, `jni`,
//! `safepoint`, `signals`, `jit_rt` and `os` only.
#![deny(unsafe_code)]

mod abort;
pub mod arith;
mod boot;
mod call;
mod census;
mod class;
mod exception;
mod gc;
mod heap;
mod init;
mod interp;
mod invoke;
// Chapter 16: the template JIT's hooks and helpers.
mod jit;
mod jit_rt;
mod jni;
mod jni_table;
mod link;
mod loader;
mod memory;
mod mirror;
mod module;
mod monitor;
mod natives;
mod npe;
mod object;
mod op;
mod opt;
mod os;
mod reflect;
mod runtime;
mod safepoint;
mod signals;
mod string;
mod sync;
mod thread;
mod verify;
mod vtype;

pub use abort::{Abort, Kind};
pub use class::{BootPath, Class, ClassId, ClassPath, Loader, Method};
pub use gc::DEFAULT_INITIAL;
pub use heap::WEAK_VOLATILE;
pub use interp::Thread;
pub use jit::{JitOptions, trace_jit};
pub use runtime::{DEFAULT_HEAP, Props, Shared, Trace, Verify, Vm};

#[cfg(test)]
mod tests;
