//! The garbage collector: generational since chapter 14, with the world
//! stopped.
//!
//! An object is alive if a chain of references leads to it from a
//! **root**: a slot of a frame that holds a reference, a static field, a
//! Class object, an interned String, a JNI handle, or a reference the VM
//! keeps for itself. Most objects die young, so the heap has two
//! generations (heap.rs). A **young collection** copies the live objects
//! of eden and the survivor space to the other survivor space, or to the
//! old generation once they are old enough, and leaves forwarding
//! addresses behind; then eden is empty again. It costs what survives,
//! not what died. It finds the young objects that old ones refer to
//! through the card table: every reference store dirties the card of the
//! object stored into (`Heap::put_ref`), and only old objects on dirty
//! cards are scanned. A **full collection** is chapter 13's mark and
//! sweep of the old generation, which also marks the young objects and
//! then moves every live one to the old generation.
//!
//! Moving objects means that every root must be precise and updatable:
//! the collector rewrites each one with the object's new address. The
//! slots of a frame are typed by the verifier's maps (chapter 13), and a
//! frame without a map is a bug, not a reason to guess. The VM's own
//! tables are listed in `Roots::each` and rewritten in place.
//!
//! References (java.lang.ref) get their own treatment: the collector
//! does not follow a Weak-, Soft- or PhantomReference's `referent`. It
//! notes the reference, and once it knows what is alive, it clears the
//! references whose referents are not and puts them on the VM's
//! pending list, where the JDK's Reference Handler picks them up.
//!
//! The collector runs only at **GC points**, places where the VM knows
//! which slots are live and no Rust code holds a reference of its own
//! across the collection: an allocating instruction, a call of a native
//! method, System.gc(); and only in Java code that Rust did not call in
//! the middle of its own work (an initializer, a bootstrap method, a JNI
//! callback), since Rust's local variables are no root the collector can
//! see, let alone update. Elsewhere an allocation that does not fit in
//! eden goes to the old generation.
use crate::abort::Abort;
use crate::class::{ClassId, Entry, Method, MethodRef};
use crate::heap::{AGE_MASK, AGE_SHIFT, FREE, Heap, MARKED, Ref, STATICS};
use crate::interp::Thread;
use crate::object::{self, Kind};
use crate::runtime::{Shared, Vm, out_of_memory};
use crate::sync::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::{MutexGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

/// The heap -Xms gives when the command line does not.
pub const DEFAULT_INITIAL: usize = 8 << 20;

/// Which slots of a frame hold references at one instruction: its locals
/// and its operand stack, from the bottom.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Slots {
    pub locals: Vec<bool>,
    pub stack: Vec<bool>,
}

/// A method's reference maps, by pc; None for a method the verifier
/// could not type.
pub(crate) type RefMaps = Option<Arc<HashMap<usize, Slots>>>;

/// The four kinds of java.lang.ref.Reference (HotSpot's ReferenceType).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefKind {
    Soft,
    Weak,
    Final,
    Phantom,
}

/// What the collector knows about each class, by class id.
pub(crate) type Layouts = Vec<Option<Arc<Layout>>>;

/// What the collector needs to know about a class's instances.
pub(crate) struct Layout {
    /// Where they keep references (a Reference's referent left out).
    offsets: Box<[usize]>,
    /// For a Reference: its kind and where its referent and discovered
    /// fields are.
    reference: Option<(RefKind, usize, usize)>,
}

/// The collector's settings, fixed before the program starts.
#[derive(Default, Clone, Copy)]
pub(crate) struct Config {
    /// `-Xgc:stress`: collect at every GC point, and fill what was left
    /// behind with 0xff so that a reference the collector missed is
    /// caught.
    pub stress: bool,
    /// `-Xgc:verify`: check every reference in the heap, and that every
    /// old object with a young reference is on a dirty card, around each
    /// collection.
    pub verify: bool,
    /// -Xms: the capacity the heap never shrinks below.
    pub initial: usize,
}

/// The collector's state and what `-Xtrace:gc` reports.
#[derive(Default)]
pub(crate) struct Gc {
    pub count: u32,
    pub young: u32,
    pub full: u32,
    pub pauses: Vec<Duration>,
    /// What the collector knows about each class, by class id.
    pub layouts: Layouts,
    /// HotSpot's tenuring threshold: objects that survived this many
    /// young collections are copied to the old generation. It starts at
    /// InitialTenuringThreshold (7) and adapts (AgeTable).
    pub tenuring: u32,
    /// Bytes promoted to the old generation, in all.
    pub promoted: u64,
    /// Dirty cards young collections scanned, in all.
    pub cards: u64,
    /// The pending-Reference list (Universe::_reference_pending_list):
    /// cleared references linked through their `discovered` field.
    pub pending: Ref,
    /// References cleared, by kind: soft, weak, phantom.
    pub cleared: [u64; 3],
    /// SoftReference's LRU policy: how many milliseconds a softly
    /// reachable object may go unused, one second per free megabyte at
    /// the last collection (SoftRefLRUPolicyMSPerMB).
    pub soft_interval: i64,
}

/// HotSpot's MinHeapFreeRatio and MaxHeapFreeRatio (globals.hpp:1422):
/// after a full collection at least 40% and at most 70% of the old
/// generation is free.
const MIN_FREE: usize = 40;
const MAX_FREE: usize = 70;
/// markWord::max_age: the age field has four bits.
const MAX_AGE: u32 = 15;
/// HotSpot's InitialTenuringThreshold and TargetSurvivorRatio.
const INITIAL_TENURING: u32 = 7;
const TARGET_SURVIVOR: usize = 50;

/// Why a collection runs, in HotSpot's words (gcCause.cpp).
pub(crate) const ALLOCATION: &str = "Allocation Failure";
pub(crate) const SYSTEM_GC: &str = "System.gc()";

const REFERENCE: &str = "java/lang/ref/Reference";

/// How big a thread's TLAB is: HotSpot sizes them by allocation rate;
/// cortado takes a fixed 32 KB, or what eden has left.
const TLAB: usize = 32 << 10;

impl Vm {
    /// Allocates `bytes`: in this thread's TLAB, a piece of eden (chapter
    /// 15), or in the old generation if it is large or eden is full,
    /// growing it toward -Xmx; an OutOfMemoryError if even that fails.
    /// Never collects: only a GC point may (gc_wanted).
    pub(crate) fn allocate(&mut self, bytes: usize) -> Result<Ref, Abort> {
        let n = bytes.next_multiple_of(8).max(8);
        if !self.is_large(n) {
            let (top, end) = self.tlab;
            if end - top >= n {
                self.tlab.0 = top + n;
                self.heap.counted();
                return Ok(top as Ref);
            }
            // A new TLAB; what is left of the old one becomes a gap the
            // heap walk can step over.
            if let Some((s, e)) = self.heap.tlab(n, TLAB) {
                self.heap.fill_gap(top, end);
                self.tlab = (s + n, e);
                self.heap.counted();
                return Ok(s as Ref);
            }
        }
        self.allocate_old(n)
    }

    /// `bytes` in the old generation, which never moves them.
    pub(crate) fn allocate_old(&mut self, bytes: usize) -> Result<Ref, Abort> {
        if let Some(r) = self.heap.alloc(bytes) {
            return Ok(r);
        }
        if self.heap.grow(bytes)
            && let Some(r) = self.heap.alloc(bytes)
        {
            return Ok(r);
        }
        Err(out_of_memory())
    }

    /// An object too big for eden goes straight to the old generation:
    /// half of eden or more (a heap with no young generation puts
    /// everything there).
    fn is_large(&self, bytes: usize) -> bool {
        bytes >= self.heap.eden.capacity() / 2
    }

    /// Whether the GC point that is about to allocate `bytes` should
    /// collect first: when neither this thread's TLAB nor eden can take
    /// them, or, for a large object, when the old generation cannot
    /// without growing.
    pub(crate) fn gc_wanted(&mut self, bytes: usize) -> bool {
        if !self.gc_allowed() {
            return false;
        }
        if std::mem::take(&mut self.gc_skip) {
            return false;
        }
        if self.gc_config.stress {
            return true;
        }
        if self.is_large(bytes) {
            return self.heap.room() < bytes && !self.heap.has_free(bytes);
        }
        self.tlab.1 - self.tlab.0 < bytes && self.heap.eden.room() < bytes
    }

    /// Whether a collection may run here at all: not during the boot,
    /// not in Java code that Rust called, not while C holds a pointer
    /// into the heap (GetPrimitiveArrayCritical: HotSpot's GCLocker).
    pub(crate) fn gc_allowed(&self) -> bool {
        self.gc_enabled.load(Ordering::Acquire)
            && self.nesting <= 1
            && self.critical == 0
    }

    /// A collection at a GC point of thread `t`, which is about to
    /// allocate `bytes`. `extra` are slots Rust holds for the GC point (a
    /// native's arguments, copied out of the frame); those that `refs`
    /// marks hold references and are roots, updated like the frames.
    /// System.gc() is a full collection; an allocation failure a young
    /// one, unless the old generation could not take everything that
    /// might survive it, and a full one, then one that clears soft
    /// references, if the allocation still would not fit (HotSpot's
    /// GenCollectedHeap::satisfy_failed_allocation). First every other
    /// thread stops at a safepoint (chapter 15); if one cannot, because
    /// it is blocked inside Java code that Rust called, the collection
    /// waits for a better moment and the allocation goes to the old
    /// generation.
    #[inline(never)]
    pub(crate) fn collect(
        &mut self,
        t: &mut Thread,
        extra: &mut [u64],
        refs: &[bool],
        cause: &str,
        bytes: usize,
    ) {
        let Some(mut world) = self.stop_the_world(t) else {
            self.gc_skip = true;
            return;
        };
        let mut x = Extra { slots: extra, refs };
        {
            let mut threads = Threads::new(self, t, &mut world);
            let stress = threads.me.gc_config.stress;
            let shared = threads.me.shared.clone();
            if cause == SYSTEM_GC {
                full(&shared, &mut threads, &mut x, cause, false);
            } else {
                let count = shared.gc.lock().expect("gc").count;
                let stressed_full = stress && count % 8 == 7;
                if young_is_safe(&shared.heap) && !stressed_full {
                    young(&shared, &mut threads, &mut x, cause);
                } else {
                    full(&shared, &mut threads, &mut x, cause, false);
                }
                if !would_fit(&shared.heap, bytes) {
                    full(&shared, &mut threads, &mut x, cause, false);
                    if !would_fit(&shared.heap, bytes) {
                        full(&shared, &mut threads, &mut x, cause, true);
                    }
                }
            }
        }
        self.resume_the_world(world);
        self.gc_skip = true;
    }

    /// The GC point before a native call: the arguments, copied out of
    /// the frame, are roots the collector rewrites; the descriptor says
    /// which hold references. Out of the interpreter's loop, which it
    /// would only make bigger.
    #[cold]
    #[inline(never)]
    pub(crate) fn native_gc_point(
        &mut self,
        t: &mut Thread,
        m: &Method,
        args: &mut [u64],
    ) {
        t.extra = args.to_vec();
        t.extra_refs = arg_refs(m);
        self.collect(t, &mut [], &[], ALLOCATION, 0);
        args.copy_from_slice(&t.extra);
        t.extra.clear();
    }

    /// The reference maps of method `m`, computed by the verifier the
    /// first time a collection finds the method on a stack.
    pub(crate) fn ref_maps(&mut self, m: &MethodRef) -> RefMaps {
        if let Some(r) = m.ref_maps.get() {
            return r.clone();
        }
        let maps = self.compute_ref_maps(m).map(Arc::new);
        let _ = m.ref_maps.set(maps.clone());
        maps
    }

    /// The stack slots of thread `t` that hold references, by the maps
    /// of each frame's method at its pc. A frame's operand stack ends
    /// where the next frame's locals begin (the slots it passed as
    /// arguments are the callee's now), the innermost one at its saved
    /// stack pointer. A collector that moves objects cannot guess: a
    /// frame without a map is a bug in cortado.
    pub(crate) fn frame_ref_slots(&mut self, t: &Thread) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, f) in t.frames.iter().enumerate() {
            let m = &f.method;
            if m.code.is_empty() {
                continue; // a native's frame, kept for a stack trace
            }
            // Chapter 17: an optimized frame stopped at a call or a
            // safepoint has its references where the site's oop map says.
            if f.pc & crate::opt::OPT_TAG != 0 {
                self.opt_ref_slots(f, &mut out, t);
                continue;
            }
            let end = t.frames.get(i + 1).map_or(f.sp, |n| n.lp);
            let maps = self.ref_maps(m);
            let Some(slots) = maps.as_ref().and_then(|x| x.get(&f.pc)) else {
                panic!(
                    "cortado: no reference map for {} at pc {}",
                    m.full_name(),
                    f.pc
                );
            };
            let base = f.lp + m.max_locals;
            let locals =
                slots.locals.iter().enumerate().map(|(j, &r)| (f.lp + j, r));
            let stack =
                slots.stack.iter().enumerate().map(|(j, &r)| (base + j, r));
            for (at, is_ref) in locals.chain(stack) {
                if is_ref && at < end && t.stack[at] != 0 {
                    out.push(at);
                }
            }
        }
        out
    }

    /// The references this thread's view of the VM keeps for itself: its
    /// java.lang.Thread, its scoped value cache, its JNI local handles
    /// and pending exception, and the objects it holds thin locks on.
    fn own_roots(&mut self, f: &mut dyn FnMut(&mut Ref)) {
        let mut each = |r: &mut Ref| {
            if *r != 0 {
                f(r);
            }
        };
        each(&mut self.thread_object);
        each(&mut self.scoped_cache);
        self.jni.each_root(&mut each);
        self.lock_stack.iter_mut().for_each(&mut each);
    }

    /// `-Xtrace:gc`'s summary when the program ends.
    pub fn gc_report(&self) -> String {
        let g = self.gc.lock().expect("gc");
        let total: Duration = g.pauses.iter().sum();
        let max = g.pauses.iter().max().copied().unwrap_or_default();
        let [s, w, p] = g.cleared;
        format!(
            "[gc] {} collections ({} young, {} full), {:.3}ms in all, \
             longest {:.3}ms; heap {}K of {}K used, -Xmx {}K; {}K \
             promoted; {} dirty cards scanned; references cleared: {s} \
             soft, {w} weak, {p} phantom",
            g.count,
            g.young,
            g.full,
            total.as_secs_f64() * 1000.0,
            max.as_secs_f64() * 1000.0,
            self.heap.used() >> 10,
            self.heap.capacity() >> 10,
            self.heap.size() >> 10,
            g.promoted >> 10,
            g.cards,
        )
    }
}

/// Every thread of the VM during a collection: the one that collects
/// (`me`, on `t`) and the others, stopped at safepoints.
struct Threads<'a> {
    me: &'a mut Vm,
    t: &'a mut Thread,
    others: &'a mut [crate::safepoint::Stopped<'static>],
}

impl<'a> Threads<'a> {
    fn new(
        me: &'a mut Vm,
        t: &'a mut Thread,
        others: &'a mut World,
    ) -> Threads<'a> {
        Threads {
            me,
            t,
            others: &mut others.threads,
        }
    }

    /// Each thread's reference slots: for this collection, computed
    /// first, with the verifier's maps.
    fn slots(&mut self) -> Vec<Vec<usize>> {
        let mut out = vec![self.me.frame_ref_slots(self.t)];
        for o in self.others.iter() {
            out.push(self.me.frame_ref_slots(o.t));
        }
        out
    }

    /// Calls `f` with every root that belongs to a thread: the slots of
    /// its frames (`slots`, from `Threads::slots`) and its own roots.
    fn each(&mut self, slots: &[Vec<usize>], f: &mut dyn FnMut(&mut Ref)) {
        let mut stack = |t: &mut Thread, s: &[usize]| {
            for &i in s {
                let mut r = t.stack[i] as Ref;
                f(&mut r);
                t.stack[i] = u64::from(r);
            }
        };
        stack(self.t, &slots[0]);
        for (o, s) in self.others.iter_mut().zip(&slots[1..]) {
            stack(o.t, s);
        }
        // What Rust holds at a GC point: a native's arguments.
        let mut extra = |t: &mut Thread| {
            for (v, &is_ref) in t.extra.iter_mut().zip(&t.extra_refs) {
                if is_ref && *v != 0 {
                    let mut r = *v as Ref;
                    f(&mut r);
                    *v = u64::from(r);
                }
            }
        };
        extra(self.t);
        for o in self.others.iter_mut() {
            extra(o.t);
        }
        // The objects synchronized methods locked (chapter 15).
        let mut monitors = |t: &mut Thread| {
            for fr in t.frames.iter_mut().filter(|fr| fr.monitor != 0) {
                f(&mut fr.monitor);
            }
        };
        monitors(self.t);
        for o in self.others.iter_mut() {
            monitors(o.t);
        }
        self.me.own_roots(f);
        for o in self.others.iter_mut() {
            o.vm.own_roots(f);
        }
    }

    /// Every thread's TLAB is given back: what is left of it becomes a
    /// gap in eden (the collector is about to walk or empty eden).
    fn retire_tlabs(&mut self) {
        let heap = &self.me.shared.heap;
        let (s, e) = std::mem::take(&mut self.me.tlab);
        heap.fill_gap(s, e);
        for o in self.others.iter_mut() {
            let (s, e) = std::mem::take(&mut o.vm.tlab);
            heap.fill_gap(s, e);
        }
    }
}

pub(crate) use crate::safepoint::World;

/// HotSpot's promotion guarantee (collection_attempt_is_safe): a young
/// collection runs only if the old generation could take everything in
/// the young one. Like HotSpot, cortado counts only contiguous space,
/// above `top`: free chunks may be too small for the objects that need
/// them, and the old generation is never compacted.
fn young_is_safe(h: &Heap) -> bool {
    h.old_contiguous() >= h.eden.used() + h.from().used()
}

/// Whether an allocation of `bytes` would succeed now.
fn would_fit(h: &Heap, bytes: usize) -> bool {
    let large = bytes >= h.eden.capacity() / 2;
    let old = h.has_free(bytes) || h.size() - h.old_top() >= bytes;
    old || (!large && h.eden.room() >= bytes)
}

/// A young collection (HotSpot's DefNewGeneration::collect).
fn young(sh: &Shared, threads: &mut Threads, x: &mut Extra, cause: &str) {
    let start = Instant::now();
    threads.retire_tlabs();
    let before = sh.heap.used();
    if sh.gc_config.verify {
        verify_heap(sh, "before a young collection", true);
    }
    let slots = threads.slots();
    let soft = soft_policy(sh, false);
    let mut g = sh.gc.lock().expect("gc");
    let g = &mut *g;
    let tenuring = match g.tenuring {
        0 => INITIAL_TENURING,
        n => n,
    };
    let mut c = Copier::new(&sh.heap, &sh.classes, &mut g.layouts, tenuring);
    c.soft = soft;
    // The roots: every thread's frames and own references, the
    // native's arguments, statics, the VM's tables; then the old
    // objects on dirty cards; then everything they reach.
    threads.each(&slots, &mut |r| *r = c.evacuate(*r));
    x.each(|r| *r = c.evacuate(*r));
    c.statics();
    let mut roots = Roots::lock(sh, &mut g.pending);
    roots.each(&mut |r| *r = c.evacuate(*r));
    let cards = c.cards();
    c.drain();
    // References: alive if their referent was copied.
    let young = |h: &Heap, v: Ref| {
        if h.is_young(v) {
            h.forwardee(v)
        } else {
            Some(v)
        }
    };
    let (head, cleared) = process(c.heap, &c.discovered, young, *roots.pending);
    *roots.pending = head;
    roots.globals.update_weak(|r| young(c.heap, r).unwrap_or(0));
    drop(roots);
    rekey_monitors(sh, young);
    c.heap.flip(sh.gc_config.stress);
    let (promoted, ages) = (c.promoted_bytes, c.ages);
    let survivor = sh.heap.from().capacity();
    g.promoted += promoted as u64;
    g.tenuring = tenuring_threshold(&ages, survivor);
    add(&mut g.cleared, cleared);
    g.young += 1;
    g.cards += cards as u64;
    let pending = g.pending;
    drop(c);
    if sh.gc_config.verify {
        verify_heap(sh, "after a young collection", false);
    }
    log_gc(sh, g, "Young", cause, before, start);
    if pending != 0 {
        sh.threads.reference_pending();
    }
}

/// A full collection: mark everything reachable, young and old; clear
/// the references whose referents were not reached; sweep the old
/// generation; then move every live young object to it, with a young
/// collection that promotes all. `clear_soft` clears every softly
/// reachable referent, the last thing HotSpot tries before an
/// OutOfMemoryError.
fn full(
    sh: &Shared,
    threads: &mut Threads,
    x: &mut Extra,
    cause: &str,
    clear_soft: bool,
) {
    let start = Instant::now();
    threads.retire_tlabs();
    let before = sh.heap.used();
    if sh.gc_config.verify {
        verify_heap(sh, "before a full collection", false);
    }
    let slots = threads.slots();
    let soft = soft_policy(sh, clear_soft);
    sh.heap.clean_cards();
    let mut g = sh.gc.lock().expect("gc");
    let g = &mut *g;
    let mut m = Marker {
        heap: &sh.heap,
        classes: &sh.classes,
        layouts: &mut g.layouts,
        work: Vec::new(),
        discovered: Vec::new(),
        live_young: 0,
        largest_young: 0,
        soft,
    };
    threads.each(&slots, &mut |r| m.mark(*r));
    x.each(|r| m.mark(*r));
    m.statics();
    let mut roots = Roots::lock(sh, &mut g.pending);
    roots.each(&mut |r| m.mark(*r));
    m.drain();
    let (live_young, largest) = (m.live_young, m.largest_young);
    let (head, cleared) =
        process(m.heap, &m.discovered, marked, *roots.pending);
    *roots.pending = head;
    roots
        .globals
        .update_weak(|r| marked(m.heap, r).unwrap_or(0));
    drop(roots);
    rekey_monitors(sh, marked);
    add(&mut g.cleared, cleared);
    let size_of = |h: &Heap, r: Ref| object_size(&sh.classes, h, r);
    sh.heap.sweep(&size_of, sh.gc_config.stress);
    // Every live young object goes to the old generation, if it can
    // take them; else they stay, and the allocation that wanted the
    // room fails. The free chunks count: once a live object sits near
    // -Xmx, the room above `top` alone may never be enough, eden stays
    // full, and every allocation runs another full collection.
    if live_young <= sh.heap.old_contiguous()
        || live_young <= sh.heap.promotable(largest)
    {
        g.promoted += promote_all(sh, g, threads, x) as u64;
    } else {
        unmark_young(sh);
    }
    resize(sh);
    g.full += 1;
    let pending = g.pending;
    if sh.gc_config.verify {
        verify_heap(sh, "after a full collection", false);
    }
    log_gc(sh, g, "Full", cause, before, start);
    if pending != 0 {
        sh.threads.reference_pending();
    }
}

/// The second half of a full collection: a young collection in which
/// every live object is promoted. References were decided by the
/// marking, so referents are ordinary fields here. Returns the bytes
/// promoted.
fn promote_all(
    sh: &Shared,
    g: &mut Gc,
    threads: &mut Threads,
    x: &mut Extra,
) -> usize {
    let slots = threads.slots();
    let mut c = Copier::new(&sh.heap, &sh.classes, &mut g.layouts, 0);
    c.discover = false;
    threads.each(&slots, &mut |r| *r = c.evacuate(*r));
    x.each(|r| *r = c.evacuate(*r));
    c.statics();
    let mut roots = Roots::lock(sh, &mut g.pending);
    roots.each(&mut |r| *r = c.evacuate(*r));
    c.cards();
    c.drain();
    let young = |h: &Heap, v: Ref| {
        if h.is_young(v) {
            h.forwardee(v)
        } else {
            Some(v)
        }
    };
    roots.globals.update_weak(|r| young(c.heap, r).unwrap_or(0));
    drop(roots);
    rekey_monitors(sh, young);
    c.heap.flip(sh.gc_config.stress);
    c.promoted_bytes
}

/// The inflated monitors follow their objects (chapter 15); the
/// monitors of objects that died go. `alive` gives an object's new
/// address, None if it died.
fn rekey_monitors(sh: &Shared, alive: impl Fn(&Heap, Ref) -> Option<Ref>) {
    let mut table = sh.monitors.table.write().expect("monitors");
    let old = std::mem::take(&mut *table);
    for (o, m) in old {
        if let Some(n) = alive(&sh.heap, o) {
            table.insert(n, m);
        }
    }
}

/// A full collection that could not empty the young generation leaves
/// its marks; they go, so that the next one starts clean.
fn unmark_young(sh: &Shared) {
    let size_of = |h: &Heap, r: Ref| object_size(&sh.classes, h, r);
    let mut live = Vec::new();
    sh.heap.walk_young(&size_of, |r, class, _| {
        if class != FREE {
            live.push(r)
        }
    });
    for r in live {
        let m = sh.heap.get::<u32>(r, object::MARK);
        sh.heap.put::<u32>(r, object::MARK, m & !MARKED);
    }
}

/// The SoftReference policy for this collection, and SoftReference's
/// clock, which the JDK compares with each reference's timestamp
/// (HotSpot's LRUMaxHeapPolicy and update_soft_ref_master_clock).
fn soft_policy(sh: &Shared, clear_all: bool) -> SoftPolicy {
    let now = now_ms();
    let soft = "java/lang/ref/SoftReference";
    let key = (crate::Loader::Boot, soft.to_string());
    let Some(id) = sh.by_name.lock().expect("classes").get(&key).copied()
    else {
        return SoftPolicy::default();
    };
    let c = &sh.classes[id];
    let block = c.statics.get();
    let field = |name: &str| {
        let mut k = Some(id);
        while let Some(i) = k {
            let class = &sh.classes[i];
            if let Some(f) = class.fields.iter().find(|f| f.name == name) {
                return Some(f.offset);
            }
            k = class.super_class;
        }
        None
    };
    let (Some(clock), Some(ts)) = (field("clock"), field("timestamp")) else {
        return SoftPolicy::default();
    };
    if block != 0 {
        sh.heap.put::<i64>(block, clock, now);
    }
    let free_mb = (sh.heap.size() - sh.heap.used()) >> 20;
    let interval = free_mb as i64 * 1000;
    sh.gc.lock().expect("gc").soft_interval = interval;
    SoftPolicy {
        clear_all,
        now,
        interval,
        timestamp: ts,
    }
}

/// After a full collection: grow the old generation if less than 40%
/// of it is free, shrink it if more than 70% is, never below its share
/// of -Xms or above -Xmx.
fn resize(sh: &Shared) {
    let h = &sh.heap;
    let live = h.old_used();
    let cap = h.old_capacity();
    let low = live * 100 / (100 - MIN_FREE);
    let high = live * 100 / (100 - MAX_FREE);
    let least = sh.gc_config.initial.saturating_sub(h.old_start());
    if cap < low {
        h.set_old_capacity(low);
    } else if cap > high {
        h.set_old_capacity(high.max(least));
    }
}

/// `-Xtrace:gc`'s line, HotSpot's -Xlog:gc line: heap used before and
/// after and its capacity, in megabytes rounded down as gcTraceTime.cpp
/// rounds them, and the pause.
fn log_gc(
    sh: &Shared,
    g: &mut Gc,
    kind: &str,
    cause: &str,
    before: usize,
    s: Instant,
) {
    let pause = s.elapsed();
    g.pauses.push(pause);
    if sh.trace.gc {
        const M: usize = 1 << 20;
        eprintln!(
            "[gc] GC({}) Pause {kind} ({cause}) {}M->{}M({}M) {:.3}ms",
            g.count,
            before / M,
            sh.heap.used() / M,
            sh.heap.capacity() / M,
            pause.as_secs_f64() * 1000.0
        );
    }
    g.count += 1;
}

/// `-Xgc:verify`: every reference in every object points to an object
/// (or a block of statics), and, before a young collection, every old
/// object with a reference into the young generation is on a dirty card.
/// A failure is a bug in cortado: a missing write barrier, a root the
/// collector did not update.
fn verify_heap(sh: &Shared, when: &str, cards: bool) {
    let classes = &sh.classes;
    let size_of = |h: &Heap, r: Ref| object_size(classes, h, r);
    let h = &sh.heap;
    let mut young = std::collections::HashSet::new();
    h.walk_young(&size_of, |r, class, _| {
        if class != FREE {
            young.insert(r);
        }
    });
    let valid = |v: Ref| -> bool {
        if v == 0 {
            return true;
        }
        if h.is_young(v) {
            return young.contains(&v);
        }
        if h.is_old_start(v) {
            return h.get::<u32>(v, object::CLASS) != FREE;
        }
        // Unsafe's base of a class's static fields (chapter 11).
        v >= 8
            && h.is_old_start(v - 8)
            && h.get::<u32>(v - 8, object::CLASS) == STATICS
    };
    let check = |r: Ref, old: bool| {
        let c = h.get::<u32>(r, object::CLASS) as usize;
        assert!(
            c < classes.len(),
            "verify ({when}): object {r} has class word {c:#x}"
        );
        for off in ref_fields(classes, h, r) {
            let v = h.get::<u32>(r, off);
            assert!(
                valid(v),
                "verify ({when}): {}@{r} +{off} holds {v}, no object",
                classes[c].name
            );
            if cards && old && v != 0 && h.is_young(v) {
                assert!(
                    h.is_dirty(r),
                    "verify ({when}): old {}@{r} +{off} holds young \
                     {v} on a clean card",
                    classes[c].name
                );
            }
        }
    };
    h.walk_young(&size_of, |r, class, _| {
        if class != FREE {
            check(r, false);
        }
    });
    h.walk(&size_of, |r, class, _| {
        if class != FREE && class != STATICS {
            check(r, true);
        }
    });
}

/// Slots Rust holds for a GC point, and which of them are references.
struct Extra<'a> {
    slots: &'a mut [u64],
    refs: &'a [bool],
}

impl Extra<'_> {
    fn each(&mut self, mut f: impl FnMut(&mut Ref)) {
        for (s, &is_ref) in self.slots.iter_mut().zip(self.refs) {
            if is_ref && *s != 0 {
                let mut r = *s as Ref;
                f(&mut r);
                *s = u64::from(r);
            }
        }
    }
}

/// The argument slots of a call of `m` that hold references (`this`
/// first, if it has one), for a GC point at a native call.
pub(crate) fn arg_refs(m: &Method) -> Vec<bool> {
    let mut v = Vec::new();
    if !m.is_static() {
        v.push(true);
    }
    // Chapter 19: a `)` can be part of a class name.
    let params =
        classfile::descriptor::split(&m.descriptor).map_or("", |(p, _)| p);
    let mut chars = params.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            'J' | 'D' => v.extend([false, false]),
            'L' => {
                for c in chars.by_ref() {
                    if c == ';' {
                        break;
                    }
                }
                v.push(true);
            }
            '[' => {
                while chars.peek() == Some(&'[') {
                    chars.next();
                }
                if chars.next() == Some('L') {
                    for c in chars.by_ref() {
                        if c == ';' {
                            break;
                        }
                    }
                }
                v.push(true);
            }
            _ => v.push(false),
        }
    }
    v
}

/// Every place outside the heap and the threads where the VM keeps a
/// reference, locked for the collection.
struct Roots<'a> {
    classes: &'a crate::class::ClassTable,
    primitives: MutexGuard<'a, Vec<(char, Ref)>>,
    interned: MutexGuard<'a, HashMap<Box<[u16]>, Ref>>,
    resolved_names: MutexGuard<'a, HashMap<i64, Ref>>,
    call_sites:
        RwLockWriteGuard<'a, HashMap<(usize, usize), crate::invoke::Linked>>,
    out_of_memory: &'a Cell<Ref>,
    /// The pending-Reference list's head.
    pending: &'a mut Ref,
    modules: MutexGuard<'a, crate::module::Modules>,
    globals: MutexGuard<'a, crate::jni::Globals>,
    threads: MutexGuard<'a, Vec<Option<Arc<crate::thread::ThreadEntry>>>>,
    program_loaders: MutexGuard<'a, Vec<Ref>>,
    protection_domains: MutexGuard<'a, HashMap<ClassId, Ref>>,
}

impl<'a> Roots<'a> {
    fn lock(sh: &'a Shared, pending: &'a mut Ref) -> Roots<'a> {
        Roots {
            classes: &sh.classes,
            primitives: sh.primitives.lock().expect("primitives"),
            interned: sh.interned.lock().expect("interned"),
            resolved_names: sh.resolved_names.lock().expect("names"),
            call_sites: sh.call_sites.write().expect("call sites"),
            out_of_memory: &sh.out_of_memory,
            pending,
            modules: sh.modules.lock().expect("modules"),
            globals: sh.globals.lock().expect("JNI globals"),
            threads: sh.threads.table.lock().expect("threads"),
            program_loaders: sh.program_loaders.lock().expect("loaders"),
            protection_domains: sh.protection_domains.lock().expect("pds"),
        }
    }

    /// Calls `f` with each root, which it may rewrite: every class's
    /// Class object, the error its initialization left and the
    /// references its constant pool cache holds (String literals, method
    /// types, call site appendices); the primitive types' Class objects;
    /// the interned Strings; ResolvedMethodNames; linked call sites; the
    /// preallocated OutOfMemoryError and the pending-Reference list; the
    /// module graph's objects; JNI's strong global handles; and (chapter
    /// 20) the program's class loaders and the ProtectionDomains.
    fn each(&mut self, f: &mut dyn FnMut(&mut Ref)) {
        let mut each = |r: &mut Ref| {
            if *r != 0 {
                f(r);
            }
        };
        let mut cell = |c: &Cell<Ref>| {
            let mut v = c.get();
            each(&mut v);
            c.set(v);
        };
        for c in self.classes.iter() {
            cell(&c.mirror);
            cell(&c.init_error);
            for e in c.cache.iter().filter_map(|e| e.get()) {
                match e {
                    Entry::Ref(r) => cell(r),
                    Entry::Linked(l) => cell(&l.appendix),
                    _ => {}
                }
            }
        }
        for l in self.call_sites.values() {
            cell(&l.appendix);
        }
        cell(self.out_of_memory);
        self.primitives.iter_mut().for_each(|p| each(&mut p.1));
        self.interned.values_mut().for_each(&mut each);
        self.resolved_names.values_mut().for_each(&mut each);
        each(self.pending);
        self.modules.each_ref(&mut each);
        self.globals.each_root(&mut each);
        for e in self.threads.iter().flatten() {
            let mut v = e.object.get();
            each(&mut v);
            e.object.set(v);
        }
        self.program_loaders.iter_mut().for_each(&mut each);
        self.protection_domains.values_mut().for_each(&mut each);
    }
}

/// How this collection treats SoftReferences.
#[derive(Default, Clone, Copy)]
struct SoftPolicy {
    clear_all: bool,
    now: i64,
    interval: i64,
    /// SoftReference.timestamp's offset; 0 if the class is not loaded.
    timestamp: usize,
}

impl SoftPolicy {
    /// Whether soft reference `r`'s referent stays: it was used
    /// recently enough (LRUMaxHeapPolicy::should_clear_reference).
    fn keeps(&self, h: &Heap, r: Ref) -> bool {
        if self.clear_all {
            return false;
        }
        if self.timestamp == 0 {
            return true;
        }
        self.now - h.get::<i64>(r, self.timestamp) <= self.interval
    }
}

/// A Reference the collector noticed: where it is, its kind, and the
/// offsets of its referent and discovered fields.
type Found = (Ref, RefKind, usize, usize);

/// What the collector knows about class `c` (made the first time).
fn layout(
    classes: &crate::class::ClassTable,
    layouts: &mut Layouts,
    c: ClassId,
) -> Arc<Layout> {
    if let Some(Some(l)) = layouts.get(c) {
        return l.clone();
    }
    let mut offsets = Vec::new();
    let mut kind = None;
    let (mut referent, mut discovered) = (None, 0);
    let mut k = Some(c);
    while let Some(id) = k {
        let class = &classes[id];
        if kind.is_none() && class.loader == crate::Loader::Boot {
            kind = match class.name.as_str() {
                "java/lang/ref/SoftReference" => Some(RefKind::Soft),
                "java/lang/ref/WeakReference" => Some(RefKind::Weak),
                "java/lang/ref/FinalReference" => Some(RefKind::Final),
                "java/lang/ref/PhantomReference" => Some(RefKind::Phantom),
                _ => None,
            };
        }
        for f in class.fields.iter().filter(|f| !f.is_static()) {
            if f.kind != Kind::Ref {
                continue;
            }
            if class.name.as_str() == REFERENCE {
                if f.name == "referent" {
                    referent = Some(f.offset);
                    continue;
                }
                if f.name == "discovered" {
                    discovered = f.offset;
                }
            }
            offsets.push(f.offset);
        }
        k = class.super_class;
    }
    // A Reference's referent is a field like any other unless the class
    // is one of the four kinds (Reference itself is abstract).
    let reference = match (kind, referent) {
        (Some(kind), Some(off)) => Some((kind, off, discovered)),
        (None, Some(off)) => {
            offsets.push(off);
            None
        }
        _ => None,
    };
    let l = Arc::new(Layout {
        offsets: offsets.into(),
        reference,
    });
    if layouts.len() <= c {
        layouts.resize(c + 1, None);
    }
    layouts[c] = Some(l.clone());
    l
}

/// The offsets of every reference field of object `r` (a Reference's
/// referent included), for -Xgc:verify.
fn ref_fields(
    classes: &crate::class::ClassTable,
    h: &Heap,
    r: Ref,
) -> Vec<usize> {
    let c = h.get::<u32>(r, object::CLASS) as ClassId;
    let k = &classes[c];
    if let Some(a) = k.array {
        if a.elem != Kind::Ref {
            return Vec::new();
        }
        let n = h.get::<i32>(r, object::LENGTH) as usize;
        let base = object::array_base(Kind::Ref);
        return (0..n).map(|i| base + 4 * i).collect();
    }
    let mut v = Vec::new();
    let mut k = Some(c);
    while let Some(id) = k {
        let class = &classes[id];
        for f in class.fields.iter().filter(|f| !f.is_static()) {
            if f.kind == Kind::Ref {
                v.push(f.offset);
            }
        }
        k = class.super_class;
    }
    v
}

/// The young collection's state: Cheney's copying algorithm, with the
/// to-space as its queue and a list of the objects it promoted.
struct Copier<'a> {
    heap: &'a Heap,
    classes: &'a crate::class::ClassTable,
    layouts: &'a mut Layouts,
    tenuring: u32,
    /// Notice References (a full collection's second half does not).
    discover: bool,
    soft: SoftPolicy,
    /// Old objects copied in this collection, not scanned yet.
    promoted: Vec<Ref>,
    promoted_bytes: usize,
    /// References whose referents were young and not yet copied.
    discovered: Vec<Found>,
    /// Bytes copied to the survivor space, by new age (AgeTable).
    ages: [usize; 16],
}

impl<'a> Copier<'a> {
    fn new(
        heap: &'a Heap,
        classes: &'a crate::class::ClassTable,
        layouts: &'a mut Layouts,
        tenuring: u32,
    ) -> Copier<'a> {
        Copier {
            heap,
            classes,
            layouts,
            tenuring,
            discover: true,
            soft: SoftPolicy::default(),
            promoted: Vec::new(),
            promoted_bytes: 0,
            discovered: Vec::new(),
            ages: [0; 16],
        }
    }

    /// The new address of `r`: an old object (or null, or a block of
    /// statics) stays where it is; a young one is copied, once, to the
    /// survivor space if it is younger than the tenuring threshold and
    /// fits, else to the old generation, and leaves its forwarding
    /// address behind (DefNewGeneration::copy_to_survivor_space).
    fn evacuate(&mut self, r: Ref) -> Ref {
        // A place reached twice (a slot two roots share) already holds
        // the new address: an object in to-space has been copied.
        if r == 0 || !self.heap.is_young(r) || self.heap.in_to(r) {
            return r;
        }
        if let Some(to) = self.heap.forwardee(r) {
            return to;
        }
        let class = self.heap.get::<u32>(r, object::CLASS);
        assert!(
            (class as usize) < self.classes.len(),
            "young collection: {r} has class word {class:#x}, not an object"
        );
        let size = object_size(self.classes, self.heap, r);
        let mark = self.heap.get::<u32>(r, object::MARK) & !MARKED;
        let age = (mark & AGE_MASK) >> AGE_SHIFT;
        let survivor = if age < self.tenuring {
            self.heap.alloc_to(size)
        } else {
            None
        };
        if let Some(to) = survivor {
            let age = (age + 1).min(MAX_AGE);
            self.heap.forward(r, to, size);
            let m = (mark & !AGE_MASK) | (age << AGE_SHIFT);
            self.heap.put::<u32>(to, object::MARK, m);
            self.ages[age as usize] += size;
            return to;
        }
        let to = self.promote(size);
        self.heap.forward(r, to, size);
        self.heap.put::<u32>(to, object::MARK, mark);
        if !self.heap.is_young(to) {
            self.promoted.push(to);
            self.promoted_bytes += size;
        }
        to
    }

    /// Room in the old generation for a promoted object. The promotion
    /// guarantee (young_is_safe) means there is some; if fragmentation
    /// leaves no chunk that fits, the survivor space takes it.
    fn promote(&mut self, size: usize) -> Ref {
        let h = self.heap;
        let old = h.alloc_promoted(size).or_else(|| {
            if h.grow(size) {
                h.alloc_promoted(size)
            } else {
                None
            }
        });
        if let Some(r) = old {
            return r;
        }
        h.alloc_to(size)
            .unwrap_or_else(|| panic!("promotion failed: {size} bytes"))
    }

    /// The static fields of every class: roots, rewritten in place.
    /// Statics live in the old generation and are scanned at every
    /// collection, so stores into them need no card.
    fn statics(&mut self) {
        for c in self.classes.iter() {
            let block = c.statics.get();
            if block == 0 {
                continue;
            }
            for f in c.fields.iter().filter(|f| f.is_static()) {
                if f.kind == Kind::Ref {
                    let v = self.heap.get::<u32>(block, f.offset);
                    let n = self.evacuate(v);
                    if n != v {
                        self.heap.put::<u32>(block, f.offset, n);
                    }
                }
            }
        }
    }

    /// The old objects on dirty cards: each card is cleaned, its objects
    /// scanned, and dirtied again if one of them still refers to a young
    /// object (scan).
    fn cards(&mut self) -> usize {
        let cards = self.heap.take_dirty_cards();
        let n = cards.len();
        for card in cards {
            let blocks: Vec<Ref> = self.heap.blocks_in_card(card).collect();
            for b in blocks {
                let class = self.heap.get::<u32>(b, object::CLASS);
                if class != FREE && class != STATICS {
                    self.scan(b);
                }
            }
        }
        n
    }

    /// Copies what object `r` refers to and rewrites its fields. An old
    /// object that still refers to a young one keeps a dirty card.
    fn scan(&mut self, r: Ref) {
        let c = self.heap.get::<u32>(r, object::CLASS) as ClassId;
        let mut young = false;
        if let Some(a) = self.classes[c].array {
            if a.elem == Kind::Ref {
                let n = self.heap.get::<i32>(r, object::LENGTH) as usize;
                let base = object::array_base(Kind::Ref);
                for i in 0..n {
                    young |= self.field(r, base + 4 * i);
                }
            }
        } else {
            let l = layout(self.classes, self.layouts, c);
            for &off in l.offsets.iter() {
                young |= self.field(r, off);
            }
            if let Some((kind, off, disc)) = l.reference {
                self.referent(r, kind, off, disc);
                let v = self.heap.get::<u32>(r, off);
                young |= v != 0 && self.heap.is_young(v);
            }
        }
        if young && !self.heap.is_young(r) {
            self.heap.dirty(r);
        }
    }

    /// One reference field of `r`: its object copied, the field
    /// rewritten. Whether it now refers to a young object.
    #[inline]
    fn field(&mut self, r: Ref, off: usize) -> bool {
        let v = self.heap.get::<u32>(r, off);
        let n = self.evacuate(v);
        if n != v {
            self.heap.put::<u32>(r, off, n);
        }
        n != 0 && self.heap.is_young(n)
    }

    /// A Reference's referent: if it is young and not copied yet, the
    /// reference is noted, not followed (unless it is soft and the
    /// policy keeps it, or a FinalReference, which cortado treats as
    /// strong: it registers no finalizers).
    fn referent(&mut self, r: Ref, kind: RefKind, off: usize, disc: usize) {
        let v = self.heap.get::<u32>(r, off);
        if v == 0 || !self.heap.is_young(v) {
            return;
        }
        if let Some(to) = self.heap.forwardee(v) {
            self.heap.put::<u32>(r, off, to);
            return;
        }
        let strong = !self.discover
            || kind == RefKind::Final
            || (kind == RefKind::Soft && self.soft.keeps(self.heap, r));
        if strong {
            let n = self.evacuate(v);
            self.heap.put::<u32>(r, off, n);
        } else {
            self.discovered.push((r, kind, off, disc));
        }
    }

    /// Cheney's scan: the objects copied to the survivor space, in
    /// order, and the promoted ones, until nothing new is copied.
    fn drain(&mut self) {
        let mut scan = self.heap.to().start;
        loop {
            while scan < self.heap.to().top() {
                let r = scan as Ref;
                scan += object_size(self.classes, self.heap, r);
                self.scan(r);
            }
            match self.promoted.pop() {
                Some(r) => self.scan(r),
                None => break,
            }
        }
    }
}

/// After tracing: each noted Reference whose referent `alive` says
/// lives follows it to its new address; the others are cleared and put
/// on the pending list in front of `head`, linked through their
/// `discovered` field (a Reference noted twice is cleared once).
/// Returns the list's new head and how many of each kind were cleared.
fn process(
    heap: &Heap,
    found: &[Found],
    alive: impl Fn(&Heap, Ref) -> Option<Ref>,
    mut head: Ref,
) -> (Ref, [u64; 3]) {
    let mut cleared = [0; 3];
    // HotSpot's order: soft, weak and final references, then phantom
    // ones (ReferenceProcessor::process_discovered_references).
    let order = [
        RefKind::Soft,
        RefKind::Weak,
        RefKind::Final,
        RefKind::Phantom,
    ];
    let sorted = order
        .iter()
        .flat_map(|k| found.iter().filter(move |f| f.1 == *k));
    for &(r, kind, off, discovered) in sorted {
        let v = heap.get::<u32>(r, off);
        if v == 0 {
            continue;
        }
        if let Some(to) = alive(heap, v) {
            heap.put_ref(r, off, to);
            continue;
        }
        heap.put::<u32>(r, off, 0);
        heap.put_ref(r, discovered, head);
        head = r;
        cleared[match kind {
            RefKind::Soft => 0,
            RefKind::Weak | RefKind::Final => 1,
            RefKind::Phantom => 2,
        }] += 1;
    }
    (head, cleared)
}

fn add(to: &mut [u64; 3], n: [u64; 3]) {
    for (t, n) in to.iter_mut().zip(n) {
        *t += n;
    }
}

/// Whether the full collection's marking reached `v` (a block of
/// statics, never freed, counts as reached).
fn marked(h: &Heap, v: Ref) -> Option<Ref> {
    let not_object = !h.is_young(v) && !h.is_old_start(v);
    let ok = not_object || h.get::<u32>(v, object::MARK) & MARKED != 0;
    ok.then_some(v)
}

/// The full collection's state: chapter 13's marking, over both
/// generations.
struct Marker<'a> {
    heap: &'a Heap,
    classes: &'a crate::class::ClassTable,
    layouts: &'a mut Layouts,
    work: Vec<Ref>,
    discovered: Vec<Found>,
    /// Bytes of live young objects, which must fit in the old
    /// generation afterwards, and the size of the largest.
    live_young: usize,
    largest_young: usize,
    soft: SoftPolicy,
}

impl Marker<'_> {
    /// Marks `r` and queues it, if it is an object not marked yet. A
    /// reference into the old generation that is not where a block
    /// starts is the static block of a class, which Unsafe hands out as
    /// a "base" (chapter 11): statics are never freed or moved.
    fn mark(&mut self, r: Ref) {
        if r == 0 {
            return;
        }
        let young = self.heap.is_young(r);
        if !young && !self.heap.is_old_start(r) {
            return;
        }
        if self.heap.get::<u32>(r, object::CLASS) == STATICS {
            return;
        }
        if self.heap.mark(r) {
            if young {
                let size = object_size(self.classes, self.heap, r);
                self.live_young += size;
                self.largest_young = self.largest_young.max(size);
            }
            self.work.push(r);
        }
    }

    fn statics(&mut self) {
        for c in self.classes.iter() {
            let block = c.statics.get();
            if block == 0 {
                continue;
            }
            for f in c.fields.iter().filter(|f| f.is_static()) {
                if f.kind == Kind::Ref {
                    let v = self.heap.get::<u32>(block, f.offset);
                    self.mark(v);
                }
            }
        }
    }

    /// Marks everything reachable from the objects on the work list. An
    /// old object with a reference into the young generation gets a
    /// dirty card, for the young collection that ends this one.
    fn drain(&mut self) {
        while let Some(r) = self.work.pop() {
            let c = self.heap.get::<u32>(r, object::CLASS) as ClassId;
            let mut young = false;
            if let Some(a) = self.classes[c].array {
                if a.elem == Kind::Ref {
                    let n = self.heap.get::<i32>(r, object::LENGTH) as usize;
                    let base = object::array_base(Kind::Ref);
                    for i in 0..n {
                        let v = self.heap.get::<u32>(r, base + 4 * i);
                        young |= v != 0 && self.heap.is_young(v);
                        self.mark(v);
                    }
                }
            } else {
                let l = layout(self.classes, self.layouts, c);
                for &off in l.offsets.iter() {
                    let v = self.heap.get::<u32>(r, off);
                    young |= v != 0 && self.heap.is_young(v);
                    self.mark(v);
                }
                if let Some((kind, off, disc)) = l.reference {
                    let v = self.heap.get::<u32>(r, off);
                    young |= v != 0 && self.heap.is_young(v);
                    let strong = kind == RefKind::Final
                        || (kind == RefKind::Soft
                            && self.soft.keeps(self.heap, r));
                    if strong {
                        self.mark(v);
                    } else if v != 0 {
                        self.discovered.push((r, kind, off, disc));
                    }
                }
            }
            if young && !self.heap.is_young(r) {
                self.heap.dirty(r);
            }
        }
    }
}

/// The time in milliseconds, SoftReference's clock.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// HotSpot's AgeTable::compute_tenuring_threshold: the youngest age at
/// which the survivors of that age and younger fill more than half the
/// survivor space (TargetSurvivorRatio=50); objects that old are
/// promoted at the next collection.
fn tenuring_threshold(ages: &[usize; 16], survivor: usize) -> u32 {
    let desired = survivor * TARGET_SURVIVOR / 100;
    let mut total = 0;
    for (age, &bytes) in ages.iter().enumerate().skip(1) {
        total += bytes;
        if total > desired {
            return (age as u32).min(MAX_AGE);
        }
    }
    MAX_AGE
}

/// The size in the heap of the object at `r`: its class's instance size,
/// or an array's header and elements, rounded to 8 as `alloc` rounds.
pub(crate) fn object_size(
    classes: &crate::class::ClassTable,
    h: &Heap,
    r: Ref,
) -> usize {
    let c = h.get::<u32>(r, object::CLASS) as usize;
    let k = &classes[c];
    match k.array {
        Some(a) => {
            let n = h.get::<i32>(r, object::LENGTH) as usize;
            (object::array_base(a.elem) + n * a.elem.size()).next_multiple_of(8)
        }
        None => k.instance_size,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_threshold_is_where_half_the_survivor_space_fills() {
        let mut ages = [0; 16];
        ages[1] = 100;
        ages[2] = 200;
        ages[3] = 300;
        // 512 bytes of survivor space: half is 256, passed at age 2.
        assert_eq!(tenuring_threshold(&ages, 512), 2);
        assert_eq!(tenuring_threshold(&[0; 16], 512), MAX_AGE);
    }
}
