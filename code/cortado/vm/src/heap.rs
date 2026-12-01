//! The Java heap: one block of memory in two generations (chapter 14).
//! The young generation, at the bottom, is eden, where new objects are
//! allocated by bumping a pointer, and two survivor spaces that the
//! collector copies live objects between (gc.rs). The old generation,
//! above it, is chapter 13's heap: objects allocated from lists of free
//! chunks or by bumping `top`, never moved, freed by a sweep.
//!
//! This is cortado's first module with `unsafe` code. The heap is raw
//! memory on purpose: the collector moves objects in it, chapter 15's
//! threads will share it, and from chapter 16 on, machine code we
//! generate will read and write it directly. Rust's borrow rules cannot
//! describe memory that all of those touch, so the rest of the VM never
//! holds a Rust reference into the heap: it holds a `Ref`, an offset, and
//! reads and writes through `get` and `put`, which check the offset
//! against the block.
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
/// are chapter 15's.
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
#[derive(Debug, Clone, Copy, Default)]
pub struct Space {
    pub start: usize,
    pub end: usize,
    pub top: usize,
}

impl Space {
    fn new(start: usize, end: usize) -> Space {
        Space {
            start,
            end,
            top: start,
        }
    }

    pub fn used(&self) -> usize {
        self.top - self.start
    }

    pub fn room(&self) -> usize {
        self.end - self.top
    }

    pub fn capacity(&self) -> usize {
        self.end - self.start
    }

    fn bump(&mut self, n: usize) -> Option<Ref> {
        if n > self.room() {
            return None;
        }
        let r = self.top as Ref;
        self.top += n;
        Some(r)
    }
}

pub struct Heap {
    base: NonNull<u8>,
    /// The memory reserved: -Xmx.
    size: usize,
    /// The young generation: eden, and the survivor space objects are
    /// in (`from`) and the one the next collection copies them to.
    pub eden: Space,
    pub from: Space,
    pub to: Space,
    /// Where the old generation starts: the end of the young one.
    old_start: usize,
    /// The end of what the old generation may use now; the collector
    /// grows and shrinks it.
    capacity: usize,
    /// The next byte of the old generation never handed out: below it is
    /// an object, a free chunk or a block of statics.
    top: usize,
    /// Above this, memory has never been used and is still zero.
    clean: usize,
    /// Free chunks of 8, 16, ... 256 bytes, by size; larger ones apart.
    small: Vec<Vec<Ref>>,
    large: Vec<(Ref, usize)>,
    /// Bytes in free chunks.
    free: usize,
    /// One byte per card of the whole heap (only old cards are used).
    cards: Vec<u8>,
    /// One bit per 8 bytes: where old blocks start.
    starts: Vec<u64>,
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
            from,
            to,
            old_start,
            capacity: initial.max(old_start + FIRST),
            top: old_start,
            clean: old_start,
            small: vec![Vec::new(); SMALL / 8 + 1],
            large: Vec::new(),
            free: 0,
            cards: vec![CLEAN; cards],
            starts: vec![0; cards],
            count: 0,
        }
    }

    /// The most the heap may grow to (-Xmx).
    pub fn size(&self) -> usize {
        self.size
    }

    /// What the heap may use now: eden, one survivor space (the other
    /// is always empty between collections) and the old generation's
    /// capacity, as HotSpot counts it for Runtime.totalMemory().
    pub fn capacity(&self) -> usize {
        self.eden.capacity() + self.from.capacity() + self.old_capacity()
    }

    /// What is in use: eden, the survivor space, the old generation.
    pub fn used(&self) -> usize {
        self.eden.used() + self.from.used() + self.old_used()
    }

    /// The old generation's capacity and use.
    pub fn old_capacity(&self) -> usize {
        self.capacity - self.old_start
    }

    pub fn old_used(&self) -> usize {
        self.top - self.old_start - self.free
    }

    /// Where the old generation starts and where its blocks end.
    pub fn old_start(&self) -> usize {
        self.old_start
    }

    pub fn old_top(&self) -> usize {
        self.top
    }

    /// What is left above `top` within the capacity.
    pub fn room(&self) -> usize {
        self.capacity.saturating_sub(self.top)
    }

    /// What the old generation could take in one piece, growing to
    /// -Xmx: everything above `top`.
    pub fn old_contiguous(&self) -> usize {
        self.size - self.top
    }

    /// Whether `r` is in the young generation.
    #[inline(always)]
    pub fn is_young(&self, r: Ref) -> bool {
        (r as usize) < self.old_start
    }

    /// Whether `r` is in the survivor space being copied to.
    #[inline(always)]
    pub fn in_to(&self, r: Ref) -> bool {
        (self.to.start..self.to.end).contains(&(r as usize))
    }

    /// Whether a free chunk can take `bytes`.
    pub fn has_free(&self, bytes: usize) -> bool {
        let n = bytes.next_multiple_of(8).max(8);
        let small = n <= SMALL
            && (n / 8..=SMALL / 8).any(|k| !self.small[k].is_empty());
        small || self.large.iter().any(|&(_, s)| s >= n)
    }

    /// Sets the old generation's capacity (as an amount, not an end),
    /// between what is in use up to `top` and -Xmx.
    pub fn set_old_capacity(&mut self, c: usize) {
        let end = (self.old_start + c).next_multiple_of(8);
        self.capacity = end.clamp(self.top, self.size);
    }

    /// Grows the capacity so that `bytes` more fit, if -Xmx allows:
    /// HotSpot too expands its heap before it gives up on an allocation.
    pub fn grow(&mut self, bytes: usize) -> bool {
        let want = self.top + bytes.next_multiple_of(8);
        if want > self.size {
            return false;
        }
        let more = (self.old_capacity() / 4).max(want - self.capacity);
        self.capacity = (self.capacity + more).min(self.size);
        true
    }

    /// `bytes` of zeroed memory in eden, or None if eden is full. Eden
    /// is reused after every young collection, so the memory is zeroed
    /// here, as HotSpot zeroes a new object's fields.
    pub fn alloc_young(&mut self, bytes: usize) -> Option<Ref> {
        let n = bytes.checked_next_multiple_of(8)?.max(8);
        let r = self.eden.bump(n)?;
        self.zero(r, n);
        self.count += 1;
        Some(r)
    }

    /// `bytes` in the survivor space the young collection copies to.
    pub fn alloc_to(&mut self, bytes: usize) -> Option<Ref> {
        self.to.bump(bytes.next_multiple_of(8))
    }

    /// `bytes` of zeroed memory in the old generation, 8-byte aligned,
    /// or None if its capacity is used up. A free chunk of the right
    /// size comes first, then a larger one, split; then the space above
    /// `top`. Memory that held objects before is zeroed here (the
    /// default values of JVMS 2.3 and 2.4); memory above `clean` is zero
    /// already.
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
        self.set_start(r);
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
        self.set_start(r);
        if size <= SMALL {
            self.small[size / 8].push(r);
        } else {
            self.large.push((r, size));
        }
        self.free += size;
    }

    /// Zeroes `n` bytes at `r`.
    fn zero(&mut self, r: Ref, n: usize) {
        self.fill(r, n, 0);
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

    /// Whether the young object `r` was copied, and where to.
    #[inline(always)]
    pub fn forwardee(&self, r: Ref) -> Option<Ref> {
        (self.get::<u32>(r, 4) == FORWARDED).then(|| self.get::<u32>(r, 0))
    }

    /// Copies the `n` bytes of object `from` to `to` and leaves a
    /// forwarding address behind (the young collection).
    pub fn forward(&mut self, from: Ref, to: Ref, n: usize) {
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
    pub fn put_ref(&mut self, r: Ref, off: usize, v: Ref) {
        self.put::<u32>(r, off, v);
        self.cards[r as usize >> CARD_SHIFT] = DIRTY;
    }

    /// Marks the card of `r` dirty.
    #[inline(always)]
    pub fn dirty(&mut self, r: Ref) {
        self.cards[r as usize >> CARD_SHIFT] = DIRTY;
    }

    pub fn is_dirty(&self, r: Ref) -> bool {
        self.cards[r as usize >> CARD_SHIFT] == DIRTY
    }

    /// The dirty cards of the old generation, cleaned: the young
    /// collection scans them and dirties again what still needs it.
    pub fn take_dirty_cards(&mut self) -> Vec<usize> {
        let first = self.old_start >> CARD_SHIFT;
        let last = (self.top + (1 << CARD_SHIFT) - 1) >> CARD_SHIFT;
        let mut out = Vec::new();
        for c in first..last.min(self.cards.len()) {
            if self.cards[c] == DIRTY {
                self.cards[c] = CLEAN;
                out.push(c);
            }
        }
        // Cards of the young generation are never read; stores into
        // young objects dirty them, and they are reset here.
        self.cards[..first].fill(CLEAN);
        out
    }

    /// Every card clean (a full collection recomputes them).
    pub fn clean_cards(&mut self) {
        self.cards.fill(CLEAN);
    }

    /// The old blocks that start in card `c`, in address order.
    pub fn blocks_in_card(&self, c: usize) -> impl Iterator<Item = Ref> {
        let mut bits = self.starts[c];
        std::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let i = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            Some(((c << CARD_SHIFT) + 8 * i) as Ref)
        })
    }

    fn set_start(&mut self, r: Ref) {
        let w = r as usize / 8;
        self.starts[w / 64] |= 1 << (w % 64);
    }

    /// Whether an old block starts at `r`.
    pub fn is_old_start(&self, r: Ref) -> bool {
        let w = r as usize / 8;
        !self.is_young(r)
            && (r as usize) < self.top
            && self.starts[w / 64] & (1 << (w % 64)) != 0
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
        self.walk_range(self.old_start, self.top, size_of, f);
    }

    /// The same for the objects of eden and the survivor space.
    pub fn walk_young(
        &self,
        size_of: &dyn Fn(&Heap, Ref) -> usize,
        mut f: impl FnMut(Ref, u32, usize),
    ) {
        for s in [self.eden, self.from] {
            self.walk_range(s.start, s.top, size_of, &mut f);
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
    pub fn flip(&mut self, zap: bool) {
        if zap {
            for s in [self.eden, self.from] {
                self.fill(s.start as Ref, s.used(), 0xff);
            }
        }
        self.eden.top = self.eden.start;
        std::mem::swap(&mut self.from, &mut self.to);
        self.to.top = self.to.start;
    }

    /// The sweep of the old generation (chapters 13 and 14): every
    /// object without its mark bit is garbage. Runs of garbage and free
    /// chunks next to each other become one free chunk; a run that ends
    /// at `top` gives its space back to the bump region. Marks are
    /// cleared for the next cycle, and the start bitmap is made again.
    /// With `zap`, freed memory is filled with 0xff. Returns the number
    /// of objects freed.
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
        let (w0, w1) = (self.old_start / 8 / 64, self.top / 8 / 64 + 1);
        let w1 = w1.min(self.starts.len());
        self.starts[w0..w1].fill(0);
        let mut freed = 0;
        // A run of garbage and free chunks: where it starts, its size.
        let mut run: Option<(Ref, usize)> = None;
        let mut at = self.old_start;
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
                self.set_start(r);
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
        if n == 0 {
            return;
        }
        let p = self.raw(r, 0, n);
        // SAFETY: `raw` checked that all n bytes lie inside the block;
        // `&mut self` means no other access is in progress.
        unsafe { std::ptr::write_bytes(p, v, n) }
    }

    /// The address of `r + off`, for a value of type T, if all its bytes
    /// lie inside the heap below the old generation's top. Every access
    /// goes through this check, so no reference and offset can reach
    /// outside the block, whatever the bytecode did: a bad one is a Rust
    /// panic, not a stray write.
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

    /// Writes `v` at `r + off`. A reference goes through `put_ref`.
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
    /// overlap (System.arraycopy within one array, Object.clone). The
    /// copy may carry references, so `dst`'s card is dirty.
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
        self.dirty(dst);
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
        let mut h = Heap::new(1024, 1024);
        let a = object(&mut h);
        let _b = object(&mut h);
        h.mark(a);
        h.sweep(&sixteen, false);
        assert_eq!(h.used(), 16);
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

    #[test]
    fn generations_have_hotspots_proportions() {
        // -Xms16m: a third young, aligned to 64 KB; survivors a tenth.
        let h = Heap::new(16 << 20, 16 << 20);
        assert_eq!(h.old_start(), 5440 << 10);
        assert_eq!(h.from.capacity(), 512 << 10);
        assert_eq!(h.to.capacity(), 512 << 10);
        assert_eq!(h.eden.end, (5440 - 1024) << 10);
        assert!(h.is_young(h.eden.start as Ref));
        assert!(!h.is_young(h.old_start() as Ref));
    }

    #[test]
    fn the_barrier_dirties_the_objects_card_and_cards_list_starts() {
        let mut h = Heap::new(3 << 20, 4 << 20);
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
        let mut h = Heap::new(3 << 20, 4 << 20);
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
