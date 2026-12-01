//! java.lang.Thread's natives (Thread.c's table, registered by
//! Thread.registerNatives in HotSpot) and those of java.lang.ref.
//!
//! cortado runs one thread until chapter 15: the main thread, whose
//! java.lang.Thread the boot makes (boot.rs). Thread.start0 records that
//! a thread was started and does not run it. The two threads the boot
//! starts, the Reference Handler and the Finalizer, wait for work that
//! only a garbage collector makes; since chapter 14 the collector does
//! the Reference Handler's work itself (gc.rs).
use super::{Native, boolean, nothing, r, reference};
use crate::abort::Abort;
use crate::runtime::Vm;

pub(super) fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    let f: Native = match (class, name, desc) {
        ("java/lang/Thread", "registerNatives", _) => nothing,
        ("java/lang/Thread", "currentThread" | "currentCarrierThread", _) => {
            |vm, _, _| Ok(reference(vm.thread_object))
        }
        ("java/lang/Thread", "start0", "()V") => |vm, _, a| {
            if vm.trace.threads {
                let n = vm.thread_name(r(a[0]));
                eprintln!("[thread] not started (chapter 15): \"{n}\"");
            }
            Ok(0)
        },
        // Priorities, names and interrupts have no OS thread to go to.
        (
            "java/lang/Thread",
            "setPriority0" | "setNativeName" | "interrupt0",
            _,
        ) => nothing,
        ("java/lang/Thread", "clearInterruptEvent" | "yield0", _) => nothing,
        ("java/lang/Thread", "ensureMaterializedForStackWalk", _) => nothing,
        ("java/lang/Thread", "sleep0", "(J)V") => |_, _, a| {
            let ns = (a[0] as i64).max(0) as u64;
            std::thread::sleep(std::time::Duration::from_nanos(ns));
            Ok(0)
        },
        // The only thread holds every lock it entered: cortado does not
        // keep track before chapter 15, and a program that asks with
        // assert Thread.holdsLock(x) gets yes.
        ("java/lang/Thread", "holdsLock", _) => |_, _, _| Ok(1),
        ("java/lang/Thread", "scopedValueCache", _) => {
            |vm, _, _| Ok(reference(vm.scoped_cache))
        }
        ("java/lang/Thread", "setScopedValueCache", _) => |vm, _, a| {
            vm.scoped_cache = r(a[0]);
            Ok(0)
        },
        ("java/lang/Thread", "findScopedValueBindings", _) => |_, _, _| Ok(0),
        // The address of the counter ThreadIdentifiers.next() bumps with
        // Unsafe.getAndAddLong(null, address, 1). HotSpot's counter
        // starts at 2: 1 is the main thread's (threadIdentifier.cpp).
        ("java/lang/Thread", "getNextThreadIdOffset", "()J") => |vm, _, _| {
            let at = vm.memory.allocate(8);
            let b = vm.memory.bytes(at, 8).expect("just allocated");
            b.copy_from_slice(&2i64.to_le_bytes());
            Ok(at)
        },
        ("java/lang/ref/Reference", "refersTo0", _)
        | ("java/lang/ref/PhantomReference", "refersTo0", _) => |vm, _, a| {
            let at = vm.off("java/lang/ref/Reference", "referent");
            Ok(boolean(vm.heap.get::<u32>(r(a[0]), at) == r(a[1])))
        },
        ("java/lang/ref/Reference", "get0", _) => |vm, _, a| {
            let at = vm.off("java/lang/ref/Reference", "referent");
            Ok(u64::from(vm.heap.get::<u32>(r(a[0]), at)))
        },
        ("java/lang/ref/Reference", "clear0", _) => |vm, _, a| {
            let at = vm.off("java/lang/ref/Reference", "referent");
            vm.heap.put::<u32>(r(a[0]), at, 0);
            Ok(0)
        },
        // The collector puts the references it cleared on the pending
        // list (chapter 14), and the Reference Handler's code takes them
        // (JVM_HasReferencePendingList and its neighbours, jvm.cpp).
        ("java/lang/ref/Reference", "hasReferencePendingList", _) => {
            |vm, _, _| Ok(boolean(vm.gc.pending != 0))
        }
        ("java/lang/ref/Reference", "getAndClearReferencePendingList", _) => {
            |vm, _, _| Ok(reference(std::mem::take(&mut vm.gc.pending)))
        }
        // cortado calls processPendingReferences only when the list is
        // not empty (gc.rs); with one thread, waiting for an empty one
        // would be waiting forever.
        ("java/lang/ref/Reference", "waitForReferencePendingList", _) => {
            |vm, _, _| {
                if vm.gc.pending != 0 {
                    return Ok(0);
                }
                let e = "waiting for the collector's references";
                Err(Abort::unsupported(e, 15))
            }
        }
        ("java/lang/ref/Finalizer", "isFinalizationEnabled", _) => {
            |_, _, _| Ok(1)
        }
        _ => return None,
    };
    Some(f)
}

impl Vm {
    /// A Thread's name, for traces.
    pub(crate) fn thread_name(&self, t: crate::heap::Ref) -> String {
        let s = self
            .heap
            .get::<u32>(t, self.off("java/lang/Thread", "name"));
        if s == 0 {
            String::new()
        } else {
            self.string(s)
        }
    }
}
