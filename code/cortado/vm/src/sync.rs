//! Cells that threads can share (chapter 15).
//!
//! Until chapter 14 a class's state, its Class object and its block of
//! statics were `std::cell::Cell`s: one thread read and wrote them. With
//! threads they are written by one thread and read by others, so each is
//! an atomic word with the same `get`, `set` and `replace` as a Cell.
//! `set` releases and `get` acquires: a thread that reads a class's state
//! as initialized also sees everything the initializing thread wrote
//! before it set the state (JVMS 5.5's "happens-before" for class
//! initialization, which the Java memory model, JLS 17.4.5, relies on).
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};

/// A value that fits in 64 bits and back.
pub trait Word: Copy {
    fn to_word(self) -> u64;
    fn from_word(w: u64) -> Self;
}

impl Word for u32 {
    fn to_word(self) -> u64 {
        u64::from(self)
    }
    fn from_word(w: u64) -> u32 {
        w as u32
    }
}

impl Word for usize {
    fn to_word(self) -> u64 {
        self as u64
    }
    fn from_word(w: u64) -> usize {
        w as usize
    }
}

impl Word for bool {
    fn to_word(self) -> u64 {
        u64::from(self)
    }
    fn from_word(w: u64) -> bool {
        w != 0
    }
}

/// A Cell that threads may share.
pub struct Cell<T: Word> {
    v: AtomicU64,
    _t: PhantomData<T>,
}

impl<T: Word> Cell<T> {
    pub fn new(v: T) -> Cell<T> {
        Cell {
            v: AtomicU64::new(v.to_word()),
            _t: PhantomData,
        }
    }

    #[inline(always)]
    pub fn get(&self) -> T {
        T::from_word(self.v.load(Ordering::Acquire))
    }

    #[inline(always)]
    pub fn set(&self, v: T) {
        self.v.store(v.to_word(), Ordering::Release);
    }

    pub fn replace(&self, v: T) -> T {
        T::from_word(self.v.swap(v.to_word(), Ordering::AcqRel))
    }

    /// Where the value is, for machine code that reads it (chapter 16):
    /// the word, low half first on x86-64.
    pub fn addr(&self) -> usize {
        self.v.as_ptr() as usize
    }

    /// Sets `new` if the value is `old`; the value found either way.
    pub fn compare_exchange(&self, old: T, new: T) -> Result<T, T> {
        self.v
            .compare_exchange(
                old.to_word(),
                new.to_word(),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map(T::from_word)
            .map_err(T::from_word)
    }
}

impl<T: Word> Clone for Cell<T> {
    fn clone(&self) -> Cell<T> {
        Cell::new(self.get())
    }
}

impl<T: Word + Default> Default for Cell<T> {
    fn default() -> Cell<T> {
        Cell::new(T::default())
    }
}

impl<T: Word> From<T> for Cell<T> {
    fn from(v: T) -> Cell<T> {
        Cell::new(v)
    }
}

#[cfg(test)]
mod tests {
    use super::Cell;

    #[test]
    fn a_shared_cell_sets_only_from_the_value_it_expects() {
        let c = Cell::new(7usize);
        assert_eq!(c.compare_exchange(8, 9), Err(7));
        assert_eq!(c.compare_exchange(7, 9), Ok(7));
        assert_eq!((c.replace(3), c.get()), (9, 3));
    }
}
