//! The Java heap: one block of memory, objects allocated in it by bumping
//! a pointer or from lists of free chunks, which chapter 13's collector
//! (gc.rs) makes when it sweeps.
//!
//! This is cortado's first module with `unsafe` code, and the only one in
//! this chapter. The heap is raw memory on purpose: chapter 13's collector
//! will move objects in it, chapter 15's threads will share it, and from
//! chapter 16 on, machine code we generate will read and write it
//! directly. Rust's borrow rules cannot describe memory that all of those
//! touch, so the rest of the VM never holds a Rust reference into the heap:
//! it holds a `Ref`, an offset, and reads and writes through `get` and
//! `put`, which check the offset against what has been allocated.
#![allow(unsafe_code)]

use std::alloc::{self, Layout};
use std::ptr::NonNull;

/// A reference to an object: its byte offset from the start of the heap,
/// 0 for null. 32 bits, so a heap holds at most 4 GB (HotSpot's
/// compressed references reach 32 GB by also shifting by 3).
pub type Ref = u32;

/// Offsets 0 to 7 are never allocated, so no object has offset 0.
const FIRST: usize = 8;

/// The largest heap a 32-bit offset can address.
pub const MAX_SIZE: usize = 1 << 32;

/// Bit 31 of the mark word: the collector reached the object in this
/// cycle (chapter 13). The identity hash keeps to the low 31 bits
/// (chapter 10).
pub const MARKED: u32 = 1 << 31;

/// The class word of a free chunk, whose size is in its mark word.
pub const FREE: u32 = u32::MAX;
/// The class word of a block of static fields (chapter 5's statics, given
/// a header in chapter 13 so the heap can be walked); size in the mark.
pub const STATICS: u32 = u32::MAX - 1;

/// Free chunks up to this size are kept in one list per size.
const SMALL: usize = 256;

pub struct Heap {
    base: NonNull<u8>,
    /// The memory reserved: -Xmx.
    size: usize,
    /// How much of it the heap may use now (-Xms at first); the
    /// collector grows and shrinks it.
    capacity: usize,
    /// The next byte never handed out: everything below it is an object,
    /// a free chunk or a block of statics.
    top: usize,
    /// Above this, memory has never been used and is still zero.
    clean: usize,
    /// Free chunks of 8, 16, ... 256 bytes, by size; larger ones apart.
    small: Vec<Vec<Ref>>,
    large: Vec<(Ref, usize)>,
    /// Bytes in free chunks.
    free: usize,
    /// Objects and arrays allocated so far, for `-Xtrace:heap`.
    pub count: u64,
}

/// The types a heap location can hold: Java's primitive types and
/// references, as fixed-size integers and floats. Every bit pattern is a
/// valid value of each, which `get` relies on. (Not `bool`: a boolean is
/// stored as a byte.)
pub trait Prim: Copy + private::Sealed {}

mod private {
    pub trait Sealed {}
}

macro_rules! prim {
    ($($t:ty),*) => {
        $(impl private::Sealed for $t {} impl Prim for $t {})*
    };
}
prim!(u8, i8, u16, i16, u32, i32, i64, f32, f64);

impl Heap {
    /// A heap of at most `size` bytes, `initial` of them usable at
    /// first, all zero.
    pub fn new(initial: usize, size: usize) -> Heap {
        assert!((64..=MAX_SIZE).contains(&size), "heap size {size}");
        let layout = Layout::from_size_align(size, 8).expect("heap layout");
        // SAFETY: the layout's size is at least 64, not zero.
        let p = unsafe { alloc::alloc_zeroed(layout) };
        let base = NonNull::new(p)
            .unwrap_or_else(|| alloc::handle_alloc_error(layout));
        Heap {
            base,
            size,
            capacity: initial.clamp(FIRST, size),
            top: FIRST,
            clean: FIRST,
            small: vec![Vec::new(); SMALL / 8 + 1],
            large: Vec::new(),
            free: 0,
            count: 0,
        }
    }

    /// The most the heap may grow to (-Xmx).
    pub fn size(&self) -> usize {
        self.size
    }

    /// What it may use now.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Bytes in objects and statics (the unused first 8 included): what
    /// was allocated and not yet found free by a sweep.
    pub fn used(&self) -> usize {
        self.top - self.free
    }

    /// What is left above `top` within the capacity.
    pub fn room(&self) -> usize {
        self.capacity.saturating_sub(self.top)
    }

    /// Whether a free chunk can take `bytes`.
    pub fn has_free(&self, bytes: usize) -> bool {
        let n = bytes.next_multiple_of(8).max(8);
        let small = n <= SMALL
            && (n / 8..=SMALL / 8).any(|k| !self.small[k].is_empty());
        small || self.large.iter().any(|&(_, s)| s >= n)
    }

    /// Sets the capacity, between what is in use up to `top` and -Xmx.
    pub fn set_capacity(&mut self, c: usize) {
        self.capacity = c.next_multiple_of(8).clamp(self.top, self.size);
    }

    /// Grows the capacity so that `bytes` more fit, if -Xmx allows:
    /// HotSpot too expands its heap before it gives up on an allocation.
    pub fn grow(&mut self, bytes: usize) -> bool {
        let want = self.top + bytes.next_multiple_of(8);
        if want > self.size {
            return false;
        }
        let more = (self.capacity / 4).max(want - self.capacity);
        self.set_capacity(self.capacity + more);
        true
    }

    /// `bytes` of zeroed memory, 8-byte aligned, or None if the capacity
    /// is used up. A free chunk of the right size comes first, then a
    /// larger one, split; then the space above `top`. Memory that held
    /// objects before is zeroed here (the default values of JVMS 2.3 and
    /// 2.4); memory above `clean` is zero already.
    pub fn alloc(&mut self, bytes: usize) -> Option<Ref> {
        let n = bytes.checked_next_multiple_of(8)?.max(8);
        if let Some(r) = self.take_free(n) {
            self.zero(r, n);
            self.count += 1;
            return Some(r);
        }
        if n > self.capacity.saturating_sub(self.top) {
            return None;
        }
        let r = self.top as Ref;
        self.top += n;
        if (r as usize) < self.clean {
            self.zero(r, n.min(self.clean - r as usize));
        }
        self.clean = self.clean.max(self.top);
        self.count += 1;
        Some(r)
    }

    /// A free chunk of `n` bytes: from its own list, else the first
    /// larger chunk, whose rest becomes a free chunk again.
    fn take_free(&mut self, n: usize) -> Option<Ref> {
        if n <= SMALL
            && let Some(r) = self.small[n / 8].pop()
        {
            self.free -= n;
            return Some(r);
        }
        let from = (n / 8 + 1).min(SMALL / 8 + 1);
        let small = (from..=SMALL / 8)
            .find(|&k| !self.small[k].is_empty())
            .and_then(|k| self.small[k].pop().map(|r| (r, k * 8)));
        let (r, size) = match small {
            Some(c) => c,
            None => {
                let i = self.large.iter().position(|&(_, s)| s >= n)?;
                self.large.swap_remove(i)
            }
        };
        self.free -= size;
        if size > n {
            self.add_free(r + n as Ref, size - n);
        }
        Some(r)
    }

    /// Makes `[r, r + size)` a free chunk: a header the heap walk can
    /// read (its size and the FREE class word) and an entry in a list.
    fn add_free(&mut self, r: Ref, size: usize) {
        self.put::<u32>(r, 0, size as u32);
        self.put::<u32>(r, 4, FREE);
        if size <= SMALL {
            self.small[size / 8].push(r);
        } else {
            self.large.push((r, size));
        }
        self.free += size;
    }

    /// Zeroes `n` bytes at `r`.
    fn zero(&mut self, r: Ref, n: usize) {
        let p = self.raw(r, 0, n);
        // SAFETY: `raw` checked that all n bytes lie inside the block;
        // `&mut self` means no other access is in progress.
        unsafe { std::ptr::write_bytes(p, 0, n) }
    }

    /// Sets the mark bit of `r`; false if it was set already.
    pub fn mark(&mut self, r: Ref) -> bool {
        let m = self.get::<u32>(r, 0);
        if m & MARKED != 0 {
            return false;
        }
        self.put::<u32>(r, 0, m | MARKED);
        true
    }

    /// Calls `f` with every block below `top`, in address order: its
    /// offset, class word and size. `size_of` says how big an object is;
    /// free chunks and statics carry their size in their mark word.
    pub fn walk(
        &self,
        size_of: &dyn Fn(&Heap, Ref) -> usize,
        mut f: impl FnMut(Ref, u32, usize),
    ) {
        let mut at = FIRST;
        while at < self.top {
            let r = at as Ref;
            let class = self.get::<u32>(r, 4);
            let size = match class {
                FREE | STATICS => self.get::<u32>(r, 0) as usize,
                _ => size_of(self, r),
            };
            assert!(size >= 8, "a heap block of {size} bytes at {at}");
            f(r, class, size);
            at += size;
        }
    }

    /// The sweep (chapter 13): every object without its mark bit is
    /// garbage. Runs of garbage and free chunks next to each other become
    /// one free chunk; a run that ends at `top` gives its space back to
    /// the bump region. Marks are cleared for the next cycle. With `zap`,
    /// freed memory is filled with 0xff, so that a reference the
    /// collector missed finds a class word no class has. Returns the
    /// number of objects freed.
    pub fn sweep(
        &mut self,
        size_of: &dyn Fn(&Heap, Ref) -> usize,
        zap: bool,
    ) -> usize {
        for l in self.small.iter_mut() {
            l.clear();
        }
        self.large.clear();
        self.free = 0;
        let mut freed = 0;
        // A run of garbage and free chunks: where it starts, its size.
        let mut run: Option<(Ref, usize)> = None;
        let mut at = FIRST;
        while at < self.top {
            let r = at as Ref;
            let class = self.get::<u32>(r, 4);
            let mark = self.get::<u32>(r, 0);
            let (size, live) = match class {
                FREE => (mark as usize, false),
                STATICS => (mark as usize, true),
                _ => (size_of(self, r), mark & MARKED != 0),
            };
            assert!(size >= 8, "a heap block of {size} bytes at {at}");
            at += size;
            if live {
                if class != STATICS {
                    self.put::<u32>(r, 0, mark & !MARKED);
                }
                if let Some((s, n)) = run.take() {
                    self.free_run(s, n, zap);
                }
                continue;
            }
            if class != FREE {
                freed += 1;
            }
            run = match run {
                Some((s, n)) => Some((s, n + size)),
                None => Some((r, size)),
            };
        }
        if let Some((s, n)) = run {
            if s as usize + n == self.top {
                if zap {
                    self.fill(s, n, 0xff);
                }
                self.top = s as usize;
            } else {
                self.free_run(s, n, zap);
            }
        }
        freed
    }

    fn free_run(&mut self, s: Ref, n: usize, zap: bool) {
        if zap {
            self.fill(s, n, 0xff);
        }
        self.add_free(s, n);
    }

    fn fill(&mut self, r: Ref, n: usize, v: u8) {
        let p = self.raw(r, 0, n);
        // SAFETY: as in `zero`.
        unsafe { std::ptr::write_bytes(p, v, n) }
    }

    /// The address of `r + off`, for a value of type T, if all its bytes
    /// lie inside the allocated part of the heap. Every access goes through
    /// this check, so no reference and offset can reach outside the block,
    /// whatever the bytecode did: a bad one is a Rust panic, not a stray
    /// write.
    #[inline(always)]
    fn at<T>(&self, r: Ref, off: usize) -> *mut T {
        let a = r as usize + off;
        let end = a + size_of::<T>();
        assert!(
            a >= FIRST && end <= self.top,
            "heap access at {a}..{end} outside 8..{}",
            self.top
        );
        // SAFETY: a < top <= size, so the result points inside the block
        // `new` allocated, which `add` requires.
        unsafe { self.base.as_ptr().add(a).cast::<T>() }
    }

    /// Reads the T at `r + off`.
    #[inline(always)]
    pub fn get<T: Prim>(&self, r: Ref, off: usize) -> T {
        let p = self.at::<T>(r, off);
        // SAFETY: `at` checked that all size_of::<T>() bytes are inside the
        // block; the block was zeroed when allocated, so they are
        // initialized; any bit pattern is a valid T (Prim); and
        // read_unaligned has no alignment requirement. No Rust reference
        // to the heap exists that this read could conflict with.
        unsafe { p.read_unaligned() }
    }

    /// Writes `v` at `r + off`.
    #[inline(always)]
    pub fn put<T: Prim>(&mut self, r: Ref, off: usize, v: T) {
        let p = self.at::<T>(r, off);
        // SAFETY: as for `get`: in bounds, no alignment requirement, and
        // `&mut self` means no other access to the heap is in progress.
        unsafe { p.write_unaligned(v) }
    }
}

impl Heap {
    /// Copies `n` bytes from `src + so` to `dst + do_`, which may
    /// overlap (System.arraycopy within one array, Object.clone).
    pub fn copy(
        &mut self,
        src: Ref,
        so: usize,
        dst: Ref,
        do_: usize,
        n: usize,
    ) {
        if n == 0 {
            return;
        }
        // Both ends checked: the first and the last byte of each range.
        let from = self.at::<u8>(src, so);
        self.at::<u8>(src, so + n - 1);
        let to = self.at::<u8>(dst, do_);
        self.at::<u8>(dst, do_ + n - 1);
        // SAFETY: `at` checked that both ranges lie inside the allocated
        // block; ptr::copy allows them to overlap, and no Rust reference
        // into the heap exists.
        unsafe { std::ptr::copy(from, to, n) }
    }
}

impl Heap {
    /// A copy of `n` bytes at `r + off` (JNI's Get...ArrayElements).
    pub fn bytes(&self, r: Ref, off: usize, n: usize) -> Vec<u8> {
        let mut out = vec![0; n];
        if n > 0 {
            let from = self.raw(r, off, n);
            // SAFETY: `raw` checked that all n bytes are inside the
            // block; `out` is a separate allocation of n bytes.
            unsafe { std::ptr::copy_nonoverlapping(from, out.as_mut_ptr(), n) }
        }
        out
    }

    /// Writes `b` at `r + off` (JNI's Release...ArrayElements).
    pub fn put_bytes(&mut self, r: Ref, off: usize, b: &[u8]) {
        if !b.is_empty() {
            let to = self.raw(r, off, b.len());
            // SAFETY: as in `bytes`, the other way; `&mut self` means no
            // other access to the heap is in progress.
            unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), to, b.len()) }
        }
    }

    /// The address of `n` bytes at `r + off`, for C code to read and
    /// write directly (JNI's GetPrimitiveArrayCritical). Both ends are
    /// checked like every other access; what C does with the pointer is
    /// the JNI module's to argue (jni.rs).
    pub fn raw(&self, r: Ref, off: usize, n: usize) -> *mut u8 {
        if n > 0 {
            self.at::<u8>(r, off + n - 1);
        }
        self.at::<u8>(r, off)
    }
}

impl Drop for Heap {
    fn drop(&mut self) {
        let layout = Layout::from_size_align(self.size, 8).expect("layout");
        // SAFETY: `base` came from alloc_zeroed with this same layout, and
        // is freed only here, once.
        unsafe { alloc::dealloc(self.base.as_ptr(), layout) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bump_allocation_is_aligned_and_zeroed() {
        let mut h = Heap::new(64, 64);
        let a = h.alloc(12).unwrap();
        let b = h.alloc(1).unwrap();
        assert_eq!((a, b), (8, 24)); // 12 rounds up to 16
        assert_eq!(h.get::<i64>(a, 0), 0);
        h.put::<i32>(a, 4, -5);
        assert_eq!(h.get::<i32>(a, 4), -5);
        h.put::<f64>(b, 0, 2.5);
        assert_eq!(h.get::<f64>(b, 0), 2.5);
    }

    #[test]
    fn a_full_heap_says_so() {
        let mut h = Heap::new(64, 64);
        assert_eq!(h.alloc(48), Some(8));
        assert_eq!(h.alloc(16), None); // 56 used, 8 left
        assert_eq!(h.alloc(8), Some(56));
        assert_eq!(h.alloc(1), None);
        assert_eq!(h.count, 2);
    }

    #[test]
    #[should_panic(expected = "outside")]
    fn reading_past_the_allocated_part_panics() {
        let mut h = Heap::new(64, 64);
        let a = h.alloc(8).unwrap();
        h.get::<i64>(a, 4);
    }

    #[test]
    #[should_panic(expected = "outside")]
    fn reading_through_null_panics() {
        let h = Heap::new(64, 64);
        h.get::<u8>(0, 0);
    }

    /// Blocks of 16 bytes whose class word is 1, the size the walk needs.
    fn sixteen(_: &Heap, _: Ref) -> usize {
        16
    }

    fn object(h: &mut Heap) -> Ref {
        let r = h.alloc(16).unwrap();
        h.put::<u32>(r, 4, 1);
        r
    }

    #[test]
    fn a_sweep_frees_unmarked_objects_and_merges_neighbours() {
        let mut h = Heap::new(1024, 1024);
        let [a, b, c, d] = [0; 4].map(|_| object(&mut h));
        h.mark(a);
        h.mark(d);
        assert_eq!(h.sweep(&sixteen, false), 2);
        // b and c are one free chunk of 32 bytes now.
        assert_eq!((h.get::<u32>(b, 0), h.get::<u32>(b, 4)), (32, FREE));
        assert_eq!(h.used(), 8 + 32);
        // The marks are cleared; a 32-byte object takes the chunk,
        // zeroed, and a 16-byte one goes above d.
        assert!(h.mark(a));
        assert_eq!(h.alloc(32), Some(b));
        assert_eq!(h.get::<u32>(b, 4), 0);
        let _ = c;
        assert_eq!(h.alloc(16), Some(d + 16));
    }

    #[test]
    fn garbage_at_the_top_goes_back_to_the_bump_region() {
        let mut h = Heap::new(1024, 1024);
        let a = object(&mut h);
        let _b = object(&mut h);
        h.mark(a);
        h.sweep(&sixteen, false);
        assert_eq!(h.used(), 8 + 16);
        assert_eq!(h.alloc(16), Some(a + 16));
    }

    #[test]
    fn a_larger_chunk_is_split() {
        let mut h = Heap::new(1024, 1024);
        let a = object(&mut h);
        let _ = [0; 3].map(|_| object(&mut h));
        let e = object(&mut h);
        h.mark(e);
        h.sweep(&sixteen, false);
        assert_eq!(h.alloc(24), Some(a));
        // The 40 bytes left are a free chunk the walk can read.
        assert_eq!(h.get::<u32>(a + 24, 0), 40);
        assert_eq!(h.get::<u32>(a + 24, 4), FREE);
    }

    #[test]
    fn the_capacity_grows_up_to_the_maximum() {
        let mut h = Heap::new(64, 256);
        assert_eq!(h.alloc(64), None);
        assert!(h.grow(64));
        assert!(h.alloc(64).is_some());
        assert!(!h.grow(1024));
    }
}
