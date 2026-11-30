//! Two things a JIT needs from the OS, tested with libc only:
//! 1. write x86-64 bytes into memory and call them (W^X: write, then flip
//!    the page to read+execute; plus whether a RWX mapping is allowed);
//! 2. let a load through a null reference fault and turn the SIGSEGV into
//!    a normal return, the trick behind implicit null checks.

use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

// mov eax, 42 ; ret
const RET42: [u8; 6] = [0xb8, 0x2a, 0x00, 0x00, 0x00, 0xc3];
// mov eax, [rdi] ; ret   (rdi = first argument, the "reference")
const LOAD: [u8; 3] = [0x8b, 0x07, 0xc3];
// mov eax, -1 ; ret     (where a JVM would throw NullPointerException)
const NPE: [u8; 6] = [0xb8, 0xff, 0xff, 0xff, 0xff, 0xc3];

const OFF_LOAD: usize = 16;
const OFF_NPE: usize = 32;

static CODE: AtomicUsize = AtomicUsize::new(0);
static FAULTS: AtomicUsize = AtomicUsize::new(0);

type RetFn = extern "C" fn() -> i32;
type LoadFn = extern "C" fn(*const i32) -> i32;

fn map(prot: i32) -> Option<*mut u8> {
    // SAFETY: an anonymous private mapping touches no existing memory.
    let p = unsafe {
        libc::mmap(
            ptr::null_mut(),
            4096,
            prot,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    if p == libc::MAP_FAILED {
        None
    } else {
        Some(p.cast())
    }
}

fn os_error() -> std::io::Error {
    std::io::Error::last_os_error()
}

extern "C" fn on_segv(
    _sig: i32,
    info: *mut libc::siginfo_t,
    ctx: *mut libc::c_void,
) {
    let code = CODE.load(Ordering::Relaxed);
    // SAFETY: the kernel passes valid siginfo_t and ucontext_t pointers
    // to a handler installed with SA_SIGINFO.
    unsafe {
        let addr = (*info).si_addr() as usize;
        let uc = ctx.cast::<libc::ucontext_t>();
        let rip = &mut (*uc).uc_mcontext.gregs[libc::REG_RIP as usize];
        // Only a fault at our load instruction, on the first page, is a
        // null check; anything else is a real crash.
        if *rip as usize == code + OFF_LOAD && addr < 4096 {
            FAULTS.fetch_add(1, Ordering::Relaxed);
            *rip = (code + OFF_NPE) as libc::greg_t;
            return;
        }
        libc::signal(libc::SIGSEGV, libc::SIG_DFL);
    }
}

fn main() {
    // RWX in one mapping: allowed by Linux unless a policy forbids it.
    match map(libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC) {
        Some(_) => println!("rwx mmap: allowed"),
        None => println!("rwx mmap: refused ({})", os_error()),
    }

    // W^X: write while the page is RW, then make it RX.
    let page = map(libc::PROT_READ | libc::PROT_WRITE).expect("mmap");
    // SAFETY: page is a fresh 4096-byte RW mapping; offsets stay inside.
    unsafe {
        ptr::copy_nonoverlapping(RET42.as_ptr(), page, RET42.len());
        ptr::copy_nonoverlapping(LOAD.as_ptr(), page.add(OFF_LOAD), 3);
        ptr::copy_nonoverlapping(NPE.as_ptr(), page.add(OFF_NPE), 6);
    }
    let prot = libc::PROT_READ | libc::PROT_EXEC;
    // SAFETY: page is our own mapping of exactly 4096 bytes.
    if unsafe { libc::mprotect(page.cast(), 4096, prot) } != 0 {
        panic!("mprotect: {}", os_error());
    }
    CODE.store(page as usize, Ordering::Relaxed);

    // SAFETY: the page holds a complete function with the C ABI.
    let ret42 = unsafe { std::mem::transmute::<*mut u8, RetFn>(page) };
    println!("generated code returned {}", ret42());

    // SAFETY: a zeroed sigaction is valid; we fill the fields we need.
    let mut sa: libc::sigaction = unsafe { std::mem::zeroed() };
    sa.sa_sigaction = on_segv as *const () as libc::sighandler_t;
    sa.sa_flags = libc::SA_SIGINFO;
    // SAFETY: sa is a valid sigaction for the duration of the calls.
    unsafe {
        libc::sigemptyset(&mut sa.sa_mask);
        if libc::sigaction(libc::SIGSEGV, &sa, ptr::null_mut()) != 0 {
            panic!("sigaction: {}", os_error());
        }
    }

    // SAFETY: page + OFF_LOAD is a complete function with the C ABI.
    let load =
        unsafe { std::mem::transmute::<*mut u8, LoadFn>(page.add(OFF_LOAD)) };
    let value = 7;
    println!("load(&7) = {}", load(&value));
    println!("load(null) = {}", load(ptr::null()));

    // What one taken implicit null check costs: fault, handler, return.
    let n = 100_000;
    let t = Instant::now();
    for _ in 0..n {
        assert_eq!(load(std::hint::black_box(ptr::null())), -1);
    }
    let ns = t.elapsed().as_nanos() / n as u128;
    println!(
        "faults handled: {}, {} ns per fault",
        FAULTS.load(Ordering::Relaxed),
        ns
    );
    let t = Instant::now();
    let mut s = 0i64;
    for _ in 0..n {
        s += i64::from(load(std::hint::black_box(&value)));
    }
    let ns = t.elapsed().as_nanos() / n as u128;
    println!("non-null loads: sum {s}, {ns} ns per call");
}
