//! Monitors (chapter 15): `synchronized`, Object.wait and notify.
//!
//! Every Java object can be locked, and most never are, or only by one
//! thread at a time. So a lock starts thin: two bits of the object's mark
//! word, set with one compare-and-swap, and the object pushed on the
//! locking thread's lock stack, which says who owns it and how many
//! times (Bacon, Konuru, Murthy and Serrano's thin locks, 1998; the
//! lock-stack form is HotSpot's lightweight locking, LM_LIGHTWEIGHT,
//! experimental in JDK 21 and the default from 23). Only when a second
//! thread wants the lock, or the owner calls wait(), does the lock
//! inflate: the mark word's bits say "inflated", and a Monitor in a table
//! the VM keeps takes over (HotSpot's ObjectMonitor): an owner word that
//! threads take with a compare-and-swap, a count, and a mutex and a
//! condition variable for the threads that have to sleep, and for the
//! wait set.
//!
//! The lock bits, the low two of the mark word (heap.rs):
//! 00 free, 01 thin (owned by a thread that has the object on its
//! lock stack), 10 inflated.
use crate::abort::Abort;
use crate::heap::Ref;
use crate::interp::Thread;
use crate::object;
use crate::runtime::Vm;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

pub const FREE: u32 = 0;
pub const THIN: u32 = 1;
pub const INFLATED: u32 = 2;
const LOCK_BITS: u32 = 3;
/// Tries on a held lock before a thread goes to sleep on it.
const SPINS: usize = 1000;

/// The inflated monitors, by object. A moving collector rekeys the table
/// and drops the monitors of objects that died (gc.rs).
#[derive(Default)]
pub(crate) struct Monitors {
    pub table: RwLock<HashMap<Ref, Arc<Monitor>>>,
}

/// Who owns an inflated monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    None,
    /// The thread that held the lock thin when another thread inflated
    /// it, and still has the object on its lock stack (HotSpot's
    /// ANONYMOUS_OWNER).
    Anonymous,
    Thread(usize),
}

impl Owner {
    fn word(self) -> u64 {
        match self {
            Owner::None => 0,
            Owner::Anonymous => 1,
            Owner::Thread(i) => i as u64 + 2,
        }
    }

    fn of(w: u64) -> Owner {
        match w {
            0 => Owner::None,
            1 => Owner::Anonymous,
            i => Owner::Thread(i as usize - 2),
        }
    }
}

/// An inflated lock (HotSpot's ObjectMonitor).
pub(crate) struct Monitor {
    owner: AtomicU64,
    /// How many times more than once the owner entered; only the owner
    /// reads and writes it.
    recursions: AtomicUsize,
    sleepers: Mutex<Sleepers>,
    /// Where threads that could not take the lock sleep.
    entry: Condvar,
}

/// The threads asleep on a monitor.
#[derive(Default)]
struct Sleepers {
    /// How many wait to enter.
    entering: usize,
    /// The threads in wait(), in order, each with the flag notify sets.
    waiters: Vec<(usize, Arc<AtomicBool>)>,
}

impl Monitor {
    fn new(owner: Owner) -> Monitor {
        Monitor {
            owner: AtomicU64::new(owner.word()),
            recursions: AtomicUsize::new(0),
            sleepers: Mutex::default(),
            entry: Condvar::new(),
        }
    }

    fn owner(&self) -> Owner {
        Owner::of(self.owner.load(Ordering::Acquire))
    }

    fn sleepers(&self) -> MutexGuard<'_, Sleepers> {
        self.sleepers.lock().expect("a monitor")
    }

    /// Takes the lock for thread `me` if it is free: one CAS.
    fn try_take(&self, me: usize) -> bool {
        let me = Owner::Thread(me).word();
        self.owner
            .compare_exchange(0, me, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Sleeps until the lock is free and takes it for thread `me`.
    fn acquire(&self, me: usize) {
        if self.try_take(me) {
            return;
        }
        let mut s = self.sleepers();
        s.entering += 1;
        while !self.try_take(me) {
            s = self.entry.wait(s).expect("a monitor");
        }
        s.entering -= 1;
    }

    /// Lets go of the lock, and wakes a sleeping thread if there is one.
    fn release(&self) {
        self.recursions.store(0, Ordering::Relaxed);
        self.owner.store(0, Ordering::Release);
        let s = self.sleepers();
        if s.entering > 0 {
            self.entry.notify_one();
        }
    }
}

/// What the program sees when it unlocks, waits on or notifies an
/// object it does not own (ObjectMonitor's CHECK_OWNER).
fn not_owner() -> Abort {
    Abort::exception(
        "java.lang.IllegalMonitorStateException",
        "current thread is not owner",
    )
}

impl Vm {
    fn lock_bits(&self, o: Ref) -> u32 {
        self.heap.get::<u32>(o, object::MARK) & LOCK_BITS
    }

    /// Sets the lock bits of `o` from `from` to `to` if they are `from`,
    /// keeping the rest of the mark word (hash, age).
    fn cas_lock_bits(&self, o: Ref, from: u32, to: u32) -> bool {
        let m = self.heap.get::<u32>(o, object::MARK);
        if m & LOCK_BITS != from {
            return false;
        }
        let new = (m & !LOCK_BITS) | to;
        self.heap.cas::<u32>(o, object::MARK, m, new) == m
    }

    /// The fast path of monitorenter: a thin lock taken, or taken again,
    /// without blocking. False if the slow path is needed.
    #[inline]
    pub(crate) fn try_enter(&mut self, o: Ref) -> bool {
        if self.cas_lock_bits(o, FREE, THIN) {
            self.lock_stack.push(o);
            return true;
        }
        if self.lock_bits(o) == THIN && self.lock_stack.contains(&o) {
            self.lock_stack.push(o);
            return true;
        }
        false
    }

    /// monitorenter (JVMS 6.5) and the entry of a synchronized method:
    /// takes the lock of `o`, waiting if another thread holds it. The
    /// caller has written thread `t`'s frames back: the wait is a
    /// safepoint, and `o` may move while this thread waits (it is not
    /// used afterwards).
    pub(crate) fn monitor_enter(&mut self, t: &mut Thread, o: Ref) {
        if self.try_enter(o) {
            return;
        }
        // Contended, or inflated already. A few spins first, since thin
        // locks are usually held briefly.
        if self.lock_bits(o) != INFLATED {
            for _ in 0..64 {
                std::hint::spin_loop();
                if self.try_enter(o) {
                    return;
                }
            }
        }
        let m = self.inflate(o);
        let me = self.index;
        match m.owner() {
            Owner::Thread(x) if x == me => {
                m.recursions.fetch_add(1, Ordering::Relaxed);
                return;
            }
            Owner::Anonymous if self.lock_stack.contains(&o) => {
                self.lock_stack.push(o);
                return;
            }
            _ => {}
        }
        // Spin on the owner word before sleeping: a futex wait and wake
        // cost microseconds, a critical section often less (HotSpot
        // spins adaptively, ObjectMonitor::TrySpin).
        for _ in 0..SPINS {
            if m.owner.load(Ordering::Relaxed) == 0 && m.try_take(me) {
                return;
            }
            std::hint::spin_loop();
        }
        self.blocking(t, || m.acquire(me));
    }

    /// The monitor of `o`, made if the lock is thin or free: from then on
    /// the lock bits say inflated. A thin lock's owner becomes the
    /// anonymous owner until it unlocks or waits.
    fn inflate(&mut self, o: Ref) -> Arc<Monitor> {
        if self.lock_bits(o) == INFLATED
            && let Some(m) = self.monitor_of(o)
        {
            return m;
        }
        let shared = self.shared.clone();
        let mut table = shared.monitors.table.write().expect("monitors");
        loop {
            match self.lock_bits(o) {
                INFLATED => {
                    if let Some(m) = table.get(&o) {
                        return m.clone();
                    }
                    // Only a thread holding the table's write lock sets
                    // the bits to inflated, and puts the monitor in.
                    panic!("cortado: inflated lock {o} with no monitor");
                }
                THIN => {
                    let m = Arc::new(Monitor::new(Owner::Anonymous));
                    if self.cas_lock_bits(o, THIN, INFLATED) {
                        table.insert(o, m.clone());
                        return m;
                    }
                }
                _ => {
                    let m = Arc::new(Monitor::new(Owner::None));
                    if self.cas_lock_bits(o, FREE, INFLATED) {
                        table.insert(o, m.clone());
                        return m;
                    }
                }
            }
        }
    }

    /// The monitor of an inflated lock.
    fn monitor_of(&self, o: Ref) -> Option<Arc<Monitor>> {
        let table = self.monitors.table.read().expect("monitors");
        table.get(&o).cloned()
    }

    /// monitorexit and the return of a synchronized method: an
    /// IllegalMonitorStateException if this thread does not own the lock
    /// (JVMS 6.5 monitorexit).
    pub(crate) fn monitor_exit(&mut self, o: Ref) -> Result<(), Abort> {
        let held = self.lock_stack.iter().rposition(|&x| x == o);
        if let Some(i) = held {
            self.lock_stack.remove(i);
            if self.lock_stack.contains(&o) {
                return Ok(()); // a recursive thin lock
            }
            if self.cas_lock_bits(o, THIN, FREE) {
                return Ok(());
            }
            // Inflated while this thread held it thin: the anonymous
            // owner was this thread, and it lets go now.
            let m = self.monitor_of(o).expect("an inflated lock's monitor");
            m.release();
            return Ok(());
        }
        if self.lock_bits(o) != INFLATED {
            return Err(not_owner());
        }
        let m = self.monitor_of(o).expect("an inflated lock's monitor");
        if m.owner() != Owner::Thread(self.index) {
            return Err(not_owner());
        }
        if m.recursions.load(Ordering::Relaxed) > 0 {
            m.recursions.fetch_sub(1, Ordering::Relaxed);
            return Ok(());
        }
        m.release();
        Ok(())
    }

    /// Thread.holdsLock.
    pub(crate) fn holds_lock(&self, o: Ref) -> bool {
        if self.lock_stack.contains(&o) {
            return true;
        }
        self.lock_bits(o) == INFLATED
            && self
                .monitor_of(o)
                .is_some_and(|m| m.owner() == Owner::Thread(self.index))
    }

    /// The monitor of `o`, inflated if it is thin, owned by this thread
    /// as an ordinary owner with its count: what wait() needs.
    fn owned_monitor(&mut self, o: Ref) -> Result<Arc<Monitor>, Abort> {
        let thin = self.lock_stack.iter().filter(|&&x| x == o).count();
        if thin == 0 {
            if self.lock_bits(o) != INFLATED {
                return Err(not_owner());
            }
            let m = self.monitor_of(o).expect("an inflated lock's monitor");
            if m.owner() != Owner::Thread(self.index) {
                return Err(not_owner());
            }
            return Ok(m);
        }
        // This thread holds it thin: after inflating, the owner is
        // anonymous, which is this thread; now it says so.
        let m = self.inflate(o);
        self.lock_stack.retain(|&x| x != o);
        let me = Owner::Thread(self.index).word();
        m.owner.store(me, Ordering::Release);
        m.recursions.store(thin - 1, Ordering::Relaxed);
        Ok(m)
    }

    /// Object.wait(timeout): lets go of the lock of `o`, waits until
    /// notified, interrupted or `millis` passed (0: no limit), and takes
    /// the lock again, as many times as it was held. Returns whether the
    /// thread was interrupted.
    pub(crate) fn wait(
        &mut self,
        t: &mut Thread,
        o: Ref,
        millis: i64,
    ) -> Result<bool, Abort> {
        let m = self.owned_monitor(o)?;
        let me = self.index;
        let entry = self.thread_entry(me);
        if self.take_interrupt() {
            return Ok(true);
        }
        let notified = Arc::new(AtomicBool::new(false));
        m.sleepers().waiters.push((me, notified.clone()));
        let recursions = m.recursions.load(Ordering::Relaxed);
        m.release();
        let deadline = (millis > 0)
            .then(|| Instant::now() + Duration::from_millis(millis as u64));
        let interrupted = &entry.interrupted;
        self.blocking(t, || {
            while !notified.load(Ordering::Acquire)
                && !interrupted.load(Ordering::Acquire)
            {
                if !entry.event.park(deadline) {
                    break; // timed out
                }
            }
            m.acquire(me);
        });
        m.sleepers()
            .waiters
            .retain(|w| !Arc::ptr_eq(&w.1, &notified));
        m.recursions.store(recursions, Ordering::Relaxed);
        Ok(self.take_interrupt())
    }

    /// Object.notify and notifyAll: the first waiting thread, or all of
    /// them, may go on once the lock is free again.
    pub(crate) fn notify(&mut self, o: Ref, all: bool) -> Result<(), Abort> {
        if self.lock_stack.contains(&o) {
            return Ok(()); // a thin lock has no waiters
        }
        if self.lock_bits(o) != INFLATED {
            return Err(not_owner());
        }
        let m = self.monitor_of(o).expect("an inflated lock's monitor");
        if m.owner() != Owner::Thread(self.index) {
            return Err(not_owner());
        }
        let mut s = m.sleepers();
        let n = if all { s.waiters.len() } else { 1 };
        let n = n.min(s.waiters.len());
        for (who, flag) in s.waiters.drain(..n) {
            flag.store(true, Ordering::Release);
            if let Some(e) = self.threads.entry(who) {
                e.event.unpark();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Monitor, Owner};

    #[test]
    fn an_owner_survives_the_trip_through_its_word() {
        for o in [
            Owner::None,
            Owner::Anonymous,
            Owner::Thread(0),
            Owner::Thread(41),
        ] {
            assert_eq!(Owner::of(o.word()), o);
        }
    }

    #[test]
    fn a_monitor_has_one_owner_at_a_time() {
        let m = Monitor::new(Owner::None);
        assert!(m.try_take(3));
        assert!(!m.try_take(4));
        m.release();
        assert!(m.try_take(4));
        assert_eq!(m.owner(), Owner::Thread(4));
    }
}
