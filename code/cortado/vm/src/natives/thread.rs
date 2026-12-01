//! java.lang.Thread's natives (Thread.c's table, registered by
//! Thread.registerNatives in HotSpot) and those of java.lang.ref.
//!
//! Since chapter 15 Thread.start0 starts a thread (thread.rs), and the
//! natives that block, sleep0 here, park in unsafe_.rs, Object.wait0 in
//! lang.rs and the Reference Handler's waitForReferencePendingList, do
//! it as safe threads (safepoint.rs): a collection may run while they
//! block.
use super::{Native, boolean, nothing, r, reference};
use crate::abort::Abort;
use crate::runtime::Vm;
use std::time::{Duration, Instant};

pub(super) fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    let f: Native = match (class, name, desc) {
        ("java/lang/Thread", "registerNatives", _) => nothing,
        ("java/lang/Thread", "currentThread" | "currentCarrierThread", _) => {
            |vm, _, _| Ok(reference(vm.thread_object))
        }
        ("java/lang/Thread", "start0", "()V") => |vm, _, a| {
            vm.start_thread(r(a[0]))?;
            Ok(0)
        },
        // Priorities and names do not reach the OS thread.
        ("java/lang/Thread", "setPriority0" | "setNativeName", _) => nothing,
        // Thread.interrupt has set the field `interrupted`; the VM wakes
        // the thread if it sleeps, waits or parks (JVM_Interrupt).
        ("java/lang/Thread", "interrupt0", _) => |vm, _, a| {
            if let Some(e) = vm.entry_of_object(r(a[0])) {
                e.interrupted
                    .store(true, std::sync::atomic::Ordering::Release);
                e.event.unpark();
                e.parker.unpark();
            }
            Ok(0)
        },
        // Thread.getAndClearInterrupt cleared the field.
        ("java/lang/Thread", "clearInterruptEvent", _) => |vm, _, _| {
            let e = vm.thread_entry(vm.index);
            e.interrupted
                .store(false, std::sync::atomic::Ordering::Release);
            Ok(0)
        },
        ("java/lang/Thread", "yield0", _) => |_, _, _| {
            std::thread::yield_now();
            Ok(0)
        },
        ("java/lang/Thread", "ensureMaterializedForStackWalk", _) => nothing,
        // JVM_Sleep: an InterruptedException if the thread is interrupted
        // before or while it sleeps, with the interrupt cleared.
        ("java/lang/Thread", "sleep0", "(J)V") => |vm, t, a| {
            let ns = (a[0] as i64).max(0) as u64;
            let deadline = Instant::now() + Duration::from_nanos(ns);
            let e = vm.thread_entry(vm.index);
            if !vm.take_interrupt() {
                let flag = &e.interrupted;
                vm.blocking(t, || {
                    while !flag.load(std::sync::atomic::Ordering::Acquire) {
                        if !e.event.park(Some(deadline)) {
                            break;
                        }
                    }
                });
                if !vm.take_interrupt() {
                    return Ok(0);
                }
            }
            let ie = "java.lang.InterruptedException";
            Err(Abort::exception(ie, "sleep interrupted"))
        },
        ("java/lang/Thread", "holdsLock", _) => {
            |vm, _, a| Ok(boolean(vm.holds_lock(r(a[0]))))
        }
        ("java/lang/Thread", "getThreads", _) => |vm, _, _| {
            let all = vm.live_thread_objects();
            Ok(reference(vm.new_ref_array("java/lang/Thread", &all)?))
        },
        ("java/lang/Thread", "getStackTrace0", _) => |_, _, _| Ok(0),
        // Thread.getAllStackTraces asks for every thread's stack; cortado
        // answers with empty ones (HotSpot walks each stack at a
        // safepoint, VM_ThreadDump).
        ("java/lang/Thread", "dumpThreads", _) => |vm, _, a| {
            let n = vm.heap.get::<i32>(r(a[0]), crate::object::LENGTH);
            let ste = "java/lang/StackTraceElement";
            let mut empty = Vec::new();
            for _ in 0..n {
                empty.push(vm.new_ref_array(ste, &[])?);
            }
            let loader = crate::class::Loader::Boot;
            let class = vm.array_class(loader, &format!("[[L{ste};"))?;
            let out = vm.new_array(class, n)?;
            let base = crate::object::array_base(crate::object::Kind::Ref);
            for (i, &e) in empty.iter().enumerate() {
                vm.heap.put_ref(out, base + 4 * i, e);
            }
            Ok(reference(out))
        },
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
            let mut m = vm.memory.lock().unwrap();
            let at = m.allocate(8);
            let b = m.bytes(at, 8).expect("just allocated");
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
            |vm, _, _| Ok(boolean(vm.gc.lock().unwrap().pending != 0))
        }
        ("java/lang/ref/Reference", "getAndClearReferencePendingList", _) => {
            |vm, _, _| {
                let mut g = vm.gc.lock().unwrap();
                Ok(reference(std::mem::take(&mut g.pending)))
            }
        }
        // The Reference Handler waits here until a collection puts
        // references on the pending list (JVM_WaitForReferencePendingList
        // waits on Heap_lock): a safe thread while it waits.
        ("java/lang/ref/Reference", "waitForReferencePendingList", _) => {
            |vm, t, _| {
                let shared = vm.shared.clone();
                let th = &shared.threads;
                loop {
                    if shared.gc.lock().unwrap().pending != 0 {
                        return Ok(0);
                    }
                    let seen = *th.references.lock().unwrap();
                    vm.blocking(t, || {
                        let mut n = th.references.lock().unwrap();
                        while *n == seen {
                            n = th.references_cond.wait(n).unwrap();
                        }
                    });
                }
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
