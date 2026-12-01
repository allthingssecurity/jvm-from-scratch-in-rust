//! Native methods: Java methods declared `native` whose body is Rust.
//!
//! java.base declares 703 native methods. HotSpot finds each one
//! the first time it is called, either among the functions a class
//! registered with RegisterNatives (System, Class, Thread, Unsafe and a
//! few others do that in their static initializers) or by its JNI name
//! in libjava.so. cortado has no JNI before chapter 12: every native the
//! boot and our programs reach is a Rust function here, looked up by
//! class, name and descriptor when the class is loaded. The submodules
//! follow the JDK's packages.
use crate::abort::Abort;
use crate::heap::Ref;
use crate::interp::Thread;
use crate::runtime::Vm;

mod invoke;
mod io;
mod lang;
mod loader;
mod misc;
mod module;
mod props;
mod reflect;
mod thread;
mod throwable;
mod unsafe_;

/// A native method gets the VM, the calling thread and its argument
/// slots (`this` first, a long or double in two), and returns its value
/// in a slot (ignored for a void method).
pub type Native = fn(&mut Vm, &mut Thread, &[u64]) -> Result<u64, Abort>;

/// The Rust function behind `class.name descriptor`, if there is one.
pub fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    lang::lookup(class, name, desc)
        .or_else(|| thread::lookup(class, name, desc))
        .or_else(|| throwable::lookup(class, name, desc))
        .or_else(|| unsafe_::lookup(class, name, desc))
        .or_else(|| misc::lookup(class, name, desc))
        .or_else(|| props::lookup(class, name, desc))
        .or_else(|| reflect::lookup(class, name, desc))
        .or_else(|| io::lookup(class, name, desc))
        .or_else(|| invoke::lookup(class, name, desc))
        .or_else(|| module::lookup(class, name, desc))
        .or_else(|| loader::lookup(class, name, desc))
}

/// The registerNatives of the classes that have one: HotSpot binds
/// their natives in bulk when it runs; cortado's are bound already.
fn nothing(_: &mut Vm, _: &mut Thread, _: &[u64]) -> Result<u64, Abort> {
    Ok(0)
}

/// The chapter that adds a native cortado does not have yet, judged by
/// its class: method handles are chapter 11's, reflection, class loaders
/// and modules chapter 12's, monitors and parking chapter 15's.
pub(crate) fn chapter_of(class: &str, name: &str) -> u32 {
    if class.starts_with("java/lang/invoke/") {
        11
    } else if matches!(name, "wait0" | "park" | "unpark") {
        15
    } else if class.contains("reflect")
        || class == "java/lang/ClassLoader"
        || class == "java/lang/Module"
        || name.starts_with("getDeclared")
    {
        12
    } else {
        0
    }
}

/// Slot helpers: a reference, an int, a long (two slots, value in the
/// first) and a boolean as a native's arguments hold them, and back.
pub(crate) fn r(v: u64) -> Ref {
    v as Ref
}

pub(crate) fn int(v: i32) -> u64 {
    u64::from(v as u32)
}

pub(crate) fn boolean(b: bool) -> u64 {
    u64::from(b)
}

pub(crate) fn reference(r: Ref) -> u64 {
    u64::from(r)
}

/// What a native throws when an argument it needs is null.
pub(crate) fn npe() -> Abort {
    Abort::exception("java.lang.NullPointerException", "")
}
