//! What Rust's atomics compile to on x86-64: the stores and loads
//! cortado's heap uses for Java's plain and volatile fields (heap.rs).
use std::sync::atomic::{AtomicU32, Ordering};

/// A plain field: Relaxed.
#[unsafe(no_mangle)]
pub fn store_plain(a: &AtomicU32, v: u32) {
    a.store(v, Ordering::Relaxed);
}

/// A volatile field with -Xjmm:release: Release.
#[unsafe(no_mangle)]
pub fn store_release(a: &AtomicU32, v: u32) {
    a.store(v, Ordering::Release);
}

/// A volatile field: SeqCst.
#[unsafe(no_mangle)]
pub fn store_volatile(a: &AtomicU32, v: u32) {
    a.store(v, Ordering::SeqCst);
}

#[unsafe(no_mangle)]
pub fn load_volatile(a: &AtomicU32) -> u32 {
    a.load(Ordering::SeqCst)
}

/// Unsafe.compareAndSetInt.
#[unsafe(no_mangle)]
pub fn cas(a: &AtomicU32, old: u32, new: u32) -> bool {
    a.compare_exchange(old, new, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
}
