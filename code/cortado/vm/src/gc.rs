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
use crate::class::{Class, ClassId, Entry, Method};
use crate::heap::{AGE_MASK, AGE_SHIFT, FREE, Heap, MARKED, Ref, STATICS};
use crate::interp::Thread;
use crate::object::{self, Kind};
use crate::runtime::{Vm, out_of_memory};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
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
pub(crate) type RefMaps = Option<Rc<HashMap<usize, Slots>>>;

/// The four kinds of java.lang.ref.Reference (HotSpot's ReferenceType).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefKind {
    Soft,
    Weak,
    Final,
    Phantom,
}

/// What the collector knows about each class, by class id.
pub(crate) type Layouts = Vec<Option<Rc<Layout>>>;

/// What the collector needs to know about a class's instances.
pub(crate) struct Layout {
    /// Where they keep references (a Reference's referent left out).
    offsets: Box<[usize]>,
    /// For a Reference: its kind and where its referent and discovered
    /// fields are.
    reference: Option<(RefKind, usize, usize)>,
}

/// The collector's state and what `-Xtrace:gc` reports.
#[derive(Default)]
pub(crate) struct Gc {
    /// Collections may run: the boot is over.
    pub enabled: bool,
    /// The next GC point lets its allocation through: it just collected.
    pub skip: bool,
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

impl Vm {
    /// Allocates `bytes`: in eden, or in the old generation if it is
    /// large or eden is full, growing it toward -Xmx; an OutOfMemoryError
    /// if even that fails. Never collects: only a GC point may
    /// (gc_wanted).
    pub(crate) fn allocate(&mut self, bytes: usize) -> Result<Ref, Abort> {
        if !self.is_large(bytes)
            && let Some(r) = self.heap.alloc_young(bytes)
        {
            return Ok(r);
        }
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
    /// collect first: when eden cannot take them, or, for a large object,
    /// when the old generation cannot without growing.
    pub(crate) fn gc_wanted(&mut self, bytes: usize) -> bool {
        if !self.gc_allowed() {
            return false;
        }
        if std::mem::take(&mut self.gc.skip) {
            return false;
        }
        if self.gc.stress {
            return true;
        }
        if self.is_large(bytes) {
            return self.heap.room() < bytes && !self.heap.has_free(bytes);
        }
        self.heap.eden.room() < bytes
    }

    /// Whether a collection may run here at all: not during the boot,
    /// not in Java code that Rust called, not while C holds a pointer
    /// into the heap (GetPrimitiveArrayCritical: HotSpot's GCLocker).
    pub(crate) fn gc_allowed(&self) -> bool {
        self.gc.enabled && self.nesting <= 1 && self.critical == 0
    }

    /// Chapter 15 stops every other thread at a safepoint here before
    /// the collector runs. With one thread there is nothing to stop.
    fn stop_the_world(&mut self) {}

    /// And lets them go again.
    fn resume_the_world(&mut self) {}

    /// A collection at a GC point of thread `t`, which is about to
    /// allocate `bytes`. `extra` are slots Rust holds for the GC point (a
    /// native's arguments, copied out of the frame); those that `refs`
    /// marks hold references and are roots, updated like the frames.
    /// System.gc() is a full collection; an allocation failure a young
    /// one, unless the old generation could not take everything that
    /// might survive it, and a full one, then one that clears soft
    /// references, if the allocation still would not fit (HotSpot's
    /// GenCollectedHeap::satisfy_failed_allocation). Afterwards, the
    /// Reference Handler's work.
    #[inline(never)]
    pub(crate) fn collect(
        &mut self,
        t: &mut Thread,
        extra: &mut [u64],
        refs: &[bool],
        cause: &str,
        bytes: usize,
    ) {
        self.stop_the_world();
        let mut roots = Extra { slots: extra, refs };
        if cause == SYSTEM_GC {
            self.full(t, &mut roots, cause, false);
        } else {
            let stressed_full = self.gc.stress && self.gc.count % 8 == 7;
            if self.young_is_safe() && !stressed_full {
                self.young(t, &mut roots, cause);
            } else {
                self.full(t, &mut roots, cause, false);
            }
            if !self.would_fit(bytes) {
                self.full(t, &mut roots, cause, false);
                if !self.would_fit(bytes) {
                    self.full(t, &mut roots, cause, true);
                }
            }
        }
        self.resume_the_world();
        self.gc.skip = true;
        if self.gc.pending != 0 {
            self.reference_handler(t);
        }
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
        let refs = arg_refs(m);
        self.collect(t, args, &refs, ALLOCATION, 0);
    }

    /// HotSpot's promotion guarantee (collection_attempt_is_safe): a
    /// young collection runs only if the old generation could take
    /// everything in the young one. Like HotSpot, cortado counts only
    /// contiguous space, above `top`: free chunks may be too small for
    /// the objects that need them, and the old generation is never
    /// compacted.
    fn young_is_safe(&self) -> bool {
        let h = &self.heap;
        h.old_contiguous() >= h.eden.used() + h.from.used()
    }

    /// Whether an allocation of `bytes` would succeed now.
    fn would_fit(&self, bytes: usize) -> bool {
        let h = &self.heap;
        let old = h.has_free(bytes) || h.size() - h.old_top() >= bytes;
        old || (!self.is_large(bytes) && h.eden.room() >= bytes)
    }

    /// The Reference Handler's work, which HotSpot's thread of that name
    /// does in Java (Reference.processPendingReferences): take the
    /// pending list, run each jdk.internal.ref.Cleaner, put every other
    /// reference on its ReferenceQueue. cortado runs no other thread
    /// before chapter 15, so it does the work itself, on the thread that
    /// collected, right after the collection.
    fn reference_handler(&mut self, t: &mut Thread) {
        let r = self.call_static(
            t,
            REFERENCE,
            "processPendingReferences",
            "()V",
            &[],
        );
        if let Err(e) = r
            && self.trace.gc
        {
            eprintln!("[gc] the Reference Handler's work failed: {e}");
        }
    }

    /// A young collection (HotSpot's DefNewGeneration::collect).
    fn young(&mut self, t: &mut Thread, extra: &mut Extra, cause: &str) {
        let start = Instant::now();
        let before = self.heap.used();
        if self.gc.verify {
            self.verify_heap("before a young collection", true);
        }
        let slots = self.frame_ref_slots(t);
        let soft = self.soft_policy(false);
        let tenuring = match self.gc.tenuring {
            0 => INITIAL_TENURING,
            n => n,
        };
        let stress = self.gc.stress;
        let (heap, classes, layouts, mut roots) = self.parts();
        let mut c = Copier::new(heap, classes, layouts, tenuring);
        c.soft = soft;
        // The roots: frames, the native's arguments, statics, the VM's
        // tables; then the old objects on dirty cards; then everything
        // they reach.
        for &i in &slots {
            t.stack[i] = u64::from(c.evacuate(t.stack[i] as Ref));
        }
        extra.each(|r| *r = c.evacuate(*r));
        c.statics();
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
        let (head, cleared) =
            process(c.heap, &c.discovered, young, *roots.pending);
        *roots.pending = head;
        roots.jni.update_weak(|r| young(c.heap, r).unwrap_or(0));
        c.heap.flip(stress);
        let (promoted, ages) = (c.promoted_bytes, c.ages);
        let survivor = self.heap.from.capacity();
        self.gc.promoted += promoted as u64;
        self.gc.tenuring = tenuring_threshold(&ages, survivor);
        add(&mut self.gc.cleared, cleared);
        self.gc.young += 1;
        self.gc.cards += cards as u64;
        if self.gc.verify {
            self.verify_heap("after a young collection", false);
        }
        self.log_gc("Young", cause, before, start);
    }

    /// A full collection: mark everything reachable, young and old;
    /// clear the references whose referents were not reached; sweep the
    /// old generation; then move every live young object to it, with a
    /// young collection that promotes all. `clear_soft` clears every
    /// softly reachable referent, the last thing HotSpot tries before an
    /// OutOfMemoryError.
    fn full(
        &mut self,
        t: &mut Thread,
        extra: &mut Extra,
        cause: &str,
        clear_soft: bool,
    ) {
        let start = Instant::now();
        let before = self.heap.used();
        if self.gc.verify {
            self.verify_heap("before a full collection", false);
        }
        let slots = self.frame_ref_slots(t);
        let soft = self.soft_policy(clear_soft);
        self.heap.clean_cards();
        let (heap, classes, layouts, mut roots) = self.parts();
        let mut m = Marker {
            heap,
            classes,
            layouts,
            work: Vec::new(),
            discovered: Vec::new(),
            live_young: 0,
            soft,
        };
        for &i in &slots {
            m.mark(t.stack[i] as Ref);
        }
        extra.each(|r| m.mark(*r));
        m.statics();
        roots.each(&mut |r| m.mark(*r));
        m.drain();
        let live_young = m.live_young;
        let (head, cleared) =
            process(m.heap, &m.discovered, marked, *roots.pending);
        *roots.pending = head;
        roots.jni.update_weak(|r| marked(m.heap, r).unwrap_or(0));
        add(&mut self.gc.cleared, cleared);
        let classes = &self.classes;
        let size_of = |h: &Heap, r: Ref| object_size(classes, h, r);
        self.heap.sweep(&size_of, self.gc.stress);
        // Every live young object goes to the old generation, if it can
        // take them; else they stay, and the allocation that wanted the
        // room fails.
        if live_young <= self.heap.old_contiguous() {
            self.promote_all(t, extra);
        } else {
            self.unmark_young();
        }
        self.resize();
        self.gc.full += 1;
        if self.gc.verify {
            self.verify_heap("after a full collection", false);
        }
        self.log_gc("Full", cause, before, start);
    }

    /// The second half of a full collection: a young collection in which
    /// every live object is promoted. References were decided by the
    /// marking, so referents are ordinary fields here.
    fn promote_all(&mut self, t: &mut Thread, extra: &mut Extra) {
        let slots = self.frame_ref_slots(t);
        let stress = self.gc.stress;
        let (heap, classes, layouts, mut roots) = self.parts();
        let mut c = Copier::new(heap, classes, layouts, 0);
        c.discover = false;
        for &i in &slots {
            t.stack[i] = u64::from(c.evacuate(t.stack[i] as Ref));
        }
        extra.each(|r| *r = c.evacuate(*r));
        c.statics();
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
        roots.jni.update_weak(|r| young(c.heap, r).unwrap_or(0));
        c.heap.flip(stress);
        let promoted = c.promoted_bytes;
        self.gc.promoted += promoted as u64;
    }

    /// The heap, the classes and what the collector knows about them,
    /// and the VM's roots: the parts of the VM a collection works on,
    /// borrowed apart.
    fn parts(&mut self) -> (&mut Heap, &[Rc<Class>], &mut Layouts, Roots<'_>) {
        let Vm {
            heap,
            classes,
            gc,
            primitives,
            interned,
            resolved_names,
            call_sites,
            thread_object,
            scoped_cache,
            out_of_memory,
            modules,
            jni,
            ..
        } = self;
        let classes: &[Rc<Class>] = classes;
        let Gc {
            layouts, pending, ..
        } = gc;
        let roots = Roots {
            classes,
            primitives,
            interned,
            resolved_names,
            call_sites,
            singles: [thread_object, scoped_cache, out_of_memory],
            pending,
            modules,
            jni,
        };
        (heap, classes, layouts, roots)
    }

    /// A full collection that could not empty the young generation
    /// leaves its marks; they go, so that the next one starts clean.
    fn unmark_young(&mut self) {
        let classes = &self.classes;
        let size_of = |h: &Heap, r: Ref| object_size(classes, h, r);
        let mut live = Vec::new();
        self.heap.walk_young(&size_of, |r, _, _| live.push(r));
        for r in live {
            let m = self.heap.get::<u32>(r, object::MARK);
            self.heap.put::<u32>(r, object::MARK, m & !MARKED);
        }
    }

    /// The SoftReference policy for this collection, and SoftReference's
    /// clock, which the JDK compares with each reference's timestamp
    /// (HotSpot's LRUMaxHeapPolicy and update_soft_ref_master_clock).
    fn soft_policy(&mut self, clear_all: bool) -> SoftPolicy {
        let now = now_ms();
        let soft = "java/lang/ref/SoftReference";
        let Some(&id) = self.by_name.get(&(crate::Loader::Boot, soft.into()))
        else {
            return SoftPolicy::default();
        };
        let Some((block, clock, _)) = self.static_field(id, "clock") else {
            return SoftPolicy::default();
        };
        let ts = self.off(soft, "timestamp");
        if block != 0 {
            self.heap.put::<i64>(block, clock, now);
        }
        let free_mb = (self.heap.size() - self.heap.used()) >> 20;
        self.gc.soft_interval = free_mb as i64 * 1000;
        SoftPolicy {
            clear_all,
            now,
            interval: self.gc.soft_interval,
            timestamp: ts,
        }
    }

    /// The stack slots of thread `t` that hold references, by the maps
    /// of each frame's method at its pc. A frame's operand stack ends
    /// where the next frame's locals begin (the slots it passed as
    /// arguments are the callee's now), the innermost one at its saved
    /// stack pointer. A collector that moves objects cannot guess: a
    /// frame without a map is a bug in cortado.
    fn frame_ref_slots(&mut self, t: &Thread) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, f) in t.frames.iter().enumerate() {
            let m = &f.method;
            if m.code.is_empty() {
                continue; // a native's frame, kept for a stack trace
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

    /// After a full collection: grow the old generation if less than
    /// 40% of it is free, shrink it if more than 70% is, never below its
    /// share of -Xms or above -Xmx.
    fn resize(&mut self) {
        let live = self.heap.old_used();
        let cap = self.heap.old_capacity();
        let low = live * 100 / (100 - MIN_FREE);
        let high = live * 100 / (100 - MAX_FREE);
        let least = self.gc.initial.saturating_sub(self.heap.old_start());
        if cap < low {
            self.heap.set_old_capacity(low);
        } else if cap > high {
            self.heap.set_old_capacity(high.max(least));
        }
    }

    /// `-Xtrace:gc`'s line, HotSpot's -Xlog:gc line: heap used before
    /// and after and its capacity, in megabytes rounded down as
    /// gcTraceTime.cpp rounds them, and the pause.
    fn log_gc(&mut self, kind: &str, cause: &str, before: usize, s: Instant) {
        let pause = s.elapsed();
        self.gc.pauses.push(pause);
        if self.trace.gc {
            const M: usize = 1 << 20;
            eprintln!(
                "[gc] GC({}) Pause {kind} ({cause}) {}M->{}M({}M) {:.3}ms",
                self.gc.count,
                before / M,
                self.heap.used() / M,
                self.heap.capacity() / M,
                pause.as_secs_f64() * 1000.0
            );
        }
        self.gc.count += 1;
    }

    /// The reference maps of method `m`, computed by the verifier the
    /// first time a collection finds the method on a stack.
    pub(crate) fn ref_maps(&mut self, m: &Rc<Method>) -> RefMaps {
        if let Some(r) = m.ref_maps.get() {
            return r.clone();
        }
        let maps = self.compute_ref_maps(m).map(Rc::new);
        let _ = m.ref_maps.set(maps.clone());
        maps
    }

    /// `-Xtrace:gc`'s summary when the program ends.
    pub fn gc_report(&self) -> String {
        let total: Duration = self.gc.pauses.iter().sum();
        let max = self.gc.pauses.iter().max().copied().unwrap_or_default();
        let [s, w, p] = self.gc.cleared;
        format!(
            "[gc] {} collections ({} young, {} full), {:.3}ms in all, \
             longest {:.3}ms; heap {}K of {}K used, -Xmx {}K; {}K \
             promoted; {} dirty cards scanned; references cleared: {s} \
             soft, {w} weak, {p} phantom",
            self.gc.count,
            self.gc.young,
            self.gc.full,
            total.as_secs_f64() * 1000.0,
            max.as_secs_f64() * 1000.0,
            self.heap.used() >> 10,
            self.heap.capacity() >> 10,
            self.heap.size() >> 10,
            self.gc.promoted >> 10,
            self.gc.cards,
        )
    }

    /// `-Xgc:verify`: every reference in every object points to an
    /// object (or a block of statics), and, before a young collection,
    /// every old object with a reference into the young generation is on
    /// a dirty card. A failure is a bug in cortado: a missing write
    /// barrier, a root the collector did not update.
    fn verify_heap(&mut self, when: &str, cards: bool) {
        let classes = &self.classes;
        let size_of = |h: &Heap, r: Ref| object_size(classes, h, r);
        let h = &self.heap;
        let mut young = std::collections::HashSet::new();
        h.walk_young(&size_of, |r, _, _| {
            young.insert(r);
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
        h.walk_young(&size_of, |r, _, _| check(r, false));
        h.walk(&size_of, |r, class, _| {
            if class != FREE && class != STATICS {
                check(r, true);
            }
        });
    }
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
    let params = m.descriptor[1..].split(')').next().unwrap_or("");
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

/// Every place outside the heap where the VM keeps a reference.
struct Roots<'a> {
    classes: &'a [Rc<Class>],
    primitives: &'a mut Vec<(char, Ref)>,
    interned: &'a mut HashMap<Box<[u16]>, Ref>,
    resolved_names: &'a mut HashMap<i64, Ref>,
    call_sites: &'a mut HashMap<(usize, usize), crate::invoke::Linked>,
    singles: [&'a mut Ref; 3],
    /// The pending-Reference list's head.
    pending: &'a mut Ref,
    modules: &'a mut crate::module::Modules,
    jni: &'a mut crate::jni::Handles,
}

impl Roots<'_> {
    /// Calls `f` with each root, which it may rewrite: every class's
    /// Class object, the error its initialization left and the
    /// references its constant pool cache holds (String literals, method
    /// types, call site appendices); the primitive types' Class objects;
    /// the interned Strings; ResolvedMethodNames; linked call sites; the
    /// main thread, its scoped value cache, the preallocated
    /// OutOfMemoryError and the pending-Reference list; the module
    /// graph's objects; and JNI's local and strong global handles.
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
        for c in self.classes {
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
        self.primitives.iter_mut().for_each(|p| each(&mut p.1));
        self.interned.values_mut().for_each(&mut each);
        self.resolved_names.values_mut().for_each(&mut each);
        for s in self.singles.iter_mut() {
            each(s);
        }
        each(self.pending);
        self.modules.each_ref(&mut each);
        self.jni.each_root(&mut each);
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
    classes: &[Rc<Class>],
    layouts: &mut Layouts,
    c: ClassId,
) -> Rc<Layout> {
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
    let l = Rc::new(Layout {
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
fn ref_fields(classes: &[Rc<Class>], h: &Heap, r: Ref) -> Vec<usize> {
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
    heap: &'a mut Heap,
    classes: &'a [Rc<Class>],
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
        heap: &'a mut Heap,
        classes: &'a [Rc<Class>],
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
        let h = &mut *self.heap;
        let old = h
            .alloc(size)
            .or_else(|| if h.grow(size) { h.alloc(size) } else { None });
        if let Some(r) = old {
            h.count -= 1; // a copy, not an allocation
            return r;
        }
        h.alloc_to(size)
            .unwrap_or_else(|| panic!("promotion failed: {size} bytes"))
    }

    /// The static fields of every class: roots, rewritten in place.
    /// Statics live in the old generation and are scanned at every
    /// collection, so stores into them need no card.
    fn statics(&mut self) {
        for c in self.classes {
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
        let mut scan = self.heap.to.start;
        loop {
            while scan < self.heap.to.top {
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
    heap: &mut Heap,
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
    heap: &'a mut Heap,
    classes: &'a [Rc<Class>],
    layouts: &'a mut Layouts,
    work: Vec<Ref>,
    discovered: Vec<Found>,
    /// Bytes of live young objects, which must fit in the old
    /// generation afterwards.
    live_young: usize,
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
                self.live_young += object_size(self.classes, self.heap, r);
            }
            self.work.push(r);
        }
    }

    fn statics(&mut self) {
        for c in self.classes {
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
    classes: &[Rc<crate::class::Class>],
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
