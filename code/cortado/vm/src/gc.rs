//! The garbage collector (chapter 13): mark and sweep, with the world
//! stopped.
//!
//! An object is alive if a chain of references leads to it from a
//! **root**: a slot of a frame that holds a reference, a static field, a
//! Class object, an interned String, a JNI handle, or a reference the VM
//! keeps for itself. Marking follows every such chain and sets a bit in
//! each object it reaches; sweeping walks the heap from end to end and
//! turns every unmarked object into free space (heap.rs). Nothing moves,
//! so a reference held anywhere stays valid; what the collector must not
//! do is miss one, or free an object something still uses.
//!
//! Which slots of a frame hold references is not written in the slots:
//! a slot is 64 bits, and an int and a reference look the same. The
//! verifier knows (chapter 9): it computes the type of every local and
//! stack slot at every instruction from the method's StackMapTable.
//! `ref_maps` runs it once per method, trusting the class (no class is
//! loaded, no assignment checked), and keeps which slots are references.
//!
//! The collector runs only at **GC points**, places where the VM knows
//! which slots are live and no Rust code holds a reference of its own
//! across the collection: an allocating instruction, a call of a native
//! method, System.gc(); and only in Java code that Rust did not call in
//! the middle of its own work (an initializer, a bootstrap method, a JNI
//! callback), since Rust's local variables are no root the collector can
//! see. Elsewhere an allocation that does not fit grows the heap.
use crate::abort::Abort;
use crate::class::{ClassId, Entry, Method};
use crate::heap::{FREE, Heap, Ref, STATICS};
use crate::interp::Thread;
use crate::object::{self, Kind};
use crate::runtime::{Vm, out_of_memory};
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
/// could not type, whose frames are scanned conservatively.
pub(crate) type RefMaps = Option<Rc<HashMap<usize, Slots>>>;

/// The collector's state and what `-Xtrace:gc` reports.
#[derive(Default)]
pub(crate) struct Gc {
    /// Collections may run: the boot is over.
    pub enabled: bool,
    /// The next GC point lets its allocation through: it just collected.
    pub skip: bool,
    /// `-Xgc:stress`: collect at every GC point, and fill freed memory
    /// with 0xff so that a reference the collector missed is caught.
    pub stress: bool,
    /// -Xms: the capacity the heap never shrinks below.
    pub initial: usize,
    pub count: u32,
    pub pauses: Vec<Duration>,
    /// Frames scanned without a map (which should not happen).
    pub conservative: u64,
    /// Offsets of the reference fields of each class's instances.
    pub ref_offsets: HashMap<ClassId, Rc<[usize]>>,
}

/// HotSpot's MinHeapFreeRatio and MaxHeapFreeRatio (globals.hpp:1422):
/// after a collection at least 40% and at most 70% of the heap is free.
const MIN_FREE: usize = 40;
/// What a GC point leaves free for the VM's own allocations.
const RESERVE: usize = 64 << 10;
const MAX_FREE: usize = 70;

impl Vm {
    /// Allocates `bytes`, growing the heap toward -Xmx if they do not
    /// fit; an OutOfMemoryError if even that fails. Never collects: only
    /// a GC point may (gc_wanted).
    pub(crate) fn allocate(&mut self, bytes: usize) -> Result<Ref, Abort> {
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

    /// Whether the GC point that is about to allocate `bytes` should
    /// collect first: when no free chunk fits them and the space above
    /// `top` would keep less than RESERVE. The reserve is for the VM's
    /// own allocations between GC points (a String, a Class object, an
    /// exception), which cannot collect.
    pub(crate) fn gc_wanted(&mut self, bytes: usize) -> bool {
        if !self.gc.enabled || self.nesting > 1 || self.critical > 0 {
            return false;
        }
        if std::mem::take(&mut self.gc.skip) {
            return false;
        }
        if self.gc.stress {
            return true;
        }
        let h = &self.heap;
        h.room() < bytes + RESERVE && !h.has_free(bytes)
    }

    /// Whether a collection may run here at all (System.gc()).
    pub(crate) fn gc_allowed(&self) -> bool {
        self.gc.enabled && self.nesting <= 1 && self.critical == 0
    }

    /// Chapter 15 stops every other thread at a safepoint here before
    /// the collector runs. With one thread there is nothing to stop.
    fn stop_the_world(&mut self) {}

    /// And lets them go again.
    fn resume_the_world(&mut self) {}

    /// A full collection: mark from the roots of thread `t`, the VM's
    /// own and `extra` (a native's argument slots: each one that holds an
    /// object's address), then sweep, then size the heap. `cause` is
    /// HotSpot's name for why.
    pub(crate) fn collect(&mut self, t: &Thread, extra: &[u64], cause: &str) {
        let start = Instant::now();
        self.stop_the_world();
        let before = self.heap.used();
        let starts = self.object_starts();
        let mut work = Vec::new();
        self.frame_roots(t, &starts, &mut work);
        self.vm_roots(&starts, &mut work);
        for &v in extra {
            if is_start(&starts, v) {
                self.push_root(&starts, v as Ref, &mut work);
            }
        }
        self.mark(&starts, work);
        let classes = &self.classes;
        let size_of = |h: &Heap, r: Ref| object_size(classes, h, r);
        self.heap.sweep(&size_of, self.gc.stress);
        self.resize();
        self.resume_the_world();
        let pause = start.elapsed();
        self.gc.pauses.push(pause);
        if self.trace.gc {
            const M: usize = 1 << 20;
            eprintln!(
                "[gc] GC({}) Pause Full ({cause}) {}M->{}M({}M) {:.3}ms",
                self.gc.count,
                before / M,
                self.heap.used() / M,
                self.heap.capacity() / M,
                pause.as_secs_f64() * 1000.0
            );
        }
        self.gc.count += 1;
        self.gc.skip = true;
    }

    /// One bit per 8 bytes of heap: where objects start. A slot that the
    /// maps call a reference must hold one of these.
    fn object_starts(&self) -> Vec<u64> {
        let mut bits = vec![0u64; self.heap_words() / 64 + 1];
        let classes = &self.classes;
        let size_of = |h: &Heap, r: Ref| object_size(classes, h, r);
        self.heap.walk(&size_of, |r, class, _| {
            if class != FREE && class != STATICS {
                let w = r as usize / 8;
                bits[w / 64] |= 1 << (w % 64);
            }
        });
        bits
    }

    fn heap_words(&self) -> usize {
        self.heap.capacity() / 8
    }

    /// The references in the frames of thread `t`, by the maps of each
    /// frame's method at its pc. A frame's operand stack ends where the
    /// next frame's locals begin (the slots it passed as arguments are
    /// the callee's now), the innermost one at its saved stack pointer.
    fn frame_roots(&mut self, t: &Thread, starts: &[u64], work: &mut Vec<Ref>) {
        for (i, f) in t.frames.iter().enumerate() {
            let m = &f.method;
            if m.code.is_empty() {
                continue; // a native's frame, kept for a stack trace
            }
            let end = t.frames.get(i + 1).map_or(f.sp, |n| n.lp);
            let maps = self.ref_maps(m);
            let slots = maps.as_ref().and_then(|x| x.get(&f.pc));
            let Some(slots) = slots else {
                // No map: every slot that holds an object's address
                // counts, which can keep garbage, never lose an object.
                self.gc.conservative += 1;
                for &v in &t.stack[f.lp..end.max(f.lp)] {
                    if is_start(starts, v) {
                        self.push_root(starts, v as Ref, work);
                    }
                }
                continue;
            };
            let base = f.lp + m.max_locals;
            let locals =
                slots.locals.iter().enumerate().map(|(j, &r)| (f.lp + j, r));
            let stack =
                slots.stack.iter().enumerate().map(|(j, &r)| (base + j, r));
            for (at, is_ref) in locals.chain(stack) {
                if !is_ref || at >= end {
                    continue;
                }
                let v = t.stack[at];
                if v == 0 {
                    continue;
                }
                // A slot typed as a reference that holds no object's
                // address holds a class's static block (see push_root).
                self.push_root(starts, v as Ref, work);
            }
        }
    }

    /// The references the VM keeps outside the heap.
    fn vm_roots(&mut self, starts: &[u64], work: &mut Vec<Ref>) {
        let mut roots = Vec::new();
        for c in &self.classes {
            roots.push(c.mirror.get());
            roots.push(c.init_error.get());
            let statics = c.statics.get();
            if statics != 0 {
                for f in c.fields.iter().filter(|f| f.is_static()) {
                    if f.kind == Kind::Ref {
                        roots.push(self.heap.get::<u32>(statics, f.offset));
                    }
                }
            }
            for e in c.cache.iter().filter_map(|e| e.get()) {
                match e {
                    Entry::Ref(r) => roots.push(*r),
                    Entry::Linked(l) => roots.push(l.appendix),
                    _ => {}
                }
            }
        }
        roots.extend(self.primitives.iter().map(|p| p.1));
        roots.extend(self.interned.values());
        roots.extend(self.resolved_names.values());
        roots.extend(self.call_sites.values().map(|l| l.appendix));
        roots.extend([self.thread_object, self.scoped_cache]);
        roots.push(self.out_of_memory);
        roots.extend(self.modules.entries.iter().map(|m| m.object));
        roots.extend([self.modules.boot_unnamed, self.modules.java_base]);
        roots.extend(self.jni.roots());
        for r in roots {
            self.push_root(starts, r, work);
        }
    }

    /// Marks `r` and queues it, if it is an object not marked yet. A
    /// reference to something that is not an object is the static
    /// block of a class, which Unsafe hands out as a "base" (chapter
    /// 11): statics are never freed, and their mark word is a field.
    fn push_root(&mut self, starts: &[u64], r: Ref, work: &mut Vec<Ref>) {
        if is_start(starts, u64::from(r)) && self.heap.mark(r) {
            work.push(r);
        }
    }

    /// Marks everything reachable from the objects on `work`, which are
    /// marked already. A list, not recursion: a linked list a million
    /// long would overflow Rust's stack.
    fn mark(&mut self, starts: &[u64], mut work: Vec<Ref>) {
        while let Some(r) = work.pop() {
            let c = self.heap.get::<u32>(r, object::CLASS) as ClassId;
            if let Some(a) = self.classes[c].array {
                if a.elem == Kind::Ref {
                    let n = self.heap.get::<i32>(r, object::LENGTH) as usize;
                    let base = object::array_base(Kind::Ref);
                    for i in 0..n {
                        let v = self.heap.get::<u32>(r, base + 4 * i);
                        self.push_root(starts, v, &mut work);
                    }
                }
                continue;
            }
            let offsets = self.ref_offsets(c);
            for &off in offsets.iter() {
                let v = self.heap.get::<u32>(r, off);
                self.push_root(starts, v, &mut work);
            }
        }
    }

    /// Where the instances of class `c` keep references: its reference
    /// fields and its superclasses', found once.
    fn ref_offsets(&mut self, c: ClassId) -> Rc<[usize]> {
        if let Some(o) = self.gc.ref_offsets.get(&c) {
            return o.clone();
        }
        let mut v = Vec::new();
        let mut k = Some(c);
        while let Some(id) = k {
            let class = &self.classes[id];
            for f in class.fields.iter().filter(|f| !f.is_static()) {
                if f.kind == Kind::Ref {
                    v.push(f.offset);
                }
            }
            k = class.super_class;
        }
        let o: Rc<[usize]> = v.into();
        self.gc.ref_offsets.insert(c, o.clone());
        o
    }

    /// After a sweep: grow the heap if less than 40% of it is free,
    /// shrink it if more than 70% is, never below -Xms or above -Xmx.
    fn resize(&mut self) {
        let live = self.heap.used();
        let cap = self.heap.capacity();
        let low = live * 100 / (100 - MIN_FREE);
        let high = live * 100 / (100 - MAX_FREE);
        if cap < low {
            self.heap.set_capacity(low);
        } else if cap > high {
            self.heap.set_capacity(high.max(self.gc.initial));
        }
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
        format!(
            "[gc] {} collections, {:.3}ms in all, longest {:.3}ms; heap \
             {}K of {}K used, -Xmx {}K; {} frames without a map",
            self.gc.count,
            total.as_secs_f64() * 1000.0,
            max.as_secs_f64() * 1000.0,
            self.heap.used() >> 10,
            self.heap.capacity() >> 10,
            self.heap.size() >> 10,
            self.gc.conservative
        )
    }
}

/// The size in the heap of the object at `r`: its class's instance size,
/// or an array's header and elements, rounded to 8 as `alloc` rounds.
fn object_size(classes: &[Rc<crate::class::Class>], h: &Heap, r: Ref) -> usize {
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

/// Whether slot value `v` is the offset of an object in the heap.
fn is_start(starts: &[u64], v: u64) -> bool {
    if v == 0 || v > u64::from(u32::MAX) || !v.is_multiple_of(8) {
        return false;
    }
    let w = v as usize / 8;
    starts.get(w / 64).is_some_and(|b| b & (1 << (w % 64)) != 0)
}
