//! Java threads as OS threads (chapter 15). Each java.lang.Thread that
//! starts gets a Rust thread of its own, with its own interpreter stack
//! (interp.rs's Thread) and its own view of the VM (runtime.rs's Vm).
//! This module keeps the table of threads, which the collector walks to
//! find every thread's roots, and each thread's parker, which
//! LockSupport.park, Thread.sleep and Object.wait block on.
use crate::heap::Ref;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;
use std::time::Instant;

/// The VM's threads, by index (`Vm::index`; java.lang.Thread's `eetop`
/// holds the index plus one, as HotSpot's holds its JavaThread*).
#[derive(Default)]
pub(crate) struct Threads {
    pub table: Mutex<Vec<Option<Arc<ThreadEntry>>>>,
    /// How many collections have put references on the pending list;
    /// the Reference Handler waits for it to change
    /// (waitForReferencePendingList).
    pub references: Mutex<u64>,
    pub references_cond: Condvar,
    /// How many non-daemon threads are alive.
    pub alive: Mutex<usize>,
    pub alive_cond: Condvar,
}

impl Threads {
    /// The thread with index `i`, if it is alive.
    pub fn entry(&self, i: usize) -> Option<Arc<ThreadEntry>> {
        let t = self.table.lock().expect("threads");
        t.get(i).cloned().flatten()
    }

    /// Adds a thread for java.lang.Thread `object`; its index.
    pub fn add(&self, object: Ref, daemon: bool) -> usize {
        let e = Arc::new(ThreadEntry {
            parker: Event::default(),
            event: Event::default(),
            interrupted: AtomicBool::new(false),
            daemon,
            object: crate::sync::Cell::new(object),
        });
        let mut t = self.table.lock().expect("threads");
        if !daemon {
            *self.alive.lock().expect("threads") += 1;
        }
        match t.iter().position(Option::is_none) {
            Some(i) => {
                t[i] = Some(e);
                i
            }
            None => {
                t.push(Some(e));
                t.len() - 1
            }
        }
    }

    /// Thread `i` has finished.
    pub fn remove(&self, i: usize) {
        let mut t = self.table.lock().expect("threads");
        if let Some(Some(e)) = t.get(i)
            && !e.daemon
        {
            *self.alive.lock().expect("threads") -= 1;
            self.alive_cond.notify_all();
        }
        t[i] = None;
    }

    /// Waits until only daemon threads and `keep` non-daemon ones are
    /// left (HotSpot's DestroyJavaVM waits for the last non-daemon).
    pub fn wait_for_non_daemons(&self, keep: usize) {
        let mut n = self.alive.lock().expect("threads");
        while *n > keep {
            n = self.alive_cond.wait(n).expect("threads");
        }
    }

    /// A collection put references on the pending list: wake the
    /// Reference Handler (HotSpot notifies Heap_lock's waiters).
    pub fn reference_pending(&self) {
        *self.references.lock().expect("references") += 1;
        self.references_cond.notify_all();
    }
}

/// What other threads need to reach a thread: the events it blocks on,
/// its interrupt, and its java.lang.Thread.
pub(crate) struct ThreadEntry {
    /// LockSupport.park's permit (HotSpot's Parker).
    pub parker: Event,
    /// What sleep and Object.wait block on (HotSpot's ParkEvent).
    pub event: Event,
    /// Thread.interrupt0 sets it, with the Java field `interrupted`, so
    /// that a blocked thread can see it without reading the heap.
    pub interrupted: AtomicBool,
    pub daemon: bool,
    /// The thread's java.lang.Thread, kept up to date by the collector.
    pub object: crate::sync::Cell<Ref>,
}

/// A permit and a condition variable: `park` waits for the permit (or a
/// deadline) and takes it, `unpark` gives it (HotSpot's Parker and
/// ParkEvent, park.hpp).
#[derive(Default)]
pub(crate) struct Event {
    permit: Mutex<bool>,
    cond: Condvar,
}

impl Event {
    /// Waits for the permit until `deadline` (None: for ever); false if
    /// the deadline passed first. Consumes the permit.
    pub fn park(&self, deadline: Option<Instant>) -> bool {
        let mut p = self.permit.lock().expect("an event");
        while !*p {
            match deadline {
                None => p = self.cond.wait(p).expect("an event"),
                Some(d) => {
                    let now = Instant::now();
                    if now >= d {
                        return false;
                    }
                    p = self.cond.wait_timeout(p, d - now).expect("an event").0;
                }
            }
        }
        *p = false;
        true
    }

    pub fn unpark(&self) {
        *self.permit.lock().expect("an event") = true;
        self.cond.notify_all();
    }
}

/// A lock the thread that holds it may take again (std has none): the
/// loader lock.
#[derive(Default)]
pub(crate) struct ReentrantLock {
    state: Mutex<Option<(ThreadId, usize)>>,
    cond: Condvar,
}

impl ReentrantLock {
    pub fn lock(&self) -> ReentrantGuard<'_> {
        let me = std::thread::current().id();
        let mut s = self.state.lock().expect("lock state");
        loop {
            match *s {
                None => {
                    *s = Some((me, 1));
                    break;
                }
                Some((t, n)) if t == me => {
                    *s = Some((t, n + 1));
                    break;
                }
                Some(_) => s = self.cond.wait(s).expect("lock state"),
            }
        }
        ReentrantGuard { lock: self }
    }
}

pub(crate) struct ReentrantGuard<'a> {
    lock: &'a ReentrantLock,
}

impl Drop for ReentrantGuard<'_> {
    fn drop(&mut self) {
        let mut s = self.lock.state.lock().expect("lock state");
        match *s {
            Some((t, n)) if n > 1 => *s = Some((t, n - 1)),
            _ => {
                *s = None;
                self.lock.cond.notify_one();
            }
        }
    }
}

const THREAD: &str = "java/lang/Thread";
const HOLDER: &str = "java/lang/Thread$FieldHolder";
/// JavaThreadStatus (jvmti.h's bits): RUNNABLE is ALIVE | RUNNABLE,
/// TERMINATED is TERMINATED.
const RUNNABLE: i32 = 5;
const TERMINATED: i32 = 2;
/// A Java thread's Rust stack: nested calls of the interpreter
/// (initializers, JNI callbacks) run on it, up to MAX_NESTING deep.
const RUST_STACK: usize = 64 << 20;

/// What a thread the VM starts runs.
enum Body {
    /// java.lang.Thread.run(): a thread the program or the JDK started.
    Run,
    /// The Signal Dispatcher's loop.
    Signals,
}

impl crate::runtime::Vm {
    /// This VM's thread `i`.
    pub(crate) fn thread_entry(&self, i: usize) -> Arc<ThreadEntry> {
        self.threads.entry(i).expect("a running thread's entry")
    }

    /// The thread whose java.lang.Thread is `o`, if it runs: `eetop`
    /// holds its index plus one.
    pub(crate) fn entry_of_object(&self, o: Ref) -> Option<Arc<ThreadEntry>> {
        let eetop = self.heap.get::<i64>(o, self.off(THREAD, "eetop"));
        if eetop <= 0 {
            return None;
        }
        self.threads.entry(eetop as usize - 1)
    }

    /// Whether this thread was interrupted; if so, the interrupt is
    /// cleared, in the VM and in the Thread's field (JVM_Sleep and
    /// ObjectMonitor::wait clear it when they throw).
    pub(crate) fn take_interrupt(&mut self) -> bool {
        let e = self.thread_entry(self.index);
        if !e
            .interrupted
            .swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            return false;
        }
        let at = self.off(THREAD, "interrupted");
        self.heap.put_volatile::<u8>(self.thread_object, at, 0);
        true
    }

    /// Every running thread's java.lang.Thread (Thread.getThreads).
    pub(crate) fn live_thread_objects(&self) -> Vec<Ref> {
        let t = self.threads.table.lock().expect("threads");
        t.iter().flatten().map(|e| e.object.get()).collect()
    }

    /// The main thread's entry, made at boot for its java.lang.Thread.
    pub(crate) fn register_main(&mut self, me: Ref) {
        let i = self.threads.add(me, false);
        assert_eq!(i, 0, "the main thread is the first");
        self.index = 0;
        self.heap.put::<i64>(me, self.off(THREAD, "eetop"), 1);
    }

    /// Thread.start0 (JVM_StartThread): a Rust thread for java.lang.Thread
    /// `o`, with its own interpreter stack and view of the VM, that runs
    /// `o.run()`. The entry goes into the thread table first, so that
    /// the collector keeps `o` up to date until the new thread runs.
    pub(crate) fn start_thread(&mut self, o: Ref) -> Result<(), crate::Abort> {
        self.spawn(o, Body::Run)
    }

    /// The Signal Dispatcher (HotSpot's os::initialize_jdk_signal_support,
    /// after initPhase1): a daemon in the system thread group that waits
    /// for signals and dispatches them to Java.
    pub(crate) fn start_signal_dispatcher(
        &mut self,
        t: &mut crate::interp::Thread,
        system: Ref,
    ) -> Result<(), crate::Abort> {
        let id = self.known(THREAD);
        let name = self.new_string("Signal Dispatcher")?;
        let d = "(Ljava/lang/ThreadGroup;Ljava/lang/String;)V";
        let o =
            self.construct(t, id, d, &[u64::from(system), u64::from(name)])?;
        let holder = self.heap.get::<u32>(o, self.off(THREAD, "holder"));
        self.heap.put::<u8>(holder, self.off(HOLDER, "daemon"), 1);
        self.heap
            .put::<i32>(holder, self.off(HOLDER, "priority"), 9);
        self.spawn(o, Body::Signals)
    }

    fn spawn(&mut self, o: Ref, body: Body) -> Result<(), crate::Abort> {
        if self.heap.get::<i64>(o, self.off(THREAD, "eetop")) != 0 {
            let e = "java.lang.IllegalThreadStateException";
            return Err(crate::Abort::exception(e, ""));
        }
        let holder = self.heap.get::<u32>(o, self.off(THREAD, "holder"));
        let daemon = self.heap.get::<u8>(holder, self.off(HOLDER, "daemon"));
        let i = self.threads.add(o, daemon != 0);
        self.heap
            .put::<i64>(o, self.off(THREAD, "eetop"), i as i64 + 1);
        let status = self.off(HOLDER, "threadStatus");
        self.heap.put::<i32>(holder, status, RUNNABLE);
        if self.trace.threads {
            eprintln!("[thread] started \"{}\"", self.thread_name(o));
        }
        let shared = self.shared.clone();
        // Counted as running now, so that a collection waits for it.
        shared.safepoint.register();
        let spawned = std::thread::Builder::new().stack_size(RUST_STACK).spawn(
            move || {
                let mut vm = crate::runtime::Vm::for_thread(shared, i);
                vm.thread_main(i, body);
            },
        );
        if spawned.is_err() {
            self.safepoint.unregister();
            self.threads.remove(i);
            let e = "java.lang.OutOfMemoryError";
            return Err(crate::Abort::exception(
                e,
                "unable to create native thread",
            ));
        }
        Ok(())
    }

    /// A started thread's life (HotSpot's thread_entry and
    /// JavaThread::exit): run(), an uncaught exception to
    /// dispatchUncaughtException, Thread.exit(), then the VM's part of
    /// the exit: the thread is no longer alive, and whoever joins it,
    /// waiting on the Thread object, is notified.
    fn thread_main(&mut self, i: usize, body: Body) {
        let mut t = crate::interp::Thread::new(crate::interp::STACK_SLOTS);
        self.thread_object = self.thread_entry(i).object.get();
        let me = self.thread_object;
        if let Body::Signals = body {
            self.dispatch_signals(&mut t);
        }
        let r = self.call_virtual(&mut t, me, "run", "()V", &[]);
        if let Err(e) = r {
            match e.kind {
                crate::abort::Kind::Thrown(ex) => {
                    let me = self.thread_object;
                    let d = "(Ljava/lang/Throwable;)V";
                    let u = u64::from(ex);
                    let _ = self.call_virtual(
                        &mut t,
                        me,
                        "dispatchUncaughtException",
                        d,
                        &[u],
                    );
                }
                _ => {
                    let e = crate::interp::with_stack(e, &t);
                    eprintln!("cortado: in thread {i}: {e}");
                    std::process::exit(1);
                }
            }
        }
        let me = self.thread_object;
        let _ = self.call_virtual(&mut t, me, "exit", "()V", &[]);
        self.end_thread(&mut t);
        self.safepoint.unregister();
        self.threads.remove(i);
    }

    /// The Signal Dispatcher's loop: a signal at a time, to
    /// Signal.dispatch(int), which runs the Java handler on a new thread.
    fn dispatch_signals(&mut self, t: &mut crate::interp::Thread) -> ! {
        loop {
            let sig = self.blocking(t, crate::signals::wait);
            let r = self.call_static(
                t,
                "jdk/internal/misc/Signal",
                "dispatch",
                "(I)V",
                &[u64::from(sig as u32)],
            );
            if let Err(e) = r {
                eprintln!("cortado: Signal Dispatcher: {e}");
            }
        }
    }

    /// The thread is no longer alive: Thread.isAlive() reads eetop, and
    /// Thread.join waits on the Thread object until it is (HotSpot's
    /// ensure_join).
    fn end_thread(&mut self, t: &mut crate::interp::Thread) {
        let me = self.thread_object;
        self.monitor_enter(t, me);
        let me = self.thread_object;
        let holder = self.heap.get::<u32>(me, self.off(THREAD, "holder"));
        let status = self.off(HOLDER, "threadStatus");
        self.heap.put::<i32>(holder, status, TERMINATED);
        self.heap
            .put_volatile::<i64>(me, self.off(THREAD, "eetop"), 0);
        let _ = self.notify(me, true);
        let _ = self.monitor_exit(me);
    }

    /// The main thread at the end (HotSpot's DestroyJavaVM): the VM's
    /// part of its exit, then a wait until every other non-daemon thread
    /// has finished.
    pub(crate) fn end_main(&mut self, t: &mut crate::interp::Thread) {
        self.end_thread(t);
        let shared = self.shared.clone();
        self.blocking(t, || shared.threads.wait_for_non_daemons(1));
    }
}

#[cfg(test)]
mod tests {
    use super::Event;
    use std::time::{Duration, Instant};

    #[test]
    fn park_waits_for_a_permit_or_the_deadline() {
        let e = Event::default();
        let soon = Instant::now() + Duration::from_millis(20);
        assert!(!e.park(Some(soon)), "no permit: the deadline passes");
        e.unpark();
        assert!(e.park(None), "a permit given before park is kept");
        let e = std::sync::Arc::new(Event::default());
        let other = e.clone();
        let t = std::thread::spawn(move || other.park(None));
        e.unpark();
        assert!(t.join().unwrap());
    }
}
