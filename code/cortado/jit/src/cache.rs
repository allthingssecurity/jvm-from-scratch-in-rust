//! The code cache: memory that compiled methods are copied into and run
//! from, and the one way into them.
//!
//! No page is ever writable and executable at once (W^X). The cache is
//! one block of shared memory mapped twice: a read+execute view that
//! threads run code from, and a read+write view, at another address,
//! that the compiler copies new methods into. The first version flipped pages
//! between read+write and read+execute with `mprotect` for each method;
//! with threads (chapter 15) that is wrong, because a page holding a new
//! method also holds the end of the previous one, which another thread
//! may be running at that moment. Linux would give us read+write+execute
//! memory, and HotSpot on Linux takes it (os_linux.cpp commits its code
//! cache RWX).
//!
//! Writing code through one address and running it through another is
//! fine on x86: the processor checks stores against the code it has
//! cached by physical address (SDM Vol. 3A, "Self-Modifying Code"). And
//! a method's bytes are new: written before its address is published to
//! any thread, at addresses no thread has run code from before.
//!
//! This is the jit crate's only module with `unsafe` code: the mapping,
//! the copy, and the call into machine code.
#![allow(unsafe_code)]

use crate::Ctx;
use std::io;

/// Where each method starts: 32 bytes, HotSpot's CodeEntryAlignment on
/// x86-64 (globals_x86.hpp), so an entry never straddles a cache line
/// half.
pub const ALIGN: usize = 32;

/// The signature of every compiled method: the context and the address
/// of the method's local 0 in the thread's stack; the result is a
/// status (`crate::DONE`, `BAIL`, `THROW`).
type Entry = unsafe extern "sysv64" fn(*mut Ctx, *mut u64) -> u64;

pub struct CodeCache {
    /// The view code runs from (read+execute).
    exec: *mut u8,
    /// The view the compiler writes (read+write): the same memory.
    write: *mut u8,
    size: usize,
    /// The first byte not handed out yet.
    top: usize,
}

// SAFETY: the cache is two mappings that belong to it alone; `install`
// writes only bytes it has not handed out yet, and takes `&mut self`, so
// moving the cache to another thread (the compiler's) or putting it
// behind a lock that threads share is sound.
unsafe impl Send for CodeCache {}

impl CodeCache {
    /// Reserves `size` bytes (rounded up to pages) of shared memory and
    /// maps them twice. Pages take memory only once code is written to
    /// them.
    pub fn new(size: usize) -> io::Result<CodeCache> {
        // SAFETY: sysconf has no preconditions.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        let size = size.next_multiple_of(page);
        let rw = libc::PROT_READ | libc::PROT_WRITE;
        let flags = libc::MAP_SHARED | libc::MAP_ANONYMOUS;
        // SAFETY: a new anonymous mapping touches no memory that exists
        // already.
        let write =
            unsafe { libc::mmap(std::ptr::null_mut(), size, rw, flags, -1, 0) };
        if write == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        // mremap(2): "If the value of old_size is zero, and old_address
        // refers to a shareable mapping, then mremap() will create a new
        // mapping of the same pages." The second view, then made
        // read+execute.
        // SAFETY: `write` is the shared mapping just made, `size` long;
        // the new mapping is at an address the kernel picks.
        let exec = unsafe {
            let p = libc::mremap(write, 0, size, libc::MREMAP_MAYMOVE);
            if p != libc::MAP_FAILED
                && libc::mprotect(p, size, libc::PROT_READ | libc::PROT_EXEC)
                    != 0
            {
                libc::munmap(p, size);
                libc::MAP_FAILED
            } else {
                p
            }
        };
        if exec == libc::MAP_FAILED {
            let e = io::Error::last_os_error();
            // SAFETY: the mapping made above, which nothing uses yet.
            unsafe { libc::munmap(write, size) };
            return Err(e);
        }
        Ok(CodeCache {
            exec: exec.cast(),
            write: write.cast(),
            size,
            top: 0,
        })
    }

    /// Bytes used, alignment included.
    pub fn used(&self) -> usize {
        self.top
    }

    pub fn size(&self) -> usize {
        self.size
    }

    /// Whether `addr` is inside the code handed out so far: a crash
    /// report can say whether the faulting instruction was ours.
    pub fn contains(&self, addr: usize) -> bool {
        let b = self.exec as usize;
        (b..b + self.top).contains(&addr)
    }

    /// Copies `code` in and returns the address it runs at, or None if
    /// the cache is full.
    pub fn install(&mut self, code: &[u8]) -> Option<usize> {
        let start = self.top.next_multiple_of(ALIGN);
        let end = start + code.len();
        if end > self.size {
            return None;
        }
        // SAFETY: start..end lies inside the writable view (end <= size)
        // and above `top`, so no method handed out so far, which another
        // thread may be running through the other view, is touched.
        unsafe {
            let to = self.write.add(start);
            std::ptr::copy_nonoverlapping(code.as_ptr(), to, code.len());
        }
        self.top = end;
        Some(self.exec as usize + start)
    }

    /// Runs the compiled method at `entry` with its local 0 at `lp`.
    /// An associated function, not a method: a compiled method calls
    /// helpers that compile and enter other methods, so no borrow of the
    /// cache may last across the call.
    ///
    /// # Safety
    ///
    /// `entry` must be an address `install` returned, for code the
    /// template compiler made, in a cache that is still alive; `lp` must
    /// point at the method's local 0 in a slot array with room for its
    /// locals and operand stack; `ctx` must be valid for the call and
    /// its fields set as `Ctx` describes (a heap base that the method's
    /// references are offsets into, a stack limit, the poll flag and the
    /// card table, and `vm` and `thread` as the helpers expect them).
    pub unsafe fn enter(entry: usize, ctx: *mut Ctx, lp: *mut u64) -> u64 {
        // SAFETY: the caller promises entry is the start of a compiled
        // method, which follows the System V ABI with this signature.
        unsafe {
            let f = std::mem::transmute::<usize, Entry>(entry);
            f(ctx, lp)
        }
    }
}

impl Drop for CodeCache {
    fn drop(&mut self) {
        // SAFETY: both views are the mappings `new` made; nothing runs
        // code from them once the cache is dropped (the VM owns both).
        unsafe {
            libc::munmap(self.exec.cast(), self.size);
            libc::munmap(self.write.cast(), self.size);
        }
    }
}

/// Compiles nothing: installs `code` in a cache of its own and runs it
/// with these slots, local 0 first (the jit crate's tests).
#[cfg(test)]
pub(crate) fn run_in_test(
    code: &[u8],
    ctx: &mut Ctx,
    slots: &mut [u64],
) -> u64 {
    let mut cache = CodeCache::new(code.len().max(1)).unwrap();
    let entry = cache.install(code).unwrap();
    // SAFETY: the tests compile `code` for a frame of exactly these
    // slots, and give it no heap and no helpers it would use.
    unsafe { CodeCache::enter(entry, ctx, slots.as_mut_ptr()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::{Asm, Reg, W};

    #[test]
    fn installed_code_runs() {
        let mut c = CodeCache::new(1 << 16).unwrap();
        // mov eax, 42; ret: a "method" that returns status 42.
        let mut a = Asm::new();
        a.mov_ri(W::D, Reg::Rax, 42);
        a.ret();
        let e = c.install(&a.finish()).unwrap();
        let mut ctx = Ctx::default();
        let mut slot = 0u64;
        // SAFETY: the code ignores its arguments and returns.
        let r = unsafe { CodeCache::enter(e, &mut ctx, &mut slot) };
        assert_eq!(r, 42);
        assert!(c.contains(e) && !c.contains(e + 6));
    }

    #[test]
    fn methods_are_aligned_and_the_cache_fills() {
        let mut c = CodeCache::new(4096).unwrap();
        let a = c.install(&[0xc3]).unwrap();
        let b = c.install(&[0xc3]).unwrap();
        assert_eq!(b - a, ALIGN);
        assert_eq!(c.install(&[0x90; 5000]), None);
    }

    /// The protections of the mapping that holds `addr`, as
    /// /proc/self/maps shows them (mincore cannot see protection).
    fn protection(addr: usize) -> String {
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let line = maps
            .lines()
            .find(|l| {
                let r = l.split(' ').next().unwrap();
                let (lo, hi) = r.split_once('-').unwrap();
                let lo = usize::from_str_radix(lo, 16).unwrap();
                let hi = usize::from_str_radix(hi, 16).unwrap();
                (lo..hi).contains(&addr)
            })
            .unwrap();
        line.split(' ').nth(1).unwrap().to_string()
    }

    #[test]
    fn no_page_is_writable_and_executable() {
        let mut c = CodeCache::new(4096).unwrap();
        let e = c.install(&[0xc3]).unwrap();
        assert_eq!(protection(e), "r-xs");
        assert_eq!(protection(c.write as usize), "rw-s");
    }
}
