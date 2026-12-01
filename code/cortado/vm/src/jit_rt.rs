//! Calls into compiled code, and the functions compiled code calls back
//! (chapter 16; chapter 17 adds the optimizing JIT's: deopt, the
//! allocations, the type checks, the locks, the safepoint). Like heap.rs,
//! jni.rs, safepoint.rs and signals.rs, a module of the vm crate allowed
//! `unsafe` code: a call into machine code, and turning the pointers a
//! `Ctx` carries back into the VM and the thread.
//!
//! The protocol: a Rust function holding `&mut Vm` and `&mut Thread`
//! (`enter_compiled`) turns them into raw pointers, puts them in a fresh
//! `Ctx`, and calls the code; until the code returns, it does not touch
//! either again. The code calls `slow`, `call` or `poll`, which turn the
//! pointers back into references for the length of the helper, the only
//! references to the VM and the thread in use while it runs. Compiled
//! code holds no reference to anything in the heap or the slot array
//! across that call (its values are in the slots), so the helper may
//! change both, run the collector, and stop at a safepoint.
//!
//! Each `Vm` and `Thread` belongs to one OS thread (chapter 15), and so
//! does each `Ctx`: compiled code of one thread never sees another's.
#![allow(unsafe_code)]

use crate::interp::Thread;
use crate::runtime::Vm;
use jit::opt::Helpers;
use jit::{CodeCache, Ctx};

/// What polls read under `-Xgc:stress` (chapter 17): always set, so that
/// every poll calls its helper, and the optimized code's oop maps at
/// polls are tested by the collections the helper starts.
static ALWAYS: u8 = 1;

/// Native stack kept for Rust below the lowest compiled frame: the
/// helpers, the interpreter they call (a frame of `Vm::run` is several
/// KB), and the natives it calls in turn.
const RESERVE: u64 = 1 << 20;

impl Vm {
    /// Runs the compiled method at `entry` for the top frame of `t`.
    /// Returns the status, and the pc and depth where the code stopped.
    pub(crate) fn enter_compiled(
        &mut self,
        t: &mut Thread,
        entry: usize,
    ) -> (u64, u32, u32) {
        let f = t.frames.last().expect("a frame");
        let m = f.method;
        let lp = f.lp;
        // Every caller has checked this already, as the interpreter's
        // invoke does before it pushes a frame.
        debug_assert!(
            lp + m.max_locals + m.max_stack <= t.stack.len(),
            "the frame of {} lies outside the stack",
            m.full_name()
        );
        if self.jit_thread.stack_limit == 0 {
            self.jit_thread.stack_limit = stack_limit();
        }
        let mut ctx = Ctx {
            heap: self.heap.base_addr() as u64,
            stack_limit: self.jit_thread.stack_limit,
            pc: 0,
            depth: 0,
            vm: 0,
            thread: 0,
            poll: if self.gc_config.stress {
                &raw const ALWAYS as u64
            } else {
                self.safepoint.requested.as_ptr() as u64
            },
            cards: self.heap.cards_addr() as u64,
        };
        let vm: *mut Vm = self;
        let thread: *mut Thread = t;
        ctx.vm = vm as usize;
        ctx.thread = thread as usize;
        // SAFETY: lp is inside the slot array (checked above), which
        // never grows or moves: it is allocated once in Thread::new.
        let lp = unsafe { (*thread).stack.as_mut_ptr().add(lp) };
        // SAFETY: `entry` came from our code cache, which lives as long
        // as the VM (the compiled code of a method is never freed); the
        // frame fits the slot array; ctx holds the heap's base and the
        // card table's, which do not move (heap.rs allocates both once),
        // the safepoint flag in the shared state, which outlives every
        // thread (or a static), and the VM and thread pointers, which
        // nothing else uses until this returns.
        let status = unsafe { CodeCache::enter(entry, &mut ctx, lp) };
        (status, ctx.pc, ctx.depth)
    }
}

/// Turns a `Ctx`'s pointers back into the VM and the thread.
///
/// # Safety
///
/// `ctx` must be the Ctx that `enter_compiled` made, on the stack of a
/// call that is still running: its `vm` and `thread` are pointers made
/// from that function's own references, which it does not use until the
/// code returns, so the two references made here are the only ones in
/// use while the helper runs.
unsafe fn vm_and_thread<'a>(ctx: *mut Ctx) -> (&'a mut Vm, &'a mut Thread) {
    // SAFETY: as the function's contract says.
    unsafe {
        let c = &*ctx;
        (&mut *(c.vm as *mut Vm), &mut *(c.thread as *mut Thread))
    }
}

/// The address compiled code calls for an instruction it leaves to the
/// VM.
pub(crate) fn slow_address() -> usize {
    slow as *const () as usize
}

/// `arg` is the pc and the stack depth of the instruction (jit.rs).
/// A panic here aborts cortado: it cannot unwind through machine code,
/// and an `extern` function stops it (a bug, reported as one).
extern "sysv64" fn slow(ctx: *mut Ctx, arg: u64) -> u64 {
    // SAFETY: compiled code passes the Ctx enter_compiled made.
    let (vm, t) = unsafe { vm_and_thread(ctx) };
    vm.jit_slow(t, (arg >> 32) as usize, arg as u32 as usize)
}

/// The address compiled code calls for a call resolved at compile time.
pub(crate) fn call_address() -> usize {
    call as *const () as usize
}

/// `site` is the address of a CallSite that jit.rs leaked when it
/// compiled the call.
extern "sysv64" fn call(ctx: *mut Ctx, site: u64) -> u64 {
    // SAFETY: as for `slow`; and `site` is the address of a CallSite
    // that jit.rs leaked when it compiled the call: never moved, never
    // freed, never written, owned by nothing the helper borrows.
    let (vm, t, site) = unsafe {
        let site = &*(site as *const crate::jit::CallSite);
        let (vm, t) = vm_and_thread(ctx);
        (vm, t, site)
    };
    vm.jit_call_site(t, site)
}

/// The address compiled code calls when its safepoint poll finds the
/// flag set.
pub(crate) fn poll_address() -> usize {
    poll as *const () as usize
}

/// `arg` is the pc and depth of the poll, as for `slow`.
extern "sysv64" fn poll(ctx: *mut Ctx, arg: u64) -> u64 {
    // SAFETY: compiled code passes the Ctx enter_compiled made.
    let (vm, t) = unsafe { vm_and_thread(ctx) };
    vm.jit_poll(t, (arg >> 32) as usize, arg as u32 as usize)
}

/// The lowest stack address compiled code may run at: the bottom of
/// this thread's stack, as glibc knows it, plus `RESERVE`.
pub(crate) fn stack_limit() -> u64 {
    let mut addr: *mut libc::c_void = std::ptr::null_mut();
    let mut size = 0usize;
    // SAFETY: a zeroed pthread_attr_t is what pthread_getattr_np fills
    // in; addr and size are valid for writes; the attribute is
    // destroyed once read.
    let ok = unsafe {
        let mut attr: libc::pthread_attr_t = std::mem::zeroed();
        if libc::pthread_getattr_np(libc::pthread_self(), &mut attr) != 0 {
            false
        } else {
            let r = libc::pthread_attr_getstack(&attr, &mut addr, &mut size);
            libc::pthread_attr_destroy(&mut attr);
            r == 0
        }
    };
    // Without the answer, no compiled code runs at all.
    if !ok {
        return u64::MAX;
    }
    addr as u64 + RESERVE.min(size as u64 / 2)
}

/// Chapter 17: optimized code left at a site (`code << 32 | site`);
/// `saved` is where its exit stub stored the registers, 32 words.
extern "sysv64" fn deopt(
    ctx: *mut Ctx,
    at: u64,
    status: u64,
    saved: *const u64,
) -> u64 {
    // SAFETY: compiled code passes the Ctx enter_compiled made, and the
    // 32 words its exit stub stored on the native stack just below its
    // return address, which stay there, unwritten, until this returns.
    let (vm, t, regs) = unsafe {
        let (vm, t) = vm_and_thread(ctx);
        (vm, t, &*saved.cast::<[u64; 32]>())
    };
    vm.opt_deopt(t, regs, (at >> 32) as u32, at as u32, status)
}

extern "sysv64" fn new_object(ctx: *mut Ctx, tag: u64, class: u64) -> u64 {
    // SAFETY: compiled code passes the Ctx enter_compiled made.
    let (vm, t) = unsafe { vm_and_thread(ctx) };
    vm.opt_new_object(t, tag, class)
}

extern "sysv64" fn new_array(
    ctx: *mut Ctx,
    tag: u64,
    class: u64,
    len: u64,
) -> u64 {
    // SAFETY: compiled code passes the Ctx enter_compiled made.
    let (vm, t) = unsafe { vm_and_thread(ctx) };
    vm.opt_new_array(t, tag, class, len)
}

extern "sysv64" fn subtype(ctx: *mut Ctx, _: u64, r: u64, class: u64) -> u64 {
    // SAFETY: compiled code passes the Ctx enter_compiled made.
    let (vm, _) = unsafe { vm_and_thread(ctx) };
    vm.opt_subtype(r, class)
}

extern "sysv64" fn may_store(ctx: *mut Ctx, _: u64, a: u64, v: u64) -> u64 {
    // SAFETY: compiled code passes the Ctx enter_compiled made.
    let (vm, _) = unsafe { vm_and_thread(ctx) };
    vm.opt_may_store(a, v)
}

extern "sysv64" fn safepoint(ctx: *mut Ctx, tag: u64) -> u64 {
    // SAFETY: compiled code passes the Ctx enter_compiled made.
    let (vm, t) = unsafe { vm_and_thread(ctx) };
    vm.opt_safepoint(t, tag)
}

extern "sysv64" fn monitor(ctx: *mut Ctx, _: u64, o: u64, enter: u64) -> u64 {
    // SAFETY: compiled code passes the Ctx enter_compiled made.
    let (vm, _) = unsafe { vm_and_thread(ctx) };
    vm.opt_monitor(o, enter)
}

extern "sysv64" fn arraycopy(ctx: *mut Ctx, _: u64, out: u64) -> u64 {
    // SAFETY: compiled code passes the Ctx enter_compiled made.
    let (vm, t) = unsafe { vm_and_thread(ctx) };
    vm.opt_arraycopy(t, out)
}

/// The addresses of the helpers optimized code calls.
pub(crate) fn opt_helpers() -> Helpers {
    Helpers {
        call: call as *const () as usize,
        deopt: deopt as *const () as usize,
        new_object: new_object as *const () as usize,
        new_array: new_array as *const () as usize,
        subtype: subtype as *const () as usize,
        may_store: may_store as *const () as usize,
        safepoint: safepoint as *const () as usize,
        monitor: monitor as *const () as usize,
        arraycopy: arraycopy as *const () as usize,
    }
}
