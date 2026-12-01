//! Safepoints (chapter 15): stopping every thread for the collector.
//!
//! A moving collector rewrites references in every thread's frames, so
//! while it runs no other thread may run Java code. HotSpot's answer, and
//! cortado's, is to make each thread stop itself: the collector raises a
//! flag, and every thread checks it at a **safepoint poll** (a backward
//! branch, a call or a return, in the interpreter) and stops there, with
//! its frames written back where the collector can read them. A thread
//! that is blocked (sleeping, parked, waiting for a monitor) is safe
//! already, as long as it does not touch the heap before it has checked
//! the flag again: HotSpot calls that state `_thread_blocked`, and a
//! thread in native code `_thread_in_native`.
//!
//! One rule from chapter 13 stays: a thread inside Java code that Rust
//! called (an initializer, a bootstrap method, a JNI callback, nesting
//! above 1) may have references in Rust variables that no collector can
//! see. Such a thread does not stop at polls; it runs on until it is back
//! in plain Java code. If it blocks there, the collection gives up and
//! the allocation that wanted it goes to the old generation.
//!
//! The collector reads and writes a stopped thread's frames and its view
//! of the VM through pointers the thread publishes when it stops. That is
//! this module's `unsafe` code.
#![allow(unsafe_code)]

use crate::interp::Thread;
use crate::runtime::Vm;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Instant;

/// The safepoint's state: how many threads are running (in Java code or
/// in the VM, where the collector may not touch them), the threads that
/// are stopped or blocked, safe, and their published pointers.
#[derive(Default)]
pub(crate) struct Safepoint {
    /// A collector wants every thread stopped: the polls read this.
    pub requested: AtomicBool,
    state: Mutex<State>,
    cond: Condvar,
}

#[derive(Default)]
struct State {
    running: usize,
    /// Threads blocked inside Java code that Rust called: not safe, and
    /// not going to reach a poll soon.
    blocked_unsafe: usize,
    /// A collection is running.
    collecting: bool,
    /// The threads that are safe now, and where their frames are.
    safe: Vec<Published>,
}

/// A safe thread's view of the VM and its frames, published for the
/// collector.
struct Published {
    vm: *mut Vm,
    t: *mut Thread,
}

// SAFETY: the pointers are only followed by the collecting thread while
// the thread that published them is waiting in this module and does not
// touch them (see `stop_the_world`), so moving them between threads is
// what they are for.
unsafe impl Send for Published {}

/// A thread stopped for the collector: its view of the VM and its stack.
pub(crate) struct Stopped<'a> {
    pub vm: &'a mut Vm,
    pub t: &'a mut Thread,
}

/// The other threads, stopped, for the length of one collection.
pub(crate) struct World {
    pub threads: Vec<Stopped<'static>>,
    /// When the collector asked, and how long the threads took to stop.
    start: Instant,
    reached: std::time::Duration,
}

impl Safepoint {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("the safepoint's lock")
    }

    /// A thread starts running Java code (the main thread at boot, a new
    /// thread in Thread.start0, counted by its parent). It does not wait
    /// for a collection: the caller is a running thread, so no collection
    /// can be under way, only one asked for, which waits for the caller,
    /// and for the new thread, until both reach a poll. (Until chapter 16
    /// it waited for `collecting` to clear, and a collector that waited
    /// for the parent deadlocked with it: Counter under -Xgc:stress.)
    pub fn register(&self) {
        self.lock().running += 1;
    }

    /// A thread has finished.
    pub fn unregister(&self) {
        let mut s = self.lock();
        s.running -= 1;
        self.cond.notify_all();
    }
}

impl Vm {
    /// The safepoint poll: if a collector waits, stop here until it is
    /// done. Thread `t`'s frames must be written back (pc and sp) and
    /// hold every reference the thread uses.
    #[inline(always)]
    pub(crate) fn poll(&mut self, t: &mut Thread) {
        if self.safepoint.requested.load(Ordering::Relaxed) && self.nesting <= 1
        {
            self.block_safely(t, || ());
        }
    }

    /// Runs `f`, which blocks (sleeps, parks, waits for a lock) and does
    /// not touch the heap, as a safe thread: a collection may run while
    /// it blocks. Afterwards, the thread waits for the collection, if
    /// one is running, before it goes on: its frames may have changed.
    /// Inside Java code that Rust called, the thread is not safe; it
    /// still lets collections know it is blocked, so they give up
    /// instead of waiting for it.
    pub(crate) fn blocking<R>(
        &mut self,
        t: &mut Thread,
        f: impl FnOnce() -> R,
    ) -> R {
        if self.nesting <= 1 && self.critical == 0 {
            return self.block_safely(t, f);
        }
        let sp = &self.shared.safepoint;
        {
            let mut s = sp.lock();
            s.running -= 1;
            s.blocked_unsafe += 1;
            sp.cond.notify_all();
        }
        let r = f();
        let mut s = sp.lock();
        while s.collecting {
            s = sp.cond.wait(s).expect("safepoint");
        }
        s.blocked_unsafe -= 1;
        s.running += 1;
        r
    }

    fn block_safely<R>(&mut self, t: &mut Thread, f: impl FnOnce() -> R) -> R {
        let shared = self.shared.clone();
        let sp = &shared.safepoint;
        let (vm, tp): (*mut Vm, *mut Thread) = (self, t);
        let me = Published { vm, t: tp };
        // From here until the thread is taken off the safe list, nothing
        // on this thread uses `self` or `t`: the collector may, through
        // the pointers just made from them.
        {
            let mut s = sp.lock();
            s.running -= 1;
            s.safe.push(me);
            sp.cond.notify_all();
        }
        let r = f();
        let mut s = sp.lock();
        while s.collecting || sp.requested.load(Ordering::Acquire) {
            s = sp.cond.wait(s).expect("safepoint");
        }
        if let Some(i) = s.safe.iter().position(|p| p.t == tp) {
            s.safe.swap_remove(i);
        }
        s.running += 1;
        r
    }

    /// Stops every other thread for a collection by this one: raises the
    /// flag and waits until every other thread is safe. Returns them, or
    /// None if the collection should not run now: another thread
    /// collected meanwhile (this thread was stopped for it, and eden is
    /// empty again), or a thread is blocked where it is not safe.
    pub(crate) fn stop_the_world(&mut self, t: &mut Thread) -> Option<World> {
        let shared = self.shared.clone();
        let sp = &shared.safepoint;
        let mut s = sp.lock();
        if s.collecting || sp.requested.load(Ordering::Acquire) {
            // Someone else is collecting: be stopped for it instead, but
            // only where a thread may stop. Chapter 17's handshake asks
            // from class initialization, which may be Java code that Rust
            // called (and chapter 20's loadClass runs on a stack the
            // collector does not know): there the thread only waits, as
            // a blocked one that is not safe, and that collection gives
            // up.
            drop(s);
            self.blocking(t, || ());
            return None;
        }
        let start = Instant::now();
        s.collecting = true;
        sp.requested.store(true, Ordering::Release);
        s.running -= 1;
        while s.running > 0 && s.blocked_unsafe == 0 {
            s = sp.cond.wait(s).expect("safepoint");
        }
        if s.blocked_unsafe > 0 {
            if self.trace.safepoint {
                eprintln!(
                    "[safepoint] not reached: {} thread(s) blocked in Java \
                     code that Rust called",
                    s.blocked_unsafe
                );
            }
            s.collecting = false;
            sp.requested.store(false, Ordering::Release);
            s.running += 1;
            sp.cond.notify_all();
            return None;
        }
        let threads = s
            .safe
            .iter()
            .map(|p| {
                // SAFETY: each pointer was made from the `&mut Vm` and
                // `&mut Thread` of a thread that then stopped using them
                // and is now waiting on `cond` until `collecting` is
                // false (block_safely), which only resume_the_world sets.
                // So until then these are the only references to that
                // thread's Vm and Thread, and the mutex orders the
                // collector's accesses after the thread's last ones and
                // before its next.
                unsafe {
                    Stopped {
                        vm: &mut *p.vm,
                        t: &mut *p.t,
                    }
                }
            })
            .collect();
        let reached = start.elapsed();
        Some(World {
            threads,
            start,
            reached,
        })
    }

    /// The collection is over: every stopped thread may go on.
    pub(crate) fn resume_the_world(&mut self, w: World) {
        self.resume_the_world_after(w, "Collect");
    }

    /// The same after the operation `what` (chapter 17: "Deoptimize",
    /// a safepoint with nothing to do but be reached).
    pub(crate) fn resume_the_world_after(&mut self, w: World, what: &str) {
        if self.trace.safepoint {
            let total = w.start.elapsed();
            eprintln!(
                "[safepoint] Safepoint \"{what}\", Reaching safepoint: {} \
                 ns, At safepoint: {} ns, Total: {} ns; {} other thread(s) \
                 stopped",
                w.reached.as_nanos(),
                (total - w.reached).as_nanos(),
                total.as_nanos(),
                w.threads.len()
            );
        }
        drop(w);
        let sp = &self.shared.safepoint;
        let mut s = sp.lock();
        s.collecting = false;
        sp.requested.store(false, Ordering::Release);
        s.running += 1;
        sp.cond.notify_all();
    }
}
