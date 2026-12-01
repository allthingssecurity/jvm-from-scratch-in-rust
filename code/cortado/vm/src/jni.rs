//! JNI, the Java Native Interface (chapter 12): native methods written in
//! C, in a shared library the program loads with System.loadLibrary.
//!
//! Three things make it work. A **JNIEnv**: a pointer to a pointer to a
//! table of 235 function pointers, in the order of the JDK's jni.h, which
//! the C code calls to do anything with Java objects. **Handles**: C code
//! never sees a reference, it sees an index into a table of the VM's,
//! so that the collector (chapter 13) knows what C holds and the C code
//! cannot forge one. And a **call** into C with whatever arguments the
//! method's descriptor gives, which Rust has no syntax for: cortado calls
//! every native through one function type with all six integer
//! registers, all eight vector registers and sixteen stack slots of the
//! x86-64 System V convention, filled from the descriptor.
//!
//! All of cortado's JNI `unsafe` code is in this module.
#![allow(unsafe_code)]

use crate::abort::{Abort, Kind as AbortKind};
use crate::class::{ClassId, Loader, Method, MethodRef};
use crate::heap::Ref;
use crate::interp::Thread;
use crate::object::{self, Kind};
use crate::runtime::Vm;
use classfile::descriptor::{self, FieldType};
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::{Arc, Mutex};

/// JNI_VERSION_21, what GetVersion answers.
pub(crate) const JNI_VERSION: i32 = 0x0015_0000;
const JNI_OK: i32 = 0;
const JNI_ERR: i32 = -1;
const JNI_EDETACHED: i32 = -2;
const JNI_COMMIT: i32 = 1;
const JNI_ABORT: i32 = 2;

type Jobj = *mut c_void;
type Env = *mut JniEnv;

/// What a `JNIEnv *` points to. C code reads only the first field, the
/// function table; the rest is cortado's, found again from the `env`
/// argument every JNI function gets.
#[repr(C)]
pub(crate) struct JniEnv {
    functions: *const Table,
    vm: *mut Vm,
    thread: *mut Thread,
    /// The loader of the native method's class, for FindClass.
    loader: Loader,
}

/// The function table: 4 reserved entries, then GetVersion (index 4)
/// to IsVirtualThread (234), as jni.h orders them (jni.rs builds it).
#[repr(C)]
pub(crate) struct Table(pub [*const c_void; 235]);

// SAFETY: the table is a constant array of function addresses that no
// one writes; sharing it between threads is sharing read-only data.
unsafe impl Sync for Table {}

/// What C code holds on one thread, and what the VM keeps for it: local
/// references (freed when the native returns), buffers handed out by
/// Get...Chars and Get...ArrayElements, and the exception a native has
/// pending. Global references are every thread's (`Globals`).
pub(crate) struct Handles {
    pub locals: Vec<Ref>,
    /// PushLocalFrame's marks.
    frames: Vec<usize>,
    buffers: HashMap<usize, usize>,
    /// A Java exception (Thrown) or a stop of cortado's, raised by a JNI
    /// function and handed back when the native returns.
    pending: Option<Abort>,
    pub globals: Arc<Mutex<Globals>>,
}

/// The global references, which any thread may make and use, and the
/// libraries loaded (chapter 15: shared, behind a lock).
#[derive(Default)]
pub(crate) struct Globals {
    pub refs: Vec<Ref>,
    /// Which globals are weak (chapter 14: they do not keep their
    /// object alive).
    weak: Vec<bool>,
    free: Vec<usize>,
    /// Libraries opened, by path, and their handles.
    pub libraries: Vec<(String, usize)>,
}

// A jobject is an index into one of the two tables, plus one, shifted
// left by 3; its low bits are HotSpot's tags (jniHandles.hpp): 0 for a
// local reference, 2 for a global one, 1 for a weak global one. Null is
// null.
const GLOBAL: usize = 2;
const WEAK: usize = 1;

impl Globals {
    /// The strong global references, for the collector, which `f` may
    /// rewrite (a moving collector, chapter 14).
    pub(crate) fn each_root(&mut self, f: &mut dyn FnMut(&mut Ref)) {
        for (g, &weak) in self.refs.iter_mut().zip(&self.weak) {
            if !weak && *g != 0 {
                f(g);
            }
        }
    }

    /// The weak global references after a collection: `alive` gives an
    /// object's new address, or 0 if it died, and the reference is
    /// cleared (HotSpot's WeakProcessor does the same for its weak
    /// handles).
    pub(crate) fn update_weak(&mut self, alive: impl Fn(Ref) -> Ref) {
        for (g, &weak) in self.refs.iter_mut().zip(&self.weak) {
            if weak && *g != 0 {
                *g = alive(*g);
            }
        }
    }
}

impl Handles {
    pub(crate) fn new(globals: Arc<Mutex<Globals>>) -> Handles {
        Handles {
            locals: Vec::new(),
            frames: Vec::new(),
            buffers: HashMap::new(),
            pending: None,
            globals,
        }
    }

    /// What this thread's C code holds, for the collector: its local
    /// references and the pending exception.
    pub(crate) fn each_root(&mut self, f: &mut dyn FnMut(&mut Ref)) {
        self.locals.iter_mut().for_each(&mut *f);
        if let Some(Abort {
            kind: AbortKind::Thrown(r),
            ..
        }) = &mut self.pending
        {
            f(r);
        }
    }

    fn local(&mut self, r: Ref) -> Jobj {
        if r == 0 {
            return std::ptr::null_mut();
        }
        self.locals.push(r);
        (self.locals.len() << 3) as Jobj
    }

    fn global(&mut self, r: Ref, tag: usize) -> Jobj {
        if r == 0 {
            return std::ptr::null_mut();
        }
        let mut g = self.globals.lock().expect("JNI globals");
        let i = match g.free.pop() {
            Some(i) => {
                g.refs[i] = r;
                g.weak[i] = tag == WEAK;
                i
            }
            None => {
                g.refs.push(r);
                g.weak.push(tag == WEAK);
                g.refs.len() - 1
            }
        };
        (((i + 1) << 3) | tag) as Jobj
    }

    /// The reference behind a handle. A handle that is not one (freed,
    /// from another native's frame, made up) is a fatal error: there is
    /// no object to go on with.
    fn get(&self, o: Jobj) -> Ref {
        let v = o as usize;
        if v == 0 {
            return 0;
        }
        let i = (v >> 3) - 1;
        if v & 3 == 0 {
            return match self.locals.get(i) {
                Some(&r) if r != 0 => r,
                _ => fatal(&format!("bad JNI reference {v:#x}")),
            };
        }
        let g = self.globals.lock().expect("JNI globals");
        match g.refs.get(i) {
            Some(&r) if r != 0 => r,
            // A weak global whose object the collector freed is null
            // (JNI's NewWeakGlobalRef).
            Some(_) if v & 3 == WEAK && g.weak.get(i) == Some(&true) => 0,
            _ => fatal(&format!("bad JNI reference {v:#x}")),
        }
    }

    fn delete_global(&mut self, o: Jobj) {
        let v = o as usize;
        if v & 3 != 0 && v >> 3 > 0 {
            let i = (v >> 3) - 1;
            let mut g = self.globals.lock().expect("JNI globals");
            if let Some(r) = g.refs.get_mut(i) {
                *r = 0;
                g.weak[i] = false;
                g.free.push(i);
            }
        }
    }
}

/// A JNI error that leaves no way to continue (FatalError, a bad
/// handle): HotSpot prints and aborts the process too.
fn fatal(msg: &str) -> ! {
    eprintln!("FATAL ERROR in native method: {msg}");
    std::process::abort()
}

thread_local! {
    /// The JNIEnv of the native running now (GetEnv answers with it).
    static CURRENT: Cell<Env> = const { Cell::new(std::ptr::null_mut()) };
}

/// The VM, thread and env behind an `env` argument.
///
/// # Safety
/// `env` must be a JNIEnv that `with_env` made and that is still live,
/// which is the case while the native it was made for runs: JNI says an
/// env is only valid in its own thread during that call.
unsafe fn ctx<'a>(env: Env) -> (&'a mut Vm, &'a mut Thread, Loader) {
    // SAFETY: by the caller's promise env points to a live JniEnv whose
    // vm and thread pointers were made from the &mut references
    // `with_env` holds and does not use while C runs; nothing else
    // reaches the Vm or Thread meanwhile (one thread), so these are the
    // only live references to them.
    unsafe {
        let e = &*env;
        (&mut *e.vm, &mut *e.thread, e.loader)
    }
}

impl Vm {
    /// Runs `f` with a JNIEnv for the native method or library of
    /// `loader`, a fresh frame of local references around it, and the
    /// pending exception, if any, turned into an Err afterwards.
    fn with_env<R>(
        &mut self,
        t: &mut Thread,
        loader: Loader,
        f: impl FnOnce(Env) -> R,
    ) -> Result<R, Abort> {
        let mark = self.jni.locals.len();
        let frames = self.jni.frames.len();
        let mut env = JniEnv {
            functions: &crate::jni_table::FUNCTIONS,
            vm: self,
            thread: t,
            loader,
        };
        let e: Env = &mut env;
        let outer = CURRENT.with(|c| c.replace(e));
        let r = f(e);
        CURRENT.with(|c| c.set(outer));
        self.jni.locals.truncate(mark);
        self.jni.frames.truncate(frames);
        match self.jni.pending.take() {
            Some(p) => Err(p),
            None => Ok(r),
        }
    }

    /// Calls the C function at `addr` for native method `m` with argument
    /// slots `args` (`this` first, a long or double in two slots), the
    /// way HotSpot's native wrapper does: a JNIEnv first, then `this` or
    /// the class as a handle, then the arguments; the result narrowed to
    /// the method's return type.
    pub(crate) fn call_jni(
        &mut self,
        t: &mut Thread,
        m: &Method,
        addr: usize,
        args: &[u64],
    ) -> Result<u64, Abort> {
        let Some(d) = descriptor::method(&m.descriptor) else {
            return Err(Abort::exception(
                "java.lang.InternalError",
                "descriptor",
            ));
        };
        let class_mirror = if m.is_static() {
            self.mirror(m.class)?
        } else {
            0
        };
        let ret = d.ret.clone();
        let loader = m.loader;
        let mut a = Abi::default();
        let mut rest = args;
        let first = if m.is_static() {
            class_mirror
        } else {
            let this = rest[0] as Ref;
            rest = &rest[1..];
            this
        };
        let mut slots = Vec::new();
        slots.push((false, u64::from(first), true));
        for p in &d.params {
            let v = rest[0];
            rest = &rest[p.slots()..];
            match p {
                FieldType::Float => slots.push((true, v & 0xffff_ffff, false)),
                FieldType::Double => slots.push((true, v, false)),
                FieldType::Object(_) | FieldType::Array(_) => {
                    slots.push((false, v, true))
                }
                FieldType::Long => slots.push((false, v, false)),
                _ => slots.push((false, u64::from(v as i32 as u32), false)),
            }
        }
        let float_ret =
            matches!(ret, Some(FieldType::Float | FieldType::Double));
        let ref_ret =
            matches!(ret, Some(FieldType::Object(_) | FieldType::Array(_)));
        let raw = self.with_env(t, loader, |env| {
            // SAFETY: env is live for this call (with_env).
            let (vm, _, _) = unsafe { ctx(env) };
            a.int(env as u64);
            for &(float, v, is_ref) in &slots {
                if float {
                    a.float(v);
                } else if is_ref {
                    let h = vm.jni.local(v as Ref);
                    a.int(h as u64);
                } else {
                    a.int(v);
                }
            }
            // SAFETY: JNI's contract: the library's function for this
            // method takes (JNIEnv*, jobject or jclass, the parameters in
            // their C types) and returns the C type of the return type,
            // which is what Abi::call passes. HotSpot trusts the same
            // contract; a library that breaks it breaks either JVM.
            let raw = unsafe { a.call(addr, float_ret) };
            // A returned handle is resolved while its frame still exists.
            if ref_ret {
                u64::from(vm.jni.get(raw as Jobj))
            } else {
                raw
            }
        })?;
        Ok(match ret {
            None => 0,
            Some(FieldType::Boolean) => u64::from(raw & 0xff != 0),
            Some(FieldType::Byte) => u64::from(raw as i8 as i32 as u32),
            Some(FieldType::Char) => u64::from(raw as u16),
            Some(FieldType::Short) => u64::from(raw as i16 as i32 as u32),
            Some(FieldType::Int) => u64::from(raw as u32),
            Some(FieldType::Float) => raw & 0xffff_ffff,
            Some(FieldType::Long | FieldType::Double) => raw,
            Some(FieldType::Object(_) | FieldType::Array(_)) => raw,
        })
    }

    /// JNI_OnLoad of a library just opened, if it has one: its JNI
    /// version, or 1.1 (JNI_VERSION_1_1) when it has none.
    pub(crate) fn jni_on_load(
        &mut self,
        t: &mut Thread,
        handle: usize,
        loader: Loader,
    ) -> Result<i32, Abort> {
        let f = symbol(handle, "JNI_OnLoad");
        if f == 0 {
            return Ok(0x0001_0001);
        }
        self.with_env(t, loader, |_| {
            // SAFETY: JNI_OnLoad's type is fixed by the JNI
            // specification: jint JNI_OnLoad(JavaVM *vm, void *reserved).
            let on_load: extern "C" fn(*const JavaVm, *mut c_void) -> i32 =
                unsafe { std::mem::transmute(f) };
            on_load(&JAVA_VM, std::ptr::null_mut())
        })
    }
}

/// The registers and stack of an x86-64 System V call, filled in order:
/// integer and pointer arguments go to rdi, rsi, rdx, rcx, r8, r9, float
/// and double ones to xmm0 to xmm7, and whatever does not fit to the
/// stack in the order it comes (psABI 3.2.3).
#[derive(Default)]
struct Abi {
    ints: [u64; 6],
    n_ints: usize,
    floats: [u64; 8],
    n_floats: usize,
    stack: [u64; 16],
    n_stack: usize,
}

/// One function type for every native: six integers, eight doubles and
/// sixteen stack words. A callee that takes fewer arguments ignores the
/// rest, which System V allows since the caller removes them.
#[rustfmt::skip]
type Universal = unsafe extern "C" fn(
    u64, u64, u64, u64, u64, u64,
    f64, f64, f64, f64, f64, f64, f64, f64,
    u64, u64, u64, u64, u64, u64, u64, u64,
    u64, u64, u64, u64, u64, u64, u64, u64,
) -> u64;
/// The same, for a native that returns a float or double (in xmm0).
#[rustfmt::skip]
type UniversalF = unsafe extern "C" fn(
    u64, u64, u64, u64, u64, u64,
    f64, f64, f64, f64, f64, f64, f64, f64,
    u64, u64, u64, u64, u64, u64, u64, u64,
    u64, u64, u64, u64, u64, u64, u64, u64,
) -> f64;

impl Abi {
    fn int(&mut self, v: u64) {
        if self.n_ints < 6 {
            self.ints[self.n_ints] = v;
            self.n_ints += 1;
        } else {
            self.push(v);
        }
    }

    /// A float (its bits in the low half) or a double.
    fn float(&mut self, bits: u64) {
        if self.n_floats < 8 {
            self.floats[self.n_floats] = bits;
            self.n_floats += 1;
        } else {
            self.push(bits);
        }
    }

    fn push(&mut self, v: u64) {
        if self.n_stack == self.stack.len() {
            fatal("a native method with more arguments than cortado passes");
        }
        self.stack[self.n_stack] = v;
        self.n_stack += 1;
    }

    /// Calls `addr` and returns rax, or xmm0's bits if `float`.
    ///
    /// # Safety
    /// `addr` must be a function whose C signature takes the arguments
    /// as they were added, in their System V classes.
    unsafe fn call(&self, addr: usize, float: bool) -> u64 {
        let (i, s) = (&self.ints, &self.stack);
        let f = self.floats.map(f64::from_bits);
        if float {
            // SAFETY: by the caller's promise; see Universal.
            let g: UniversalF = unsafe { std::mem::transmute(addr) };
            let r = unsafe {
                g(
                    i[0], i[1], i[2], i[3], i[4], i[5], f[0], f[1], f[2], f[3],
                    f[4], f[5], f[6], f[7], s[0], s[1], s[2], s[3], s[4], s[5],
                    s[6], s[7], s[8], s[9], s[10], s[11], s[12], s[13], s[14],
                    s[15],
                )
            };
            r.to_bits()
        } else {
            // SAFETY: as above.
            let g: Universal = unsafe { std::mem::transmute(addr) };
            unsafe {
                g(
                    i[0], i[1], i[2], i[3], i[4], i[5], f[0], f[1], f[2], f[3],
                    f[4], f[5], f[6], f[7], s[0], s[1], s[2], s[3], s[4], s[5],
                    s[6], s[7], s[8], s[9], s[10], s[11], s[12], s[13], s[14],
                    s[15],
                )
            }
        }
    }
}

// ---- libraries: dlopen and dlsym, through libc ----

/// Opens a shared library (dlopen with RTLD_LAZY, as HotSpot's
/// os::dll_load does); the handle, or dlerror's message.
pub(crate) fn open_library(path: &str) -> Result<usize, String> {
    open(path, libc::RTLD_LAZY)
}

/// Opens a library whose symbols later libraries may link against
/// (RTLD_GLOBAL): chapter 12's experiment needs HotSpot's libjvm.so
/// that way, because the JDK's libzip.so and libjava.so depend on it.
pub(crate) fn open_global(path: &str) -> Result<usize, String> {
    open(path, libc::RTLD_LAZY | libc::RTLD_GLOBAL)
}

fn open(path: &str, flags: i32) -> Result<usize, String> {
    let Ok(c) = CString::new(path) else {
        return Err(format!("{path}: bad path"));
    };
    // SAFETY: c is a NUL-terminated string that outlives the call.
    // Opening a library runs its initializers, which is what loading a
    // library means; the library is the program's (or the JDK's) choice.
    let h = unsafe { libc::dlopen(c.as_ptr(), flags) };
    if h.is_null() {
        // SAFETY: dlerror returns null or a NUL-terminated string valid
        // until the next dl call on this thread; we copy it at once.
        let e = unsafe { libc::dlerror() };
        let msg = if e.is_null() {
            "dlopen failed".to_string()
        } else {
            // SAFETY: see above: a fresh NUL-terminated string from dlerror.
            unsafe { CStr::from_ptr(e) }.to_string_lossy().into_owned()
        };
        return Err(msg);
    }
    Ok(h as usize)
}

/// The address of `name` in the library `handle`, 0 if none.
pub(crate) fn symbol(handle: usize, name: &str) -> usize {
    let Ok(c) = CString::new(name) else { return 0 };
    // SAFETY: handle came from dlopen (or is RTLD_DEFAULT, 0); c is a
    // NUL-terminated string. dlsym only reads both.
    unsafe { libc::dlsym(handle as *mut c_void, c.as_ptr()) as usize }
}

// ---- the invocation interface: JavaVM, for JNI_OnLoad and GetEnv ----

#[repr(C)]
pub(crate) struct InvokeTable([*const c_void; 8]);
// SAFETY: read-only function addresses, as for Table.
unsafe impl Sync for InvokeTable {}

#[repr(C)]
pub(crate) struct JavaVm {
    functions: *const InvokeTable,
}
// SAFETY: one pointer to a constant table, never written.
unsafe impl Sync for JavaVm {}

static INVOKE: InvokeTable = InvokeTable([
    std::ptr::null(),
    std::ptr::null(),
    std::ptr::null(),
    destroy_java_vm as *const c_void,
    attach_current_thread as *const c_void,
    detach_current_thread as *const c_void,
    get_env as *const c_void,
    attach_current_thread as *const c_void,
]);

pub(crate) static JAVA_VM: JavaVm = JavaVm { functions: &INVOKE };

extern "C" fn destroy_java_vm(_: *const JavaVm) -> i32 {
    JNI_ERR
}

/// AttachCurrentThread: cortado has one thread, attached already; the
/// env of the native running now.
extern "C" fn attach_current_thread(
    _: *const JavaVm,
    penv: *mut Env,
    _: *mut c_void,
) -> i32 {
    get_env(std::ptr::null(), penv, JNI_VERSION)
}

extern "C" fn detach_current_thread(_: *const JavaVm) -> i32 {
    JNI_OK
}

extern "C" fn get_env(_: *const JavaVm, penv: *mut Env, _: i32) -> i32 {
    let e = CURRENT.with(Cell::get);
    if penv.is_null() {
        return JNI_ERR;
    }
    // SAFETY: JNI requires penv to point to writable storage for a
    // JNIEnv pointer.
    unsafe { *penv = e };
    if e.is_null() { JNI_EDETACHED } else { JNI_OK }
}

// ---- the JNI functions ----

/// A JNI function that went wrong in the VM: the exception becomes the
/// pending one (made into a Java object now, so ExceptionOccurred can
/// return it), a stop of cortado's waits for the native to return.
fn raise(vm: &mut Vm, t: &mut Thread, e: Abort) {
    let p = match &e.kind {
        AbortKind::Exception(class, msg) => {
            match vm.new_throwable(t, class, msg) {
                Ok(r) => Abort::thrown(r),
                Err(x) => x,
            }
        }
        _ => e,
    };
    if vm.jni.pending.is_none() {
        vm.jni.pending = Some(p);
    }
}

/// `?` for JNI functions: on error, raise it and return `$fail`.
macro_rules! jtry {
    ($vm:expr, $t:expr, $e:expr, $fail:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => {
                raise($vm, $t, e);
                return $fail;
            }
        }
    };
}

fn null() -> Jobj {
    std::ptr::null_mut()
}

/// A C string the C code passed.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated string.
unsafe fn c_str(p: *const c_char) -> Vec<u8> {
    if p.is_null() {
        return Vec::new();
    }
    // SAFETY: by the caller's promise.
    unsafe { CStr::from_ptr(p) }.to_bytes().to_vec()
}

/// Modified UTF-8 (JVMS 4.4.7) for a string's UTF-16 units: what
/// GetStringUTFChars hands to C.
fn modified_utf8(units: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.len());
    for &u in units {
        match u {
            0x01..=0x7f => out.push(u as u8),
            0 | 0x80..=0x7ff => {
                out.push(0xc0 | (u >> 6) as u8);
                out.push(0x80 | (u & 0x3f) as u8);
            }
            _ => {
                out.push(0xe0 | (u >> 12) as u8);
                out.push(0x80 | ((u >> 6) & 0x3f) as u8);
                out.push(0x80 | (u & 0x3f) as u8);
            }
        }
    }
    out
}

impl Vm {
    /// A buffer for C: leaked here, freed by `free_buffer`.
    fn give_buffer(&mut self, bytes: Vec<u8>) -> *mut u8 {
        let b = bytes.into_boxed_slice();
        let len = b.len();
        let p = Box::into_raw(b) as *mut u8;
        self.jni.buffers.insert(p as usize, len);
        p
    }

    /// Frees a buffer `give_buffer` made and returns its bytes.
    fn take_buffer(&mut self, p: *mut u8) -> Option<Vec<u8>> {
        let len = self.jni.buffers.remove(&(p as usize))?;
        // SAFETY: p and len are exactly what give_buffer got from
        // Box::into_raw of a boxed slice; the entry is removed, so this
        // happens once.
        let b = unsafe {
            Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, len))
        };
        Some(b.into_vec())
    }

    fn class_arg(&self, c: Jobj) -> Option<ClassId> {
        let m = self.jni.get(c);
        if m == 0 {
            None
        } else {
            self.class_of_mirror(m)
        }
    }
}

/// A jmethodID: the class (plus one) and the method's index in it.
fn method_id(m: &Method, vm: &Vm) -> *mut c_void {
    let i = vm.classes[m.class]
        .methods
        .iter()
        .position(|x| std::ptr::eq(&**x, m))
        .unwrap_or(0);
    (((m.class + 1) << 32) | i) as *mut c_void
}

fn method_of(vm: &Vm, id: *mut c_void) -> Option<MethodRef> {
    let v = id as usize;
    let c = (v >> 32).checked_sub(1)?;
    vm.classes.get(c)?.methods.get(v & 0xffff_ffff).cloned()
}

/// A jfieldID: the declaring class (plus one) and the field's index.
fn field_of(vm: &Vm, id: *mut c_void) -> Option<(ClassId, usize, Kind)> {
    let v = id as usize;
    let c = (v >> 32).checked_sub(1)?;
    let f = vm.classes.get(c)?.fields.get(v & 0xffff_ffff)?;
    Some((c, f.offset, f.kind))
}

pub(crate) extern "C" fn get_version(_: Env) -> i32 {
    JNI_VERSION
}

/// FindClass: with the loader of the native method's class, linked and
/// initialized (jni_FindClass).
pub(crate) extern "C" fn find_class(env: Env, name: *const c_char) -> Jobj {
    // SAFETY: env is the env of the running native; name is a C string.
    let (vm, t, loader) = unsafe { ctx(env) };
    let name = String::from_utf8_lossy(&unsafe { c_str(name) }).into_owned();
    let id = match vm.load_with(loader, &name) {
        Ok(id) => id,
        Err(e)
            if e.exception_class()
                == Some("java.lang.NoClassDefFoundError") =>
        {
            raise(
                vm,
                t,
                Abort::exception("java.lang.NoClassDefFoundError", name),
            );
            return null();
        }
        Err(e) => {
            raise(vm, t, e);
            return null();
        }
    };
    jtry!(vm, t, vm.link(id), null());
    jtry!(vm, t, vm.initialize(t, id), null());
    let m = jtry!(vm, t, vm.mirror(id), null());
    vm.jni.local(m)
}

pub(crate) extern "C" fn get_superclass(env: Env, c: Jobj) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, t, _) = unsafe { ctx(env) };
    let Some(id) = vm.class_arg(c) else {
        return null();
    };
    let k = &vm.classes[id];
    let Some(s) = k.super_class.filter(|_| !k.is_interface()) else {
        return null();
    };
    let m = jtry!(vm, t, vm.mirror(s), null());
    vm.jni.local(m)
}

pub(crate) extern "C" fn is_assignable_from(env: Env, a: Jobj, b: Jobj) -> u8 {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    match (vm.class_arg(a), vm.class_arg(b)) {
        (Some(s), Some(t)) => u8::from(vm.is_subtype(s, t)),
        _ => u8::from(vm.jni.get(a) == vm.jni.get(b)),
    }
}

pub(crate) extern "C" fn throw(env: Env, o: Jobj) -> i32 {
    // SAFETY: as in find_class.
    let (vm, t, _) = unsafe { ctx(env) };
    let r = vm.jni.get(o);
    raise(vm, t, Abort::thrown(r));
    JNI_OK
}

/// ThrowNew: a new exception of class `c` with message `msg`, made by
/// its (String) constructor.
pub(crate) extern "C" fn throw_new(
    env: Env,
    c: Jobj,
    msg: *const c_char,
) -> i32 {
    // SAFETY: as in find_class; msg is a C string.
    let (vm, t, _) = unsafe { ctx(env) };
    let bytes = unsafe { c_str(msg) };
    let Some(id) = vm.class_arg(c) else {
        return JNI_ERR;
    };
    let units = classfile::mutf8::decode(&bytes).unwrap_or_default();
    let s = jtry!(vm, t, vm.new_string_units(&units), JNI_ERR);
    let d = "(Ljava/lang/String;)V";
    let ex = jtry!(vm, t, vm.construct(t, id, d, &[u64::from(s)]), JNI_ERR);
    raise(vm, t, Abort::thrown(ex));
    JNI_OK
}

pub(crate) extern "C" fn exception_occurred(env: Env) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    match vm.jni.pending.as_ref().map(|p| p.kind.clone()) {
        Some(AbortKind::Thrown(r)) => vm.jni.local(r),
        _ => null(),
    }
}

pub(crate) extern "C" fn exception_check(env: Env) -> u8 {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    u8::from(vm.jni.pending.is_some())
}

/// ExceptionDescribe: prints the pending exception and its trace, and
/// clears it.
pub(crate) extern "C" fn exception_describe(env: Env) {
    // SAFETY: as in find_class.
    let (vm, t, _) = unsafe { ctx(env) };
    if let Some(Abort {
        kind: AbortKind::Thrown(r),
        ..
    }) = vm.jni.pending.take()
    {
        let _ = vm.call_virtual(t, r, "printStackTrace", "()V", &[]);
    }
}

pub(crate) extern "C" fn exception_clear(env: Env) {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    if matches!(
        vm.jni.pending.as_ref().map(|p| &p.kind),
        Some(AbortKind::Thrown(_))
    ) {
        vm.jni.pending = None;
    }
}

pub(crate) extern "C" fn fatal_error(_: Env, msg: *const c_char) {
    // SAFETY: msg is a C string.
    let m = unsafe { c_str(msg) };
    fatal(&String::from_utf8_lossy(&m))
}

pub(crate) extern "C" fn push_local_frame(env: Env, _: i32) -> i32 {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    let n = vm.jni.locals.len();
    vm.jni.frames.push(n);
    JNI_OK
}

pub(crate) extern "C" fn pop_local_frame(env: Env, result: Jobj) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    let r = vm.jni.get(result);
    if let Some(n) = vm.jni.frames.pop() {
        vm.jni.locals.truncate(n);
    }
    vm.jni.local(r)
}

pub(crate) extern "C" fn new_global_ref(env: Env, o: Jobj) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    let r = vm.jni.get(o);
    vm.jni.global(r, GLOBAL)
}

/// A weak global reference: it does not keep its object alive, and
/// reads as null once the collector has freed the object (chapter 14).
pub(crate) extern "C" fn new_weak_global_ref(env: Env, o: Jobj) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    let r = vm.jni.get(o);
    vm.jni.global(r, WEAK)
}

pub(crate) extern "C" fn delete_global_ref(env: Env, o: Jobj) {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    vm.jni.delete_global(o);
}

/// DeleteLocalRef: the slot is cleared, so the object is no longer
/// held; the slot itself goes when the native returns.
pub(crate) extern "C" fn delete_local_ref(env: Env, o: Jobj) {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    let v = o as usize;
    if v != 0
        && v & 3 == 0
        && let Some(l) = vm.jni.locals.get_mut((v >> 3) - 1)
    {
        *l = 0;
    }
}

pub(crate) extern "C" fn is_same_object(env: Env, a: Jobj, b: Jobj) -> u8 {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    u8::from(vm.jni.get(a) == vm.jni.get(b))
}

pub(crate) extern "C" fn new_local_ref(env: Env, o: Jobj) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    let r = vm.jni.get(o);
    vm.jni.local(r)
}

pub(crate) extern "C" fn ensure_local_capacity(_: Env, _: i32) -> i32 {
    JNI_OK
}

pub(crate) extern "C" fn alloc_object(env: Env, c: Jobj) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, t, _) = unsafe { ctx(env) };
    let Some(id) = vm.class_arg(c) else {
        return null();
    };
    jtry!(vm, t, vm.initialize(t, id), null());
    let o = jtry!(vm, t, vm.new_object(id), null());
    vm.jni.local(o)
}

pub(crate) extern "C" fn get_object_class(env: Env, o: Jobj) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, t, _) = unsafe { ctx(env) };
    let r = vm.jni.get(o);
    let m = jtry!(vm, t, vm.mirror(vm.class_id_of(r)), null());
    vm.jni.local(m)
}

pub(crate) extern "C" fn is_instance_of(env: Env, o: Jobj, c: Jobj) -> u8 {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    let r = vm.jni.get(o);
    let Some(c) = vm.class_arg(c) else { return 0 };
    u8::from(r == 0 || vm.is_subtype(vm.class_id_of(r), c))
}

/// GetMethodID and GetStaticMethodID: the method in the class or a
/// superclass (or superinterface), the class initialized first; a
/// NoSuchMethodError if there is none (jni_GetMethodID).
fn get_method_id(
    env: Env,
    c: Jobj,
    name: *const c_char,
    sig: *const c_char,
    is_static: bool,
) -> *mut c_void {
    // SAFETY: as in find_class; name and sig are C strings.
    let (vm, t, _) = unsafe { ctx(env) };
    let name = String::from_utf8_lossy(&unsafe { c_str(name) }).into_owned();
    let sig = String::from_utf8_lossy(&unsafe { c_str(sig) }).into_owned();
    let Some(id) = vm.class_arg(c) else {
        return null();
    };
    jtry!(vm, t, vm.link(id), null());
    jtry!(vm, t, vm.initialize(t, id), null());
    let found = if name == "<init>" {
        vm.classes[id].method(&name, &sig).cloned()
    } else {
        vm.find_method(id, &name, &sig).or_else(|| {
            let all = vm.classes[id].all_interfaces.clone();
            all.iter()
                .find_map(|&i| vm.classes[i].method(&name, &sig).cloned())
        })
    };
    match found.filter(|m| m.is_static() == is_static) {
        Some(m) => method_id(m, vm),
        None => {
            raise(vm, t, Abort::exception("java.lang.NoSuchMethodError", name));
            null()
        }
    }
}

pub(crate) extern "C" fn get_method_id_fn(
    env: Env,
    c: Jobj,
    n: *const c_char,
    s: *const c_char,
) -> *mut c_void {
    get_method_id(env, c, n, s, false)
}

pub(crate) extern "C" fn get_static_method_id(
    env: Env,
    c: Jobj,
    n: *const c_char,
    s: *const c_char,
) -> *mut c_void {
    get_method_id(env, c, n, s, true)
}

fn get_field_id(
    env: Env,
    c: Jobj,
    name: *const c_char,
    sig: *const c_char,
    is_static: bool,
) -> *mut c_void {
    // SAFETY: as in get_method_id.
    let (vm, t, _) = unsafe { ctx(env) };
    let name = String::from_utf8_lossy(&unsafe { c_str(name) }).into_owned();
    let sig = String::from_utf8_lossy(&unsafe { c_str(sig) }).into_owned();
    let Some(id) = vm.class_arg(c) else {
        return null();
    };
    jtry!(vm, t, vm.link(id), null());
    jtry!(vm, t, vm.initialize(t, id), null());
    let found = vm.find_field(id, &name, &sig).and_then(|(owner, f)| {
        let i = vm.classes[owner]
            .fields
            .iter()
            .position(|x| std::ptr::eq(x, f))?;
        (f.is_static() == is_static).then_some((owner, i))
    });
    match found {
        Some((owner, i)) => (((owner + 1) << 32) | i) as *mut c_void,
        None => {
            raise(vm, t, Abort::exception("java.lang.NoSuchFieldError", name));
            null()
        }
    }
}

pub(crate) extern "C" fn get_field_id_fn(
    env: Env,
    c: Jobj,
    n: *const c_char,
    s: *const c_char,
) -> *mut c_void {
    get_field_id(env, c, n, s, false)
}

pub(crate) extern "C" fn get_static_field_id(
    env: Env,
    c: Jobj,
    n: *const c_char,
    s: *const c_char,
) -> *mut c_void {
    get_field_id(env, c, n, s, true)
}

/// Reads a field (an object's, or a static of the field's class) as a
/// slot.
fn get_field(env: Env, o: Jobj, fid: *mut c_void, is_static: bool) -> u64 {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    let Some((c, off, kind)) = field_of(vm, fid) else {
        fatal("bad jfieldID")
    };
    let base = if is_static {
        vm.classes[c].statics.get()
    } else {
        vm.jni.get(o)
    };
    let v = object::load(&vm.heap, base, off, kind);
    if kind == Kind::Ref {
        vm.jni.local(v as Ref) as u64
    } else {
        v
    }
}

fn set_field(env: Env, o: Jobj, fid: *mut c_void, is_static: bool, v: u64) {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    let Some((c, off, kind)) = field_of(vm, fid) else {
        fatal("bad jfieldID")
    };
    let base = if is_static {
        vm.classes[c].statics.get()
    } else {
        vm.jni.get(o)
    };
    let v = if kind == Kind::Ref {
        u64::from(vm.jni.get(v as Jobj))
    } else {
        v
    };
    object::store(&vm.heap, base, off, kind, v);
}

/// What a Call...Method finds its arguments in: C varargs (the registers
/// and stack a variadic call fills), a va_list, or a jvalue array.
enum Args<'a> {
    Var(&'a VarArgs),
    List(*mut VaList),
    Array(*const u64),
}

/// A variadic call's arguments after the fixed ones (env, object or
/// class, method id): the three integer registers left (rcx, r8, r9),
/// the eight vector registers, and the stack. On x86-64 System V a
/// variadic call puts its arguments where a non-variadic call would
/// (psABI 3.5.7), floats promoted to double, so a non-variadic Rust
/// function with these parameters receives them; which ones are real the
/// method's descriptor says.
pub(crate) struct VarArgs {
    pub ints: [u64; 3],
    pub floats: [f64; 8],
    pub stack: [u64; 16],
}

/// A System V va_list (psABI 3.5.7, figure 3.34).
#[repr(C)]
pub(crate) struct VaList {
    gp_offset: u32,
    fp_offset: u32,
    overflow_arg_area: *mut u64,
    reg_save_area: *mut u8,
}

impl Vm {
    /// The argument slots for method `m` from C's arguments.
    fn c_args(&mut self, m: &Method, args: Args) -> Vec<u64> {
        let d =
            descriptor::method(&m.descriptor).expect("a checked descriptor");
        let mut out = Vec::new();
        let (mut ni, mut nf, mut ns) = (0, 0, 0);
        for (k, p) in d.params.iter().enumerate() {
            let float = matches!(p, FieldType::Float | FieldType::Double);
            let raw: u64 = match &args {
                Args::Var(v) => {
                    if float && nf < 8 {
                        nf += 1;
                        v.floats[nf - 1].to_bits()
                    } else if !float && ni < 3 {
                        ni += 1;
                        v.ints[ni - 1]
                    } else {
                        ns += 1;
                        *v.stack
                            .get(ns - 1)
                            .unwrap_or_else(|| fatal("too many arguments"))
                    }
                }
                // SAFETY: JNI requires a jvalue per parameter.
                Args::Array(a) => unsafe { a.add(k).read() },
                // SAFETY: JNI requires a va_list holding the parameters;
                // va_arg as psABI 3.5.7 defines it.
                Args::List(l) => unsafe { va_arg(*l, float) },
            };
            let promoted = !matches!(args, Args::Array(_));
            match p {
                FieldType::Float => {
                    // varargs promote float to double; a jvalue holds a float
                    let f = if promoted {
                        f64::from_bits(raw) as f32
                    } else {
                        f32::from_bits(raw as u32)
                    };
                    out.push(u64::from(f.to_bits()));
                }
                FieldType::Double | FieldType::Long => {
                    out.push(raw);
                    out.push(0);
                }
                FieldType::Object(_) | FieldType::Array(_) => {
                    out.push(u64::from(self.jni.get(raw as Jobj)))
                }
                FieldType::Boolean => out.push(u64::from(raw as u8 != 0)),
                FieldType::Byte => out.push(u64::from(raw as i8 as i32 as u32)),
                FieldType::Char => out.push(u64::from(raw as u16)),
                FieldType::Short => {
                    out.push(u64::from(raw as i16 as i32 as u32))
                }
                FieldType::Int => out.push(u64::from(raw as u32)),
            }
        }
        out
    }
}

/// va_arg for one 8-byte argument, integer or floating point.
///
/// # Safety
/// `l` must point to a live va_list with another argument of that class.
unsafe fn va_arg(l: *mut VaList, float: bool) -> u64 {
    // SAFETY: by the caller's promise, the offsets and areas are the
    // ones the C caller's va_start set up.
    unsafe {
        let l = &mut *l;
        if float && l.fp_offset < 176 {
            let v = l
                .reg_save_area
                .add(l.fp_offset as usize)
                .cast::<u64>()
                .read_unaligned();
            l.fp_offset += 16;
            return v;
        }
        if !float && l.gp_offset < 48 {
            let v = l
                .reg_save_area
                .add(l.gp_offset as usize)
                .cast::<u64>()
                .read_unaligned();
            l.gp_offset += 8;
            return v;
        }
        let v = l.overflow_arg_area.read_unaligned();
        l.overflow_arg_area = l.overflow_arg_area.add(1);
        v
    }
}

/// How a Call...Method picks the method: by the receiver's class
/// (virtual), as named (nonvirtual), or a static one.
#[derive(Clone, Copy, PartialEq)]
enum How {
    Virtual,
    Nonvirtual,
    Static,
}

/// The heart of every Call...Method and NewObject: the method, its
/// arguments, a call into Java, and the result as a slot (a reference
/// as a local handle).
fn call_method(
    env: Env,
    o: Jobj,
    mid: *mut c_void,
    how: How,
    args: Args,
    new: Option<Jobj>,
) -> u64 {
    // SAFETY: as in find_class.
    let (vm, t, _) = unsafe { ctx(env) };
    let Some(mut m) = method_of(vm, mid) else {
        fatal("bad jmethodID")
    };
    let mut slots = Vec::new();
    if let Some(c) = new {
        let Some(id) = vm.class_arg(c) else { return 0 };
        let obj = jtry!(vm, t, vm.new_object(id), 0);
        slots.push(u64::from(obj));
    } else if how != How::Static {
        let this = vm.jni.get(o);
        if this == 0 {
            raise(
                vm,
                t,
                Abort::exception("java.lang.NullPointerException", ""),
            );
            return 0;
        }
        if how == How::Virtual && m.is_virtual() {
            let rc = vm.class_id_of(this);
            if let Some(sel) = vm
                .find_method(rc, &m.name, &m.descriptor)
                .filter(|x| !x.is_abstract())
            {
                m = sel;
            }
        }
        slots.push(u64::from(this));
    }
    slots.extend(vm.c_args(m, args));
    let r = jtry!(vm, t, vm.call_java(t, m, &slots), 0);
    if new.is_some() {
        return vm.jni.local(slots[0] as Ref) as u64;
    }
    let ret = descriptor::method(&m.descriptor).and_then(|d| d.ret);
    match ret {
        Some(FieldType::Object(_) | FieldType::Array(_)) => {
            vm.jni.local(r as Ref) as u64
        }
        _ => r,
    }
}

/// Defines the three Call<Type>Method functions of one kind (`...`,
/// `V`, `A`) for one return type, with the slot turned into the C type.
macro_rules! calls {
    ($how:expr, $ty:ty, $conv:expr, $var:ident, $v:ident, $a:ident) => {
        #[allow(clippy::too_many_arguments)]
        #[rustfmt::skip]
        pub(crate) extern "C" fn $var(
            env: Env, o: Jobj, mid: *mut c_void,
            i0: u64, i1: u64, i2: u64,
            f0: f64, f1: f64, f2: f64, f3: f64,
            f4: f64, f5: f64, f6: f64, f7: f64,
            s0: u64, s1: u64, s2: u64, s3: u64, s4: u64, s5: u64,
            s6: u64, s7: u64, s8: u64, s9: u64, s10: u64, s11: u64,
            s12: u64, s13: u64, s14: u64, s15: u64,
        ) -> $ty {
            let va = VarArgs {
                ints: [i0, i1, i2],
                floats: [f0, f1, f2, f3, f4, f5, f6, f7],
                stack: [
                    s0, s1, s2, s3, s4, s5, s6, s7, s8, s9, s10, s11, s12, s13,
                    s14, s15,
                ],
            };
            $conv(call_method(env, o, mid, $how, Args::Var(&va), None))
        }
        pub(crate) extern "C" fn $v(
            env: Env,
            o: Jobj,
            mid: *mut c_void,
            l: *mut VaList,
        ) -> $ty {
            $conv(call_method(env, o, mid, $how, Args::List(l), None))
        }
        pub(crate) extern "C" fn $a(
            env: Env,
            o: Jobj,
            mid: *mut c_void,
            a: *const u64,
        ) -> $ty {
            $conv(call_method(env, o, mid, $how, Args::Array(a), None))
        }
    };
}

fn to_obj(v: u64) -> Jobj {
    v as Jobj
}
fn to_bool(v: u64) -> u8 {
    v as u8
}
fn to_i8(v: u64) -> i8 {
    v as i8
}
fn to_u16(v: u64) -> u16 {
    v as u16
}
fn to_i16(v: u64) -> i16 {
    v as i16
}
fn to_i32(v: u64) -> i32 {
    v as i32
}
fn to_i64(v: u64) -> i64 {
    v as i64
}
fn to_f32(v: u64) -> f32 {
    f32::from_bits(v as u32)
}
fn to_f64(v: u64) -> f64 {
    f64::from_bits(v)
}
fn to_void(_: u64) {}

calls!(
    How::Virtual,
    Jobj,
    to_obj,
    call_object,
    call_object_v,
    call_object_a
);
calls!(
    How::Virtual,
    u8,
    to_bool,
    call_boolean,
    call_boolean_v,
    call_boolean_a
);
calls!(How::Virtual, i8, to_i8, call_byte, call_byte_v, call_byte_a);
calls!(
    How::Virtual,
    u16,
    to_u16,
    call_char,
    call_char_v,
    call_char_a
);
calls!(
    How::Virtual,
    i16,
    to_i16,
    call_short,
    call_short_v,
    call_short_a
);
calls!(How::Virtual, i32, to_i32, call_int, call_int_v, call_int_a);
calls!(
    How::Virtual,
    i64,
    to_i64,
    call_long,
    call_long_v,
    call_long_a
);
calls!(
    How::Virtual,
    f32,
    to_f32,
    call_float,
    call_float_v,
    call_float_a
);
calls!(
    How::Virtual,
    f64,
    to_f64,
    call_double,
    call_double_v,
    call_double_a
);
calls!(
    How::Virtual,
    (),
    to_void,
    call_void,
    call_void_v,
    call_void_a
);
calls!(
    How::Static,
    Jobj,
    to_obj,
    cs_object,
    cs_object_v,
    cs_object_a
);
calls!(
    How::Static,
    u8,
    to_bool,
    cs_boolean,
    cs_boolean_v,
    cs_boolean_a
);
calls!(How::Static, i8, to_i8, cs_byte, cs_byte_v, cs_byte_a);
calls!(How::Static, u16, to_u16, cs_char, cs_char_v, cs_char_a);
calls!(How::Static, i16, to_i16, cs_short, cs_short_v, cs_short_a);
calls!(How::Static, i32, to_i32, cs_int, cs_int_v, cs_int_a);
calls!(How::Static, i64, to_i64, cs_long, cs_long_v, cs_long_a);
calls!(How::Static, f32, to_f32, cs_float, cs_float_v, cs_float_a);
calls!(
    How::Static,
    f64,
    to_f64,
    cs_double,
    cs_double_v,
    cs_double_a
);
calls!(How::Static, (), to_void, cs_void, cs_void_v, cs_void_a);

/// The nonvirtual calls have one more fixed argument (the class), so only
/// their jvalue forms are here.
macro_rules! nonvirtual {
    ($ty:ty, $conv:expr, $a:ident) => {
        pub(crate) extern "C" fn $a(
            env: Env,
            o: Jobj,
            _c: Jobj,
            mid: *mut c_void,
            a: *const u64,
        ) -> $ty {
            $conv(call_method(
                env,
                o,
                mid,
                How::Nonvirtual,
                Args::Array(a),
                None,
            ))
        }
    };
}
nonvirtual!(Jobj, to_obj, cn_object_a);
nonvirtual!(i32, to_i32, cn_int_a);
nonvirtual!((), to_void, cn_void_a);

#[allow(clippy::too_many_arguments)]
#[rustfmt::skip]
pub(crate) extern "C" fn new_object(
    env: Env, c: Jobj, mid: *mut c_void,
    i0: u64, i1: u64, i2: u64,
    f0: f64, f1: f64, f2: f64, f3: f64,
    f4: f64, f5: f64, f6: f64, f7: f64,
    s0: u64, s1: u64, s2: u64, s3: u64, s4: u64, s5: u64,
    s6: u64, s7: u64, s8: u64, s9: u64, s10: u64, s11: u64,
    s12: u64, s13: u64, s14: u64, s15: u64,
) -> Jobj {
    let va = VarArgs {
        ints: [i0, i1, i2],
        floats: [f0, f1, f2, f3, f4, f5, f6, f7],
        stack: [
            s0, s1, s2, s3, s4, s5, s6, s7, s8, s9, s10, s11, s12, s13, s14,
            s15,
        ],
    };
    call_method(env, null(), mid, How::Nonvirtual, Args::Var(&va), Some(c))
        as Jobj
}

pub(crate) extern "C" fn new_object_v(
    env: Env,
    c: Jobj,
    mid: *mut c_void,
    l: *mut VaList,
) -> Jobj {
    call_method(env, null(), mid, How::Nonvirtual, Args::List(l), Some(c))
        as Jobj
}

pub(crate) extern "C" fn new_object_a(
    env: Env,
    c: Jobj,
    mid: *mut c_void,
    a: *const u64,
) -> Jobj {
    call_method(env, null(), mid, How::Nonvirtual, Args::Array(a), Some(c))
        as Jobj
}

/// Get<Type>Field, Set<Type>Field and their static forms.
macro_rules! fields {
    (
        $ty:ty, $from:expr, $to:expr,
        $get:ident, $set:ident, $sget:ident, $sset:ident
    ) => {
        pub(crate) extern "C" fn $get(
            env: Env,
            o: Jobj,
            f: *mut c_void,
        ) -> $ty {
            $from(get_field(env, o, f, false))
        }
        pub(crate) extern "C" fn $set(
            env: Env,
            o: Jobj,
            f: *mut c_void,
            v: $ty,
        ) {
            set_field(env, o, f, false, $to(v))
        }
        pub(crate) extern "C" fn $sget(
            env: Env,
            c: Jobj,
            f: *mut c_void,
        ) -> $ty {
            $from(get_field(env, c, f, true))
        }
        pub(crate) extern "C" fn $sset(
            env: Env,
            c: Jobj,
            f: *mut c_void,
            v: $ty,
        ) {
            set_field(env, c, f, true, $to(v))
        }
    };
}
fields!(
    Jobj,
    to_obj,
    |v: Jobj| v as u64,
    get_object_field,
    set_object_field,
    gs_object,
    ss_object
);
fields!(
    u8,
    to_bool,
    u64::from,
    get_boolean_field,
    set_boolean_field,
    gs_boolean,
    ss_boolean
);
fields!(
    i8,
    to_i8,
    |v: i8| v as i32 as u32 as u64,
    get_byte_field,
    set_byte_field,
    gs_byte,
    ss_byte
);
fields!(
    u16,
    to_u16,
    u64::from,
    get_char_field,
    set_char_field,
    gs_char,
    ss_char
);
fields!(
    i16,
    to_i16,
    |v: i16| v as i32 as u32 as u64,
    get_short_field,
    set_short_field,
    gs_short,
    ss_short
);
fields!(
    i32,
    to_i32,
    |v: i32| v as u32 as u64,
    get_int_field,
    set_int_field,
    gs_int,
    ss_int
);
fields!(
    i64,
    to_i64,
    |v: i64| v as u64,
    get_long_field,
    set_long_field,
    gs_long,
    ss_long
);
fields!(
    f32,
    to_f32,
    |v: f32| u64::from(v.to_bits()),
    get_float_field,
    set_float_field,
    gs_float,
    ss_float
);
fields!(
    f64,
    to_f64,
    f64::to_bits,
    get_double_field,
    set_double_field,
    gs_double,
    ss_double
);

// ---- strings ----

pub(crate) extern "C" fn new_string(
    env: Env,
    chars: *const u16,
    len: i32,
) -> Jobj {
    // SAFETY: as in find_class; JNI requires `len` UTF-16 units at chars.
    let (vm, t, _) = unsafe { ctx(env) };
    let units =
        unsafe { std::slice::from_raw_parts(chars, len.max(0) as usize) }
            .to_vec();
    let s = jtry!(vm, t, vm.new_string_units(&units), null());
    vm.jni.local(s)
}

pub(crate) extern "C" fn get_string_length(env: Env, s: Jobj) -> i32 {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    vm.string_units(vm.jni.get(s)).len() as i32
}

pub(crate) extern "C" fn new_string_utf(
    env: Env,
    bytes: *const c_char,
) -> Jobj {
    // SAFETY: as in find_class; bytes is a C string in modified UTF-8.
    let (vm, t, _) = unsafe { ctx(env) };
    let b = unsafe { c_str(bytes) };
    let units = classfile::mutf8::decode(&b).unwrap_or_else(|_| {
        String::from_utf8_lossy(&b).encode_utf16().collect()
    });
    let s = jtry!(vm, t, vm.new_string_units(&units), null());
    vm.jni.local(s)
}

pub(crate) extern "C" fn get_string_utf_length(env: Env, s: Jobj) -> i32 {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    modified_utf8(&vm.string_units(vm.jni.get(s))).len() as i32
}

/// GetStringUTFChars: always a copy, NUL-terminated, as in HotSpot.
pub(crate) extern "C" fn get_string_utf_chars(
    env: Env,
    s: Jobj,
    is_copy: *mut u8,
) -> *const c_char {
    // SAFETY: as in find_class; is_copy is null or writable.
    let (vm, _, _) = unsafe { ctx(env) };
    let mut b = modified_utf8(&vm.string_units(vm.jni.get(s)));
    b.push(0);
    if !is_copy.is_null() {
        // SAFETY: JNI allows is_copy to be null or a writable jboolean.
        unsafe { *is_copy = 1 };
    }
    vm.give_buffer(b) as *const c_char
}

pub(crate) extern "C" fn release_string_utf_chars(
    env: Env,
    _: Jobj,
    p: *const c_char,
) {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    vm.take_buffer(p as *mut u8);
}

pub(crate) extern "C" fn get_string_chars(
    env: Env,
    s: Jobj,
    is_copy: *mut u8,
) -> *const u16 {
    // SAFETY: as in get_string_utf_chars.
    let (vm, _, _) = unsafe { ctx(env) };
    let units = vm.string_units(vm.jni.get(s));
    let b: Vec<u8> = units.iter().flat_map(|u| u.to_ne_bytes()).collect();
    if !is_copy.is_null() {
        // SAFETY: JNI allows is_copy to be null or a writable jboolean.
        unsafe { *is_copy = 1 };
    }
    vm.give_buffer(b) as *const u16
}

pub(crate) extern "C" fn release_string_chars(
    env: Env,
    _: Jobj,
    p: *const u16,
) {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    vm.take_buffer(p as *mut u8);
}

pub(crate) extern "C" fn get_string_region(
    env: Env,
    s: Jobj,
    start: i32,
    len: i32,
    buf: *mut u16,
) {
    // SAFETY: as in find_class; JNI requires room for len units at buf.
    let (vm, t, _) = unsafe { ctx(env) };
    let units = vm.string_units(vm.jni.get(s));
    let (a, n) = (start as usize, len as usize);
    if start < 0 || len < 0 || a + n > units.len() {
        let e = "java.lang.StringIndexOutOfBoundsException";
        raise(vm, t, Abort::exception(e, ""));
        return;
    }
    // SAFETY: JNI requires room for n units at buf; a + n <= len.
    unsafe { std::ptr::copy_nonoverlapping(units[a..].as_ptr(), buf, n) };
}

pub(crate) extern "C" fn get_string_utf_region(
    env: Env,
    s: Jobj,
    start: i32,
    len: i32,
    buf: *mut c_char,
) {
    // SAFETY: as in get_string_region; room for the bytes and a NUL.
    let (vm, t, _) = unsafe { ctx(env) };
    let units = vm.string_units(vm.jni.get(s));
    let (a, n) = (start as usize, len as usize);
    if start < 0 || len < 0 || a + n > units.len() {
        let e = "java.lang.StringIndexOutOfBoundsException";
        raise(vm, t, Abort::exception(e, ""));
        return;
    }
    let mut b = modified_utf8(&units[a..a + n]);
    b.push(0);
    // SAFETY: JNI requires room for the bytes and a NUL at buf.
    unsafe {
        std::ptr::copy_nonoverlapping(b.as_ptr(), buf.cast::<u8>(), b.len())
    };
}

// ---- arrays ----

pub(crate) extern "C" fn get_array_length(env: Env, a: Jobj) -> i32 {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    vm.heap.get::<i32>(vm.jni.get(a), object::LENGTH)
}

pub(crate) extern "C" fn new_object_array(
    env: Env,
    len: i32,
    c: Jobj,
    init: Jobj,
) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, t, _) = unsafe { ctx(env) };
    let Some(e) = vm.class_arg(c) else {
        return null();
    };
    let k = vm.classes[e];
    let name = if k.array.is_some() {
        format!("[{}", k.name)
    } else {
        format!("[L{};", k.name)
    };
    let class = jtry!(vm, t, vm.array_class(k.loader, &name), null());
    let a = jtry!(vm, t, vm.new_array(class, len), null());
    let v = vm.jni.get(init);
    let base = object::array_base(Kind::Ref);
    for i in 0..len.max(0) as usize {
        vm.heap.put_ref(a, base + 4 * i, v);
    }
    vm.jni.local(a)
}

pub(crate) extern "C" fn get_object_array_element(
    env: Env,
    a: Jobj,
    i: i32,
) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, t, _) = unsafe { ctx(env) };
    let a = vm.jni.get(a);
    let off = jtry!(vm, t, vm.jni_element(a, i, Kind::Ref), null());
    let v = vm.heap.get::<u32>(a, off);
    vm.jni.local(v)
}

pub(crate) extern "C" fn set_object_array_element(
    env: Env,
    a: Jobj,
    i: i32,
    v: Jobj,
) {
    // SAFETY: as in find_class.
    let (vm, t, _) = unsafe { ctx(env) };
    let (a, v) = (vm.jni.get(a), vm.jni.get(v));
    match vm.jni_element(a, i, Kind::Ref) {
        Ok(off) => vm.heap.put_ref(a, off, v),
        Err(e) => raise(vm, t, e),
    }
}

impl Vm {
    fn jni_element(&self, a: Ref, i: i32, k: Kind) -> Result<usize, Abort> {
        let len = self.heap.get::<i32>(a, object::LENGTH);
        if i < 0 || i >= len {
            let e = "java.lang.ArrayIndexOutOfBoundsException";
            return Err(Abort::exception(
                e,
                format!("Index {i} out of bounds for length {len}"),
            ));
        }
        Ok(object::array_base(k) + i as usize * k.size())
    }

    /// The bytes of `len` elements of `a` from `start`, checked as
    /// HotSpot checks Get/Set<Type>ArrayRegion.
    fn region(
        &self,
        a: Ref,
        start: i32,
        len: i32,
        k: Kind,
    ) -> Result<(usize, usize), Abort> {
        let n = self.heap.get::<i32>(a, object::LENGTH);
        if start < 0
            || len < 0
            || i64::from(start) + i64::from(len) > i64::from(n)
        {
            let e = "java.lang.ArrayIndexOutOfBoundsException";
            let msg = format!(
                "Array region {start}..{} out of bounds for length {n}",
                i64::from(start) + i64::from(len)
            );
            return Err(Abort::exception(e, msg));
        }
        Ok((
            object::array_base(k) + start as usize * k.size(),
            len as usize * k.size(),
        ))
    }
}

/// New<Type>Array, Get/Release<Type>ArrayElements and Get/Set<Type>
/// ArrayRegion for one primitive type. Elements are always copied, as
/// HotSpot copies them; GetPrimitiveArrayCritical is the direct way in.
macro_rules! arrays {
    (
        $kind:expr, $desc:expr,
        $new:ident, $get:ident, $rel:ident, $getr:ident, $setr:ident
    ) => {
        pub(crate) extern "C" fn $new(env: Env, len: i32) -> Jobj {
            // SAFETY: as in find_class.
            let (vm, t, _) = unsafe { ctx(env) };
            let c = jtry!(vm, t, vm.array_class(Loader::Boot, $desc), null());
            let a = jtry!(vm, t, vm.new_array(c, len), null());
            vm.jni.local(a)
        }
        pub(crate) extern "C" fn $get(
            env: Env,
            a: Jobj,
            is_copy: *mut u8,
        ) -> *mut c_void {
            // SAFETY: as in find_class; is_copy is null or writable.
            let (vm, _, _) = unsafe { ctx(env) };
            let a = vm.jni.get(a);
            let n = vm.heap.get::<i32>(a, object::LENGTH) as usize;
            let base = object::array_base($kind);
            let bytes = vm.heap.bytes(a, base, n * $kind.size());
            if !is_copy.is_null() {
                // SAFETY: JNI allows is_copy to be null or a writable jboolean.
                unsafe { *is_copy = 1 };
            }
            vm.give_buffer(bytes) as *mut c_void
        }
        pub(crate) extern "C" fn $rel(
            env: Env,
            a: Jobj,
            p: *mut c_void,
            mode: i32,
        ) {
            // SAFETY: as in find_class.
            let (vm, _, _) = unsafe { ctx(env) };
            let a = vm.jni.get(a);
            let base = object::array_base($kind);
            if mode == JNI_ABORT {
                vm.take_buffer(p.cast());
                return;
            }
            let len = vm.jni.buffers.get(&(p as usize)).copied().unwrap_or(0);
            // SAFETY: p is a buffer of len bytes that give_buffer made.
            let b = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), len) }
                .to_vec();
            vm.heap.put_bytes(a, base, &b);
            if mode != JNI_COMMIT {
                vm.take_buffer(p.cast());
            }
        }
        pub(crate) extern "C" fn $getr(
            env: Env,
            a: Jobj,
            start: i32,
            len: i32,
            buf: *mut c_void,
        ) {
            // SAFETY: as in find_class; JNI requires room for len elements.
            let (vm, t, _) = unsafe { ctx(env) };
            let a = vm.jni.get(a);
            let (off, n) = jtry!(vm, t, vm.region(a, start, len, $kind), ());
            if n > 0 {
                let from = vm.heap.raw(a, off, n);
                // SAFETY: raw checked the n heap bytes; buf has room.
                unsafe {
                    std::ptr::copy_nonoverlapping(from, buf.cast::<u8>(), n)
                };
            }
        }
        pub(crate) extern "C" fn $setr(
            env: Env,
            a: Jobj,
            start: i32,
            len: i32,
            buf: *const c_void,
        ) {
            // SAFETY: as in $getr; JNI requires len elements at buf.
            let (vm, t, _) = unsafe { ctx(env) };
            let a = vm.jni.get(a);
            let (off, n) = jtry!(vm, t, vm.region(a, start, len, $kind), ());
            if n > 0 {
                let to = vm.heap.raw(a, off, n);
                // SAFETY: raw checked the n heap bytes; buf holds n.
                unsafe {
                    std::ptr::copy_nonoverlapping(buf.cast::<u8>(), to, n)
                };
            }
        }
    };
}
arrays!(
    Kind::Boolean,
    "[Z",
    new_boolean_array,
    get_boolean_elements,
    release_boolean_elements,
    get_boolean_region,
    set_boolean_region
);
arrays!(
    Kind::Byte,
    "[B",
    new_byte_array,
    get_byte_elements,
    release_byte_elements,
    get_byte_region,
    set_byte_region
);
arrays!(
    Kind::Char,
    "[C",
    new_char_array,
    get_char_elements,
    release_char_elements,
    get_char_region,
    set_char_region
);
arrays!(
    Kind::Short,
    "[S",
    new_short_array,
    get_short_elements,
    release_short_elements,
    get_short_region,
    set_short_region
);
arrays!(
    Kind::Int,
    "[I",
    new_int_array,
    get_int_elements,
    release_int_elements,
    get_int_region,
    set_int_region
);
arrays!(
    Kind::Long,
    "[J",
    new_long_array,
    get_long_elements,
    release_long_elements,
    get_long_region,
    set_long_region
);
arrays!(
    Kind::Float,
    "[F",
    new_float_array,
    get_float_elements,
    release_float_elements,
    get_float_region,
    set_float_region
);
arrays!(
    Kind::Double,
    "[D",
    new_double_array,
    get_double_elements,
    release_double_elements,
    get_double_region,
    set_double_region
);

/// GetPrimitiveArrayCritical: a pointer to the elements in the heap
/// itself, no copy. Safe while nothing moves the array: until the
/// region is released, `critical` keeps the collector, which moves
/// young objects since chapter 14, from running at all, as HotSpot's
/// GCLocker does (gc.rs, gc_allowed).
pub(crate) extern "C" fn get_primitive_array_critical(
    env: Env,
    a: Jobj,
    is_copy: *mut u8,
) -> *mut c_void {
    // SAFETY: as in find_class; is_copy is null or writable.
    let (vm, _, _) = unsafe { ctx(env) };
    let a = vm.jni.get(a);
    let c = vm.class_id_of(a);
    let Some(arr) = vm.classes[c].array.filter(|x| x.elem != Kind::Ref) else {
        fatal("GetPrimitiveArrayCritical of a non-primitive array")
    };
    let n = vm.heap.get::<i32>(a, object::LENGTH) as usize;
    if !is_copy.is_null() {
        // SAFETY: JNI allows is_copy to be null or a writable jboolean.
        unsafe { *is_copy = 0 };
    }
    vm.critical += 1;
    vm.heap
        .raw(a, object::array_base(arr.elem), n * arr.elem.size())
        .cast()
}

pub(crate) extern "C" fn release_primitive_array_critical(
    env: Env,
    _: Jobj,
    _: *mut c_void,
    _: i32,
) {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    vm.critical = vm.critical.saturating_sub(1);
}

pub(crate) extern "C" fn get_string_critical(
    env: Env,
    s: Jobj,
    is_copy: *mut u8,
) -> *const u16 {
    get_string_chars(env, s, is_copy)
}

pub(crate) extern "C" fn release_string_critical(
    env: Env,
    s: Jobj,
    p: *const u16,
) {
    release_string_chars(env, s, p)
}

/// RegisterNatives: binds methods of class `c` to C functions given by
/// name, signature and address (JNINativeMethod).
pub(crate) extern "C" fn register_natives(
    env: Env,
    c: Jobj,
    methods: *const [*const c_void; 3],
    n: i32,
) -> i32 {
    // SAFETY: as in find_class; JNI requires n JNINativeMethods.
    let (vm, t, _) = unsafe { ctx(env) };
    let Some(id) = vm.class_arg(c) else {
        return JNI_ERR;
    };
    for i in 0..n.max(0) as usize {
        // SAFETY: JNI requires n JNINativeMethods at `methods`, each with
        // two C strings and an address.
        let [name, sig, f] = unsafe { methods.add(i).read() };
        let name = String::from_utf8_lossy(&unsafe { c_str(name.cast()) })
            .into_owned();
        let sig =
            String::from_utf8_lossy(&unsafe { c_str(sig.cast()) }).into_owned();
        match vm.classes[id].method(&name, &sig).filter(|m| m.is_native()) {
            Some(m) => {
                m.jni.set(f as usize);
                if vm.trace.natives {
                    let cn = m.class_name.replace('/', ".");
                    eprintln!("[Registering JNI native method {cn}.{name}]");
                }
            }
            None => {
                raise(
                    vm,
                    t,
                    Abort::exception("java.lang.NoSuchMethodError", name),
                );
                return JNI_ERR;
            }
        }
    }
    JNI_OK
}

pub(crate) extern "C" fn monitor_enter(_: Env, _: Jobj) -> i32 {
    JNI_OK // one thread: every monitor is free (chapter 15)
}

pub(crate) extern "C" fn get_java_vm(_: Env, out: *mut *const JavaVm) -> i32 {
    // SAFETY: JNI requires out to be writable.
    unsafe { *out = &JAVA_VM };
    JNI_OK
}

pub(crate) extern "C" fn get_object_ref_type(_: Env, o: Jobj) -> i32 {
    // JNIInvalidRefType 0, JNILocalRefType 1, JNIGlobalRefType 2,
    // JNIWeakGlobalRefType 3.
    match o as usize {
        0 => 0,
        v if v & 3 == 0 => 1,
        v if v & 3 == GLOBAL => 2,
        _ => 3,
    }
}

pub(crate) extern "C" fn get_module(env: Env, c: Jobj) -> Jobj {
    // SAFETY: as in find_class.
    let (vm, _, _) = unsafe { ctx(env) };
    let Some(id) = vm.class_arg(c) else {
        return null();
    };
    let m = vm.module_object(id);
    vm.jni.local(m)
}

pub(crate) extern "C" fn is_virtual_thread(_: Env, _: Jobj) -> u8 {
    0
}

/// A JNI function cortado does not have: which one, and stop.
pub(crate) fn missing(index: usize) -> ! {
    fatal(&format!(
        "JNI function {index} of jni.h's table is not implemented in cortado"
    ))
}

impl Vm {
    /// Binds native method `m` to a C function, the first time it is
    /// called, the way HotSpot's NativeLookup does: the JNI short name
    /// (`Java_Bridge_add`), then the long one with the mangled
    /// descriptor, through ClassLoader.findNative in the libraries the
    /// method's class loader has loaded.
    pub(crate) fn jni_bind(
        &mut self,
        t: &mut Thread,
        m: &Method,
    ) -> Result<usize, Abort> {
        if m.jni.get() != 0 {
            return Ok(m.jni.get());
        }
        let short =
            format!("Java_{}_{}", mangle(&m.class_name), mangle(&m.name));
        let params = m
            .descriptor
            .split(')')
            .next()
            .unwrap_or("")
            .trim_start_matches('(');
        let long = format!("{short}__{}", mangle(params));
        let loader = self.loader_object(m.loader);
        if loader == 0 && m.loader != Loader::Boot {
            return Ok(0); // no loader object yet: it has loaded nothing
        }
        let d = "(Ljava/lang/ClassLoader;Ljava/lang/String;)J";
        for name in [&short, &long] {
            let s = self.new_string(name)?;
            let a = [u64::from(loader), u64::from(s)];
            let addr = self.call_static(
                t,
                "java/lang/ClassLoader",
                "findNative",
                d,
                &a,
            )?;
            if addr != 0 {
                m.jni.set(addr as usize);
                if self.trace.natives {
                    let c = m.class_name.replace('/', ".");
                    eprintln!(
                        "[Dynamic-linking native method {c}.{} ... JNI]",
                        m.name
                    );
                }
                return Ok(addr as usize);
            }
        }
        Ok(0)
    }
}

/// JNI's name mangling (JNI specification, "Resolving Native Method
/// Names"): `/` becomes `_`, `_` `_1`, `;` `_2`, `[` `_3`, and any other
/// character outside ASCII letters and digits `_0xxxx`.
pub(crate) fn mangle(s: &str) -> String {
    let mut out = String::new();
    for u in s.encode_utf16() {
        match u {
            0x2f => out.push('_'),
            0x5f => out.push_str("_1"),
            0x3b => out.push_str("_2"),
            0x5b => out.push_str("_3"),
            u if (u as u8 as u16 == u) && (u as u8).is_ascii_alphanumeric() => {
                out.push(u as u8 as char)
            }
            u => out.push_str(&format!("_0{u:04x}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jni_names_are_mangled_as_the_specification_says() {
        assert_eq!(mangle("Bridge"), "Bridge");
        assert_eq!(mangle("p/q/My_Class"), "p_q_My_1Class");
        assert_eq!(mangle("[Ljava/lang/String;I"), "_3Ljava_lang_String_2I");
        assert_eq!(mangle("caf\u{e9}"), "caf_000e9");
    }

    #[test]
    fn modified_utf8_encodes_nul_in_two_bytes() {
        let units: Vec<u16> = "a\0\u{e9}\u{3c0}".encode_utf16().collect();
        let b = modified_utf8(&units);
        assert_eq!(b, [0x61, 0xc0, 0x80, 0xc3, 0xa9, 0xcf, 0x80]);
        assert_eq!(classfile::mutf8::decode(&b).unwrap(), units);
    }

    #[test]
    fn arguments_fill_registers_then_the_stack_in_order() {
        let mut a = Abi::default();
        for i in 0..8 {
            a.int(i);
        }
        for f in 0..10 {
            a.float(100 + f);
        }
        assert_eq!(a.ints, [0, 1, 2, 3, 4, 5]);
        assert_eq!(a.floats, [100, 101, 102, 103, 104, 105, 106, 107]);
        // The ints that did not fit came first, then the doubles.
        assert_eq!(&a.stack[..4], &[6, 7, 108, 109]);
    }

    #[test]
    fn handles_say_whether_they_are_local_or_global() {
        let mut h = Handles::new(Default::default());
        let l = h.local(64);
        let g = h.global(72, GLOBAL);
        assert_eq!((h.get(l), h.get(g)), (64, 72));
        assert_eq!(get_object_ref_type(std::ptr::null_mut(), l), 1);
        assert_eq!(get_object_ref_type(std::ptr::null_mut(), g), 2);
        assert!(h.local(0).is_null());
    }
}
