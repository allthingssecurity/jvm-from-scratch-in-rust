//! The Java heap: one block of memory in two generations (chapter 14).
//! The young generation, at the bottom, is eden, where new objects are
//! allocated by bumping a pointer, and two survivor spaces that the
//! collector copies live objects between (gc.rs). The old generation,
//! above it, is chapter 13's heap: objects allocated from lists of free
//! chunks or by bumping `top`, never moved, freed by a sweep.
//!
//! This is cortado's first module with `unsafe` code. The heap is raw
//! memory on purpose: the collector moves objects in it, threads share
//! it (chapter 15), and from chapter 16 on, machine code we generate will
//! read and write it directly. Rust's borrow rules cannot describe memory
//! that all of those touch, so the rest of the VM never holds a Rust
//! reference into the heap: it holds a `Ref`, an offset, and reads and
//! writes through `get` and `put`, which check the offset against the
//! block.
//!
//! Since chapter 15 several threads read and write the heap at once, and
//! a Java program may race on a field without any lock. In Rust two
//! threads that touch the same memory without synchronization, one of
//! them writing, are undefined behaviour unless both use atomic
//! operations. So every access is an atomic load or store: Relaxed for
//! Java's plain fields, which compiles to an ordinary `mov` on x86-64,
//! SeqCst for volatile ones (`get_volatile`, `put_volatile`, `cas`). The
//! heap's own bookkeeping (where eden ends, the old generation's free
//! lists) is behind atomics and a mutex, so every method takes `&self`.
//!
//! Two side tables describe the old generation for the collector. The
//! card table has a byte for every 512 bytes of heap; a reference store
//! into an object marks the card of the object's header dirty (the write
//! barrier, `put_ref`), so a young collection need only look at the old
//! objects on dirty cards to find references into the young generation.
//! The start bitmap has a bit for every 8 bytes, set where a block (an
//! object, a free chunk, a block of statics) of the old generation
//! starts: a card's 64 bits are one word of it.
#![allow(unsafe_code)]

use std::alloc::{self, Layout};
use std::ptr::NonNull;
use std::sync::atomic::{
    AtomicU8, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering,
};
use std::sync::{Mutex, MutexGuard};

/// A reference to an object: its byte offset from the start of the heap,
/// 0 for null. 32 bits, so a heap holds at most 4 GB (HotSpot's
/// compressed references reach 32 GB by also shifting by 3).
pub type Ref = u32;

/// Offsets 0 to 7 are never allocated, so no object has offset 0.
const FIRST: usize = 8;

/// The largest heap a 32-bit offset can address.
pub const MAX_SIZE: usize = 1 << 32;

/// The mark word of an object (chapter 14's layout, HotSpot's 32-bit
/// one, markWord.hpp:38-40):
///
/// ```text
///  31                        7 6     3   2   1  0
///  +---------------------------+-------+---+-----+
///  | identity hash (25 bits)   |  age  | m | lock|
///  +---------------------------+-------+---+-----+
/// ```
///
/// `m`, the mark bit, says that a full collection reached the object;
/// `age` counts the young collections it survived; the two lock bits
/// are chapter 15's (monitor.rs).
pub const MARKED: u32 = 1 << 2;
pub const AGE_SHIFT: u32 = 3;
pub const AGE_MASK: u32 = 0xf << AGE_SHIFT;
pub const HASH_SHIFT: u32 = 7;

/// The class word of a free chunk, whose size is in its mark word.
pub const FREE: u32 = u32::MAX;
/// The class word of a block of static fields (chapter 5's statics, given
/// a header in chapter 13 so the heap can be walked); size in the mark.
pub const STATICS: u32 = u32::MAX - 1;
/// The class word of an object the young collection copied; the mark
/// word holds where it went.
pub const FORWARDED: u32 = u32::MAX - 2;

/// `-Xjmm:release` (chapter 15's experiment): volatile stores without
/// the StoreLoad barrier.
pub static WEAK_VOLATILE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Free chunks up to this size are kept in one list per size.
const SMALL: usize = 256;

/// A card covers 2^9 = 512 bytes (HotSpot's GCCardSizeInBytes).
pub const CARD_SHIFT: usize = 9;
/// HotSpot's card values (cardTable.hpp:68-70).
pub const CLEAN: u8 = 0xff;
pub const DIRTY: u8 = 0;

/// The young generation's spaces are this aligned (HotSpot's
/// GenAlignment, 64 KB on Linux).
const ALIGN: usize = 64 << 10;

/// A space allocated by bumping `top` from `start` to `end`.
#[derive(Debug, Default)]
pub struct Space {
    pub start: usize,
    pub end: usize,
    top: AtomicUsize,
}

impl Space {
    fn new(start: usize, end: usize) -> Space {
        Space {
            start,
            end,
            top: AtomicUsize::new(start),
        }
    }

    pub fn top(&self) -> usize {
        self.top.load(Ordering::Acquire)
    }

    pub fn used(&self) -> usize {
        self.top() - self.start
    }

    pub fn room(&self) -> usize {
        self.end - self.top()
    }

    pub fn capacity(&self) -> usize {
        self.end - self.start
    }

    /// `n` bytes from this space, at most `want` and at least `n`; the
    /// start and the end of what it got. A compare-and-swap, so that two
    /// threads never get the same bytes.
    fn bump(&self, n: usize, want: usize) -> Option<(usize, usize)> {
        let mut top = self.top();
        loop {
            if n > self.end - top {
                return None;
            }
            let end = (top + want.max(n)).min(self.end);
            match self.top.compare_exchange_weak(
                top,
                end,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some((top, end)),
                Err(t) => top = t,
            }
        }
    }

    fn reset(&self) {
        self.top.store(self.start, Ordering::Release);
    }
}

/// The old generation's bookkeeping, which only the thread holding its
/// lock changes.
struct Old {
    /// Above this, memory has never been used and is still zero.
    clean: usize,
    /// Free chunks of 8, 16, ... 256 bytes, by size; larger ones apart.
    small: Vec<Vec<Ref>>,
    large: Vec<(Ref, usize)>,
    /// Bytes in free chunks.
    free: usize,
}

pub struct Heap {
    base: NonNull<u8>,
    /// The memory reserved: -Xmx.
    size: usize,
    /// The young generation: eden, and the two survivor spaces; `from`
    /// is the one that holds objects, `1 - from` the empty one.
    pub eden: Space,
    survivors: [Space; 2],
    from: AtomicUsize,
    /// Where the old generation starts: the end of the young one.
    old_start: usize,
    /// The end of what the old generation may use now; the collector
    /// grows and shrinks it.
    capacity: AtomicUsize,
    /// The next byte of the old generation never handed out: below it is
    /// an object, a free chunk or a block of statics. Every access checks
    /// against it.
    top: AtomicUsize,
    old: Mutex<Old>,
    /// One byte per card of the whole heap (only old cards are used).
    cards: Box<[AtomicU8]>,
    /// One bit per 8 bytes: where old blocks start.
    starts: Box<[AtomicU64]>,
    /// Objects and arrays allocated so far, for `-Xtrace:heap`.
    count: AtomicU64,
}

// SAFETY: the block behind `base` is only read and written through
// atomic operations (`get`, `put` and the rest below), or, for zeroing
// and filling, while no other thread can reach the bytes (a chunk being
// handed out, the world stopped for a collection); everything else in
// Heap is atomics and a Mutex. So sharing a Heap between threads cannot
// make two of them race on memory in Rust's sense.
unsafe impl Send for Heap {}
// SAFETY: as for Send.
unsafe impl Sync for Heap {}

/// The types a heap location can hold: Java's primitive types and
/// references, as fixed-size integers and floats. Every bit pattern is a
/// valid value of each, which `get` relies on. (Not `bool`: a boolean is
/// stored as a byte.) Each moves through the heap as its bits, in an
/// atomic of its size.
pub trait Prim: Copy + private::Sealed {
    #[doc(hidden)]
    fn to_bits(self) -> u64;
    #[doc(hidden)]
    fn from_bits(b: u64) -> Self;
}

mod private {
    pub trait Sealed {}
}

macro_rules! prim {
    ($($t:ty => $u:ty),*) => {
        $(
            impl private::Sealed for $t {}
            impl Prim for $t {
                fn to_bits(self) -> u64 {
                    self as $u as u64
                }
                fn from_bits(b: u64) -> $t {
                    b as $u as $t
                }
            }
        )*
    };
}
prim!(u8 => u8, i8 => u8, u16 => u16, i16 => u16, u32 => u32, i32 => u32,
      i64 => u64);

impl private::Sealed for f32 {}
impl Prim for f32 {
    fn to_bits(self) -> u64 {
        u64::from(f32::to_bits(self))
    }
    fn from_bits(b: u64) -> f32 {
        f32::from_bits(b as u32)
    }
}

impl private::Sealed for f64 {}
impl Prim for f64 {
    fn to_bits(self) -> u64 {
        f64::to_bits(self)
    }
    fn from_bits(b: u64) -> f64 {
        f64::from_bits(b)
    }
}

/// Loads `n` bytes at `p` as one atomic, or byte by byte if `p` is not
/// aligned to `n` (an Unsafe access in the middle of a byte[], which Java
/// does not promise is atomic either).
///
/// # Safety
/// `p` must point to `n` bytes inside the heap's block.
#[inline(always)]
unsafe fn load(p: *mut u8, n: usize, o: Ordering) -> u64 {
    // SAFETY: by the caller's promise the bytes are in the block, which
    // lives as long as the Heap; each branch checks the alignment its
    // atomic type needs, and every access to the block is atomic.
    unsafe {
        if (p as usize).is_multiple_of(n) {
            match n {
                1 => u64::from(AtomicU8::from_ptr(p).load(o)),
                2 => u64::from(AtomicU16::from_ptr(p.cast()).load(o)),
                4 => u64::from(AtomicU32::from_ptr(p.cast()).load(o)),
                _ => AtomicU64::from_ptr(p.cast()).load(o),
            }
        } else {
            let mut v = 0u64;
            for i in 0..n {
                let b = AtomicU8::from_ptr(p.add(i)).load(o);
                v |= u64::from(b) << (8 * i);
            }
            v
        }
    }
}

/// Stores the low `n` bytes of `v` at `p`, as `load` reads them.
///
/// # Safety
/// As for `load`.
#[inline(always)]
unsafe fn store(p: *mut u8, n: usize, v: u64, o: Ordering) {
    // SAFETY: as in `load`.
    unsafe {
        if (p as usize).is_multiple_of(n) {
            match n {
                1 => AtomicU8::from_ptr(p).store(v as u8, o),
                2 => AtomicU16::from_ptr(p.cast()).store(v as u16, o),
                4 => AtomicU32::from_ptr(p.cast()).store(v as u32, o),
                _ => AtomicU64::from_ptr(p.cast()).store(v, o),
            }
        } else {
            for i in 0..n {
                AtomicU8::from_ptr(p.add(i)).store((v >> (8 * i)) as u8, o);
            }
        }
    }
}

impl Heap {
    /// A heap of at most `size` bytes, `initial` of them usable at
    /// first, all zero. A third of `initial` is the young generation
    /// (HotSpot's NewRatio=2), eight tenths of that eden and a tenth each
    /// survivor space (SurvivorRatio=8); a heap too small for that has
    /// no young generation, and everything is allocated old.
    pub fn new(initial: usize, size: usize) -> Heap {
        assert!((64..=MAX_SIZE).contains(&size), "heap size {size}");
        let layout = Layout::from_size_align(size, 8).expect("heap layout");
        // SAFETY: the layout's size is at least 64, not zero.
        let p = unsafe { alloc::alloc_zeroed(layout) };
        let base = NonNull::new(p)
            .unwrap_or_else(|| alloc::handle_alloc_error(layout));
        let initial = initial.clamp(FIRST, size);
        let young = (initial / 3) / ALIGN * ALIGN;
        let (eden, from, to, old_start) = if young >= 3 * ALIGN {
            let survivor = (young / 10 / ALIGN * ALIGN).max(ALIGN);
            let eden_end = young - 2 * survivor;
            (
                Space::new(FIRST, eden_end),
                Space::new(eden_end, eden_end + survivor),
                Space::new(eden_end + survivor, young),
                young,
            )
        } else {
            (Space::default(), Space::default(), Space::default(), FIRST)
        };
        let cards = (size >> CARD_SHIFT) + 1;
        Heap {
            base,
            size,
            eden,
            survivors: [from, to],
            from: AtomicUsize::new(0),
            old_start,
            capacity: AtomicUsize::new(initial.max(old_start + FIRST)),
            top: AtomicUsize::new(old_start),
            old: Mutex::new(Old {
                clean: old_start,
                small: vec![Vec::new(); SMALL / 8 + 1],
                large: Vec::new(),
                free: 0,
            }),
            cards: (0..cards).map(|_| AtomicU8::new(CLEAN)).collect(),
            starts: (0..cards).map(|_| AtomicU64::new(0)).collect(),
            count: AtomicU64::new(0),
        }
    }

    fn old(&self) -> MutexGuard<'_, Old> {
        self.old.lock().expect("the old generation's lock")
    }

    /// The survivor space that holds the survivors of the last young
    /// collection.
    pub fn from(&self) -> &Space {
        &self.survivors[self.from.load(Ordering::Acquire)]
    }

    /// The empty one, which the next young collection copies to.
    pub fn to(&self) -> &Space {
        &self.survivors[1 - self.from.load(Ordering::Acquire)]
    }

    /// Where the heap starts (chapter 16): compiled code reads and writes
    /// fields at this address plus a reference plus an offset, without
    /// the checks `get` and `put` make. The block never moves.
    pub(crate) fn base_addr(&self) -> usize {
        self.base.as_ptr() as usize
    }

    /// Where the card table starts (chapter 16): compiled code marks the
    /// card of reference `r` at this address plus `r >> CARD_SHIFT`.
    /// The table is allocated once and never moves.
    pub(crate) fn cards_addr(&self) -> usize {
        self.cards.as_ptr() as usize
    }

    /// The most the heap may grow to (-Xmx).
    pub fn size(&self) -> usize {
        self.size
    }

    /// Objects and arrays allocated so far.
    pub fn count(&self) -> u64 {
        self.count.load(Ordering::Relaxed)
    }

    /// What the heap may use now: eden, one survivor space (the other
    /// is always empty between collections) and the old generation's
    /// capacity, as HotSpot counts it for Runtime.totalMemory().
    pub fn capacity(&self) -> usize {
        self.eden.capacity() + self.from().capacity() + self.old_capacity()
    }

    /// What is in use: eden, the survivor space, the old generation.
    pub fn used(&self) -> usize {
        self.eden.used() + self.from().used() + self.old_used()
    }

    /// The old generation's capacity and use.
    pub fn old_capacity(&self) -> usize {
        self.capacity.load(Ordering::Acquire) - self.old_start
    }

    pub fn old_used(&self) -> usize {
        self.old_top() - self.old_start - self.old().free
    }

    /// Where the old generation starts and where its blocks end.
    pub fn old_start(&self) -> usize {
        self.old_start
    }

    pub fn old_top(&self) -> usize {
        self.top.load(Ordering::Acquire)
    }

    /// What is left above `top` within the capacity.
    pub fn room(&self) -> usize {
        self.capacity
            .load(Ordering::Acquire)
            .saturating_sub(self.old_top())
    }

    /// What the old generation could take in one piece, growing to
    /// -Xmx: everything above `top`.
    pub fn old_contiguous(&self) -> usize {
        self.size - self.old_top()
    }

    /// Whether `r` is in the young generation.
    #[inline(always)]
    pub fn is_young(&self, r: Ref) -> bool {
        (r as usize) < self.old_start
    }

    /// Whether `r` is in the survivor space being copied to.
    #[inline(always)]
    pub fn in_to(&self, r: Ref) -> bool {
        let to = self.to();
        (to.start..to.end).contains(&(r as usize))
    }

    /// Whether a free chunk can take `bytes`.
    pub fn has_free(&self, bytes: usize) -> bool {
        let n = bytes.next_multiple_of(8).max(8);
        let o = self.old();
        let small =
            n <= SMALL && (n / 8..=SMALL / 8).any(|k| !o.small[k].is_empty());
        small || o.large.iter().any(|&(_, s)| s >= n)
    }

    /// What the old generation can take for certain, in its free chunks
    /// and above `top` up to -Xmx, of objects of at most `largest`
    /// bytes. An object fails to fit only when every chunk, and the room
    /// above `top`, has less left than it; so each may waste up to
    /// `largest - 8` bytes and counts that much less.
    pub fn promotable(&self, largest: usize) -> usize {
        let waste = largest.next_multiple_of(8).saturating_sub(8);
        let o = self.old();
        let small: usize = (o.small.iter().enumerate())
            .map(|(k, l)| l.len() * (k * 8).saturating_sub(waste))
            .sum();
        let large: usize =
            o.large.iter().map(|&(_, s)| s.saturating_sub(waste)).sum();
        small + large + self.old_contiguous().saturating_sub(waste)
    }

    /// Sets the old generation's capacity (as an amount, not an end),
    /// between what is in use up to `top` and -Xmx.
    pub fn set_old_capacity(&self, c: usize) {
        let end = (self.old_start + c).next_multiple_of(8);
        let end = end.clamp(self.old_top(), self.size);
        self.capacity.store(end, Ordering::Release);
    }

    /// Grows the capacity so that `bytes` more fit, if -Xmx allows:
    /// HotSpot too expands its heap before it gives up on an allocation.
    pub fn grow(&self, bytes: usize) -> bool {
        let _o = self.old();
        let want = self.old_top() + bytes.next_multiple_of(8);
        if want > self.size {
            return false;
        }
        let cap = self.capacity.load(Ordering::Acquire);
        let more = ((cap - self.old_start) / 4).max(want.saturating_sub(cap));
        self.capacity
            .store((cap + more).min(self.size), Ordering::Release);
        true
    }

    /// `bytes` of zeroed memory in eden, or None if eden is full (the
    /// unit tests; the VM allocates from a thread's TLAB, `tlab`).
    #[cfg(test)]
    pub fn alloc_young(&self, bytes: usize) -> Option<Ref> {
        let n = bytes.checked_next_multiple_of(8)?.max(8);
        let (r, _) = self.eden.bump(n, n)?;
        self.zero(r as Ref, n);
        self.count.fetch_add(1, Ordering::Relaxed);
        Some(r as Ref)
    }

    /// A thread-local allocation buffer (chapter 15): a piece of eden,
    /// `want` bytes or what is left if that is less, but at least
    /// `bytes`, zeroed, that one thread allocates from by bumping its own
    /// pointer. The start and the end; None if eden cannot give `bytes`.
    pub fn tlab(&self, bytes: usize, want: usize) -> Option<(usize, usize)> {
        let (s, e) = self.eden.bump(bytes, want)?;
        self.zero(s as Ref, e - s);
        Some((s, e))
    }

    /// Counts an object allocated from a TLAB.
    #[inline(always)]
    pub fn counted(&self) {
        self.count.fetch_add(1, Ordering::Relaxed);
    }

    /// Makes `[s, e)`, the unused end of a TLAB, a free chunk, so that
    /// eden can be walked (the collector, at a safepoint).
    pub fn fill_gap(&self, s: usize, e: usize) {
        if e > s {
            self.put::<u32>(s as Ref, 0, (e - s) as u32);
            self.put::<u32>(s as Ref, 4, FREE);
        }
    }

    /// `bytes` in the survivor space the young collection copies to.
    pub fn alloc_to(&self, bytes: usize) -> Option<Ref> {
        let n = bytes.next_multiple_of(8);
        self.to().bump(n, n).map(|(r, _)| r as Ref)
    }

    /// `bytes` of zeroed memory in the old generation, 8-byte aligned,
    /// or None if its capacity is used up. A free chunk of the right
    /// size comes first, then a larger one, split; then the space above
    /// `top`. Memory that held objects before is zeroed here (the
    /// default values of JVMS 2.3 and 2.4); memory above `clean` is zero
    /// already.
    pub fn alloc(&self, bytes: usize) -> Option<Ref> {
        let r = self.alloc_old(bytes, true)?;
        self.count.fetch_add(1, Ordering::Relaxed);
        Some(r)
    }

    /// The same for a copy the collector promotes: not zeroed, since
    /// the copy fills it, and not counted as an allocation.
    pub fn alloc_promoted(&self, bytes: usize) -> Option<Ref> {
        self.alloc_old(bytes, false)
    }

    fn alloc_old(&self, bytes: usize, zero: bool) -> Option<Ref> {
        let n = bytes.checked_next_multiple_of(8)?.max(8);
        let mut o = self.old();
        if let Some(r) = self.take_free(&mut o, n) {
            if zero {
                self.zero(r, n);
            }
            return Some(r);
        }
        let top = self.old_top();
        if n > self.capacity.load(Ordering::Acquire).saturating_sub(top) {
            return None;
        }
        let r = top as Ref;
        self.top.store(top + n, Ordering::Release);
        if zero && (r as usize) < o.clean {
            self.zero(r, n.min(o.clean - r as usize));
        }
        o.clean = o.clean.max(top + n);
        self.set_start(r);
        Some(r)
    }

    /// A free chunk of `n` bytes: from its own list, else the first
    /// larger chunk, whose rest becomes a free chunk again.
    fn take_free(&self, o: &mut Old, n: usize) -> Option<Ref> {
        if n <= SMALL
            && let Some(r) = o.small[n / 8].pop()
        {
            o.free -= n;
            return Some(r);
        }
        let from = (n / 8 + 1).min(SMALL / 8 + 1);
        let small = (from..=SMALL / 8)
            .find(|&k| !o.small[k].is_empty())
            .and_then(|k| o.small[k].pop().map(|r| (r, k * 8)));
        let (r, size) = match small {
            Some(c) => c,
            None => {
                let i = o.large.iter().position(|&(_, s)| s >= n)?;
                o.large.swap_remove(i)
            }
        };
        o.free -= size;
        if size > n {
            self.add_free(o, r + n as Ref, size - n);
        }
        Some(r)
    }

    /// Makes `[r, r + size)` a free chunk: a header the heap walk can
    /// read (its size and the FREE class word) and an entry in a list.
    fn add_free(&self, o: &mut Old, r: Ref, size: usize) {
        self.put::<u32>(r, 0, size as u32);
        self.put::<u32>(r, 4, FREE);
        self.set_start(r);
        if size <= SMALL {
            o.small[size / 8].push(r);
        } else {
            o.large.push((r, size));
        }
        o.free += size;
    }

    /// Zeroes `n` bytes at `r`.
    fn zero(&self, r: Ref, n: usize) {
        self.fill(r, n, 0);
    }

    /// Sets the mark bit of `r`; false if it was set already (the
    /// collector, with the world stopped).
    pub fn mark(&self, r: Ref) -> bool {
        let m = self.get::<u32>(r, 0);
        if m & MARKED != 0 {
            return false;
        }
        self.put::<u32>(r, 0, m | MARKED);
        true
    }

    /// Whether the young object `r` was copied, and where to.
    #[inline(always)]
    pub fn forwardee(&self, r: Ref) -> Option<Ref> {
        (self.get::<u32>(r, 4) == FORWARDED).then(|| self.get::<u32>(r, 0))
    }

    /// Copies the `n` bytes of object `from` to `to` and leaves a
    /// forwarding address behind (the young collection).
    pub fn forward(&self, from: Ref, to: Ref, n: usize) {
        self.copy(from, 0, to, 0, n);
        self.put::<u32>(from, 0, to);
        self.put::<u32>(from, 4, FORWARDED);
    }

    // The card table.

    /// The write barrier: a reference `v` is stored at `r + off`, so the
    /// card of `r`'s header is dirty. Every reference store into an
    /// object goes through here (Hölzle's two-instruction barrier, as
    /// HotSpot's CardTableBarrierSet does, but on the object's card).
    #[inline(always)]
    pub fn put_ref(&self, r: Ref, off: usize, v: Ref) {
        self.put::<u32>(r, off, v);
        self.cards[r as usize >> CARD_SHIFT].store(DIRTY, Ordering::Relaxed);
    }

    /// Marks the card of `r` dirty.
    #[inline(always)]
    pub fn dirty(&self, r: Ref) {
        self.cards[r as usize >> CARD_SHIFT].store(DIRTY, Ordering::Relaxed);
    }

    pub fn is_dirty(&self, r: Ref) -> bool {
        self.cards[r as usize >> CARD_SHIFT].load(Ordering::Relaxed) == DIRTY
    }

    /// The dirty cards of the old generation, cleaned: the young
    /// collection scans them and dirties again what still needs it.
    pub fn take_dirty_cards(&self) -> Vec<usize> {
        let first = self.old_start >> CARD_SHIFT;
        let last = (self.old_top() + (1 << CARD_SHIFT) - 1) >> CARD_SHIFT;
        let mut out = Vec::new();
        for c in first..last.min(self.cards.len()) {
            if self.cards[c].swap(CLEAN, Ordering::Relaxed) == DIRTY {
                out.push(c);
            }
        }
        // Cards of the young generation are never read; stores into
        // young objects dirty them, and they are reset here.
        for c in &self.cards[..first] {
            c.store(CLEAN, Ordering::Relaxed);
        }
        out
    }

    /// Every card clean (a full collection recomputes them).
    pub fn clean_cards(&self) {
        for c in self.cards.iter() {
            c.store(CLEAN, Ordering::Relaxed);
        }
    }

    /// The old blocks that start in card `c`, in address order.
    pub fn blocks_in_card(&self, c: usize) -> impl Iterator<Item = Ref> {
        let mut bits = self.starts[c].load(Ordering::Relaxed);
        std::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let i = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            Some(((c << CARD_SHIFT) + 8 * i) as Ref)
        })
    }

    fn set_start(&self, r: Ref) {
        let w = r as usize / 8;
        self.starts[w / 64].fetch_or(1 << (w % 64), Ordering::Relaxed);
    }

    /// Whether an old block starts at `r`.
    pub fn is_old_start(&self, r: Ref) -> bool {
        let w = r as usize / 8;
        !self.is_young(r)
            && (r as usize) < self.old_top()
            && self.starts[w / 64].load(Ordering::Relaxed) & (1 << (w % 64))
                != 0
    }

    /// Calls `f` with every block of the old generation, in address
    /// order: its offset, class word and size. `size_of` says how big an
    /// object is; free chunks and statics carry their size in their
    /// mark word.
    pub fn walk(
        &self,
        size_of: &dyn Fn(&Heap, Ref) -> usize,
        f: impl FnMut(Ref, u32, usize),
    ) {
        self.walk_range(self.old_start, self.old_top(), size_of, f);
    }

    /// The same for the objects of eden and the survivor space.
    pub fn walk_young(
        &self,
        size_of: &dyn Fn(&Heap, Ref) -> usize,
        mut f: impl FnMut(Ref, u32, usize),
    ) {
        for s in [&self.eden, self.from()] {
            self.walk_range(s.start, s.top(), size_of, &mut f);
        }
    }

    fn walk_range(
        &self,
        from: usize,
        to: usize,
        size_of: &dyn Fn(&Heap, Ref) -> usize,
        mut f: impl FnMut(Ref, u32, usize),
    ) {
        let mut at = from;
        while at < to {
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

    /// After a young collection: the survivor spaces change roles and
    /// eden is empty. With `zap`, what was left behind is filled with
    /// 0xff, so that a reference the collector missed finds a class
    /// word no class has.
    pub fn flip(&self, zap: bool) {
        if zap {
            for s in [&self.eden, self.from()] {
                self.fill(s.start as Ref, s.used(), 0xff);
            }
        }
        self.eden.reset();
        self.from().reset();
        self.from.fetch_xor(1, Ordering::AcqRel);
    }

    /// The sweep of the old generation (chapters 13 and 14): every
    /// object without its mark bit is garbage. Runs of garbage and free
    /// chunks next to each other become one free chunk; a run that ends
    /// at `top` gives its space back to the bump region. Marks are
    /// cleared for the next cycle, and the start bitmap is made again.
    /// With `zap`, freed memory is filled with 0xff. Returns the number
    /// of objects freed.
    pub fn sweep(
        &self,
        size_of: &dyn Fn(&Heap, Ref) -> usize,
        zap: bool,
    ) -> usize {
        let mut o = self.old();
        for l in o.small.iter_mut() {
            l.clear();
        }
        o.large.clear();
        o.free = 0;
        let top = self.old_top();
        let (w0, w1) = (self.old_start / 8 / 64, top / 8 / 64 + 1);
        for w in &self.starts[w0..w1.min(self.starts.len())] {
            w.store(0, Ordering::Relaxed);
        }
        let mut freed = 0;
        // A run of garbage and free chunks: where it starts, its size.
        let mut run: Option<(Ref, usize)> = None;
        let mut at = self.old_start;
        while at < top {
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
                self.set_start(r);
                if let Some((s, n)) = run.take() {
                    self.free_run(&mut o, s, n, zap);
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
            if s as usize + n == top {
                if zap {
                    self.fill(s, n, 0xff);
                }
                self.top.store(s as usize, Ordering::Release);
            } else {
                self.free_run(&mut o, s, n, zap);
            }
        }
        freed
    }

    fn free_run(&self, o: &mut Old, s: Ref, n: usize, zap: bool) {
        if zap {
            self.fill(s, n, 0xff);
        }
        self.add_free(o, s, n);
    }

    /// Fills `n` bytes at `r` with `v`: memory being handed out, or
    /// left behind by a collection, which no other thread reaches.
    fn fill(&self, r: Ref, n: usize, v: u8) {
        if n == 0 {
            return;
        }
        let p = self.raw(r, 0, n);
        // SAFETY: `raw` checked that all n bytes lie inside the block;
        // no other thread can reach them now (see the method's comment),
        // so a plain write races with nothing.
        unsafe { std::ptr::write_bytes(p, v, n) }
    }

    /// The address of `r + off`, for a value of type T, if all its bytes
    /// lie inside the heap below the old generation's top. Every access
    /// goes through this check, so no reference and offset can reach
    /// outside the block, whatever the bytecode did: a bad one is a Rust
    /// panic, not a stray write.
    #[inline(always)]
    fn at<T>(&self, r: Ref, off: usize) -> *mut u8 {
        let a = r as usize + off;
        let end = a + size_of::<T>();
        let top = self.top.load(Ordering::Relaxed);
        assert!(
            a >= FIRST && end <= top,
            "heap access at {a}..{end} outside 8..{top}"
        );
        // SAFETY: a < top <= size, so the result points inside the block
        // `new` allocated, which `add` requires.
        unsafe { self.base.as_ptr().add(a) }
    }

    /// Reads the T at `r + off`: a plain Java access, an atomic load
    /// with no ordering beyond the value's own (Relaxed).
    #[inline(always)]
    pub fn get<T: Prim>(&self, r: Ref, off: usize) -> T {
        let p = self.at::<T>(r, off);
        // SAFETY: `at` checked that all size_of::<T>() bytes are inside
        // the block, which was zeroed when allocated, so they are
        // initialized; any bit pattern is a valid T (Prim).
        T::from_bits(unsafe { load(p, size_of::<T>(), Ordering::Relaxed) })
    }

    /// Writes `v` at `r + off`. A reference goes through `put_ref`.
    #[inline(always)]
    pub fn put<T: Prim>(&self, r: Ref, off: usize, v: T) {
        let p = self.at::<T>(r, off);
        // SAFETY: as for `get`.
        unsafe { store(p, size_of::<T>(), v.to_bits(), Ordering::Relaxed) }
    }

    /// A volatile read (JLS 17.4): sequentially consistent. On x86-64
    /// an ordinary load (chapter 15).
    #[inline(always)]
    pub fn get_volatile<T: Prim>(&self, r: Ref, off: usize) -> T {
        let p = self.at::<T>(r, off);
        // SAFETY: as for `get`.
        T::from_bits(unsafe { load(p, size_of::<T>(), Ordering::SeqCst) })
    }

    /// A volatile write: sequentially consistent, so no later load of
    /// this thread may be done before it. On x86-64 that is `xchg`, the
    /// one barrier x86 needs (StoreLoad). `-Xjmm:release` makes it a
    /// release store, a plain `mov`, to show what goes wrong without it.
    #[inline(always)]
    pub fn put_volatile<T: Prim>(&self, r: Ref, off: usize, v: T) {
        let p = self.at::<T>(r, off);
        let o = if WEAK_VOLATILE.load(Ordering::Relaxed) {
            Ordering::Release
        } else {
            Ordering::SeqCst
        };
        // SAFETY: as for `get`.
        unsafe { store(p, size_of::<T>(), v.to_bits(), o) }
    }

    /// Compare-and-swap of a 4- or 8-byte value (Unsafe's CAS, the mark
    /// word's lock bits): sets `new` if the value is `old`, and returns
    /// what was there. `lock cmpxchg` on x86-64.
    pub fn cas<T: Prim>(&self, r: Ref, off: usize, old: T, new: T) -> T {
        let p = self.at::<T>(r, off);
        let n = size_of::<T>();
        assert!(
            (p as usize).is_multiple_of(n) && (n == 4 || n == 8),
            "a compare-and-swap of {n} bytes at {}",
            r as usize + off
        );
        let o = Ordering::SeqCst;
        let (a, b) = (old.to_bits(), new.to_bits());
        // SAFETY: `at` checked the bytes are in the block and the assert
        // the alignment; every access to the block is atomic.
        let v = unsafe {
            if n == 4 {
                let x = AtomicU32::from_ptr(p.cast());
                let r = x.compare_exchange(a as u32, b as u32, o, o);
                u64::from(r.unwrap_or_else(|v| v))
            } else {
                let x = AtomicU64::from_ptr(p.cast());
                x.compare_exchange(a, b, o, o).unwrap_or_else(|v| v)
            }
        };
        T::from_bits(v)
    }
}

/// Copies `n` bytes from `from` to `to`, which may overlap, in atomic
/// pieces as large as both addresses and `n` allow, in the order that
/// does not overwrite bytes not yet copied.
///
/// # Safety
/// Both ranges must lie inside the heap's block.
unsafe fn copy_atomic(from: *mut u8, to: *mut u8, n: usize) {
    let unit = [8, 4, 2, 1]
        .into_iter()
        .find(|&u| {
            (from as usize).is_multiple_of(u)
                && (to as usize).is_multiple_of(u)
                && n.is_multiple_of(u)
        })
        .unwrap_or(1);
    let o = Ordering::Relaxed;
    let backward = (to as usize) > (from as usize);
    let count = n / unit;
    for k in 0..count {
        let i = if backward { count - 1 - k } else { k } * unit;
        // SAFETY: by the caller's promise both ranges are in the block;
        // i + unit <= n, and the unit divides both addresses.
        unsafe {
            let v = load(from.add(i), unit, o);
            store(to.add(i), unit, v, o);
        }
    }
}

impl Heap {
    /// Copies `n` bytes from `src + so` to `dst + do_`, which may
    /// overlap (System.arraycopy within one array, Object.clone). The
    /// copy may carry references, so `dst`'s card is dirty.
    pub fn copy(&self, src: Ref, so: usize, dst: Ref, do_: usize, n: usize) {
        if n == 0 {
            return;
        }
        // Both ends checked: the first and the last byte of each range.
        let from = self.at::<u8>(src, so);
        self.at::<u8>(src, so + n - 1);
        let to = self.at::<u8>(dst, do_);
        self.at::<u8>(dst, do_ + n - 1);
        // SAFETY: `at` checked that both ranges lie inside the block.
        unsafe { copy_atomic(from, to, n) }
        self.dirty(dst);
    }

    /// A copy of `n` bytes at `r + off` (JNI's Get...ArrayElements), read
    /// eight bytes at a time where they are aligned.
    pub fn bytes(&self, r: Ref, off: usize, n: usize) -> Vec<u8> {
        let mut out = vec![0u8; n];
        if n == 0 {
            return out;
        }
        let p = self.raw(r, off, n);
        let mut i = 0;
        while i < n {
            let w = if (p as usize + i).is_multiple_of(8) && i + 8 <= n {
                8
            } else {
                1
            };
            // SAFETY: `raw` checked that all n bytes are in the block.
            let v = unsafe { load(p.add(i), w, Ordering::Relaxed) };
            out[i..i + w].copy_from_slice(&v.to_le_bytes()[..w]);
            i += w;
        }
        out
    }

    /// Writes `b` at `r + off` (JNI's Release...ArrayElements).
    pub fn put_bytes(&self, r: Ref, off: usize, b: &[u8]) {
        let n = b.len();
        if n == 0 {
            return;
        }
        let p = self.raw(r, off, n);
        let mut i = 0;
        while i < n {
            let w = if (p as usize + i).is_multiple_of(8) && i + 8 <= n {
                8
            } else {
                1
            };
            let mut v = [0u8; 8];
            v[..w].copy_from_slice(&b[i..i + w]);
            // SAFETY: `raw` checked that all n bytes are in the block.
            unsafe {
                store(p.add(i), w, u64::from_le_bytes(v), Ordering::Relaxed)
            };
            i += w;
        }
    }

    /// The address of `n` bytes at `r + off`, for C code to read and
    /// write directly (JNI's GetPrimitiveArrayCritical). Both ends are
    /// checked like every other access; what C does with the pointer is
    /// the JNI module's to argue (jni.rs), and the collector does not
    /// run, so nothing moves, until C releases it (gc.rs).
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
        let h = Heap::new(64, 64);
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
        let h = Heap::new(64, 64);
        assert_eq!(h.alloc(48), Some(8));
        assert_eq!(h.alloc(16), None); // 56 used, 8 left
        assert_eq!(h.alloc(8), Some(56));
        assert_eq!(h.alloc(1), None);
        assert_eq!(h.count(), 2);
    }

    #[test]
    #[should_panic(expected = "outside")]
    fn reading_past_the_allocated_part_panics() {
        let h = Heap::new(64, 64);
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

    fn object(h: &Heap) -> Ref {
        let r = h.alloc(16).unwrap();
        h.put::<u32>(r, 4, 1);
        r
    }

    #[test]
    fn a_sweep_frees_unmarked_objects_and_merges_neighbours() {
        let h = Heap::new(1024, 1024);
        let [a, b, c, d] = [0; 4].map(|_| object(&h));
        h.mark(a);
        h.mark(d);
        assert_eq!(h.sweep(&sixteen, false), 2);
        // b and c are one free chunk of 32 bytes now.
        assert_eq!((h.get::<u32>(b, 0), h.get::<u32>(b, 4)), (32, FREE));
        assert_eq!(h.used(), 32);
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
        let h = Heap::new(1024, 1024);
        let a = object(&h);
        let _b = object(&h);
        h.mark(a);
        h.sweep(&sixteen, false);
        assert_eq!(h.used(), 16);
        assert_eq!(h.alloc(16), Some(a + 16));
    }

    #[test]
    fn a_larger_chunk_is_split() {
        let h = Heap::new(1024, 1024);
        let a = object(&h);
        let _ = [0; 3].map(|_| object(&h));
        let e = object(&h);
        h.mark(e);
        h.sweep(&sixteen, false);
        assert_eq!(h.alloc(24), Some(a));
        // The 40 bytes left are a free chunk the walk can read.
        assert_eq!(h.get::<u32>(a + 24, 0), 40);
        assert_eq!(h.get::<u32>(a + 24, 4), FREE);
    }

    #[test]
    fn free_chunks_count_for_promotion_less_what_they_may_waste() {
        let h = Heap::new(1024, 1024);
        let [a, _, c, _, e] = [0; 5].map(|_| object(&h));
        for r in [a, c, e] {
            h.mark(r);
        }
        h.sweep(&sixteen, false);
        // Two 16-byte chunks, and 936 bytes above top.
        assert_eq!(h.old_contiguous(), 936);
        assert_eq!(h.promotable(8), 16 + 16 + 936);
        assert_eq!(h.promotable(16), 8 + 8 + 928);
        assert_eq!(h.promotable(1024), 0);
    }

    #[test]
    fn the_capacity_grows_up_to_the_maximum() {
        let h = Heap::new(64, 256);
        assert_eq!(h.alloc(64), None);
        assert!(h.grow(64));
        assert!(h.alloc(64).is_some());
        assert!(!h.grow(1024));
    }

    #[test]
    fn generations_have_hotspots_proportions() {
        // -Xms16m: a third young, aligned to 64 KB; survivors a tenth.
        let h = Heap::new(16 << 20, 16 << 20);
        assert_eq!(h.old_start(), 5440 << 10);
        assert_eq!(h.from().capacity(), 512 << 10);
        assert_eq!(h.to().capacity(), 512 << 10);
        assert_eq!(h.eden.end, (5440 - 1024) << 10);
        assert!(h.is_young(h.eden.start as Ref));
        assert!(!h.is_young(h.old_start() as Ref));
    }

    #[test]
    fn the_barrier_dirties_the_objects_card_and_cards_list_starts() {
        let h = Heap::new(3 << 20, 4 << 20);
        let young = h.alloc_young(16).unwrap();
        let a = h.alloc(16).unwrap();
        let b = h.alloc(600).unwrap();
        assert!(h.take_dirty_cards().is_empty());
        h.put_ref(b, 500, young);
        let cards = h.take_dirty_cards();
        assert_eq!(cards, vec![b as usize >> CARD_SHIFT]);
        // a and b start in the same card; the walk finds both.
        let c = a as usize >> CARD_SHIFT;
        let blocks: Vec<Ref> = h.blocks_in_card(c).collect();
        assert_eq!(&blocks[..2], &[a, b]);
        assert!(h.take_dirty_cards().is_empty());
    }

    #[test]
    fn a_forwarded_object_says_where_it_went() {
        let h = Heap::new(3 << 20, 4 << 20);
        let a = h.alloc_young(16).unwrap();
        h.put::<u32>(a, 4, 7);
        h.put::<i32>(a, 8, 42);
        let to = h.alloc_to(16).unwrap();
        h.forward(a, to, 16);
        assert_eq!(h.forwardee(a), Some(to));
        assert_eq!(h.get::<i32>(to, 8), 42);
        assert_eq!(h.forwardee(to), None);
    }
}
