//! The Java heap: one block of memory, objects allocated in it by bumping
//! a pointer, and nothing ever freed. Chapter 13 adds a collector.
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

pub struct Heap {
    base: NonNull<u8>,
    size: usize,
    /// The next free byte: everything below it is allocated.
    top: usize,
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
    /// A heap of `size` bytes, all zero.
    pub fn new(size: usize) -> Heap {
        assert!((64..=MAX_SIZE).contains(&size), "heap size {size}");
        let layout = Layout::from_size_align(size, 8).expect("heap layout");
        // SAFETY: the layout's size is at least 64, not zero.
        let p = unsafe { alloc::alloc_zeroed(layout) };
        let base = NonNull::new(p)
            .unwrap_or_else(|| alloc::handle_alloc_error(layout));
        Heap {
            base,
            size,
            top: FIRST,
            count: 0,
        }
    }

    pub fn size(&self) -> usize {
        self.size
    }

    /// Bytes allocated so far, the unused first 8 included.
    pub fn used(&self) -> usize {
        self.top
    }

    /// `bytes` of zeroed memory, 8-byte aligned, or None if the heap is
    /// full. Memory is never reused, so it is still zero from `new`: the
    /// default values of JVMS 2.3 and 2.4 cost nothing. (A collector that
    /// reuses memory has to zero it again.)
    pub fn alloc(&mut self, bytes: usize) -> Option<Ref> {
        let n = bytes.checked_next_multiple_of(8)?;
        if n > self.size - self.top {
            return None;
        }
        let r = self.top;
        self.top += n;
        self.count += 1;
        Some(r as Ref)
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
        let mut h = Heap::new(64);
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
        let mut h = Heap::new(64);
        assert_eq!(h.alloc(48), Some(8));
        assert_eq!(h.alloc(16), None); // 56 used, 8 left
        assert_eq!(h.alloc(8), Some(56));
        assert_eq!(h.alloc(1), None);
        assert_eq!(h.count, 2);
    }

    #[test]
    #[should_panic(expected = "outside")]
    fn reading_past_the_allocated_part_panics() {
        let mut h = Heap::new(64);
        let a = h.alloc(8).unwrap();
        h.get::<i64>(a, 4);
    }

    #[test]
    #[should_panic(expected = "outside")]
    fn reading_through_null_panics() {
        let h = Heap::new(64);
        h.get::<u8>(0, 0);
    }
}
