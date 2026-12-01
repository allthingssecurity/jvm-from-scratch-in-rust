//! Signals (chapter 15): what makes Ctrl-C and `kill` run a Java
//! program's shutdown hooks. java.base's Terminator asks for handlers for
//! HUP, INT and TERM through Signal.handle0; the VM's handler, which may
//! do almost nothing, writes the signal's number into a pipe; a thread of
//! the VM's own, the Signal Dispatcher, reads the pipe and calls
//! jdk.internal.misc.Signal.dispatch in Java, which starts a thread to
//! run the handler (HotSpot's os::signal_notify, signal_wait and
//! signal_thread_entry, os.cpp:361-440).
#![allow(unsafe_code)]

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

/// The pipe: the handler writes, the Signal Dispatcher reads.
static PIPE: OnceLock<(i32, i32)> = OnceLock::new();

fn pipe() -> (i32, i32) {
    *PIPE.get_or_init(|| {
        let mut fds = [0i32; 2];
        // SAFETY: fds has room for the two descriptors pipe() writes.
        let r = unsafe { libc::pipe(fds.as_mut_ptr()) };
        assert_eq!(r, 0, "cortado: no pipe for signals");
        (fds[0], fds[1])
    })
}

/// SIGINT and SIGTERM received so far.
static STOPS: AtomicU32 = AtomicU32::new(0);

/// The handler: one byte, the signal's number, into the pipe. write(2)
/// is async-signal-safe; nothing else is done here. A second SIGINT or
/// SIGTERM ends the process at once with _exit(2), also safe here: the
/// first one's shutdown, run by Java code, may be stuck (chapter 16,
/// for test harnesses whose `timeout` found a hung cortado deaf).
extern "C" fn on_signal(sig: libc::c_int) {
    if (sig == libc::SIGINT || sig == libc::SIGTERM)
        && STOPS.fetch_add(1, Ordering::Relaxed) > 0
    {
        // SAFETY: _exit is async-signal-safe and takes no pointers.
        unsafe { libc::_exit(128 + sig) };
    }
    let b = sig as u8;
    let fd = PIPE.get().map_or(-1, |p| p.1);
    // SAFETY: `b` is one readable byte; a failed write (the pipe full,
    // no pipe) loses the signal, as an overflowing HotSpot would not,
    // but cannot do harm.
    unsafe {
        libc::write(fd, (&raw const b).cast(), 1);
    }
}

/// Signal.handle0(sig, handler): 0 is the default action, 1 ignore, 2
/// dispatch to Java (JVM_RegisterSignal). Returns the old handler in the
/// same terms, or -1 if the signal cannot be handled. As in HotSpot
/// (jvm_posix.cpp:43-80), the signals the VM keeps for itself are
/// refused, and HUP, INT and TERM are left alone if they are ignored
/// when asked for, as `nohup` leaves HUP.
pub(crate) fn handle(sig: i32, handler: i64) -> i64 {
    let kept = [
        libc::SIGKILL,
        libc::SIGSTOP,
        libc::SIGFPE,
        libc::SIGILL,
        libc::SIGSEGV,
        libc::SIGQUIT,
    ];
    if !(1..32).contains(&sig) || kept.contains(&sig) {
        return -1;
    }
    let shutdown = [libc::SIGHUP, libc::SIGINT, libc::SIGTERM];
    if shutdown.contains(&sig) && current(sig) == libc::SIG_IGN {
        return 1;
    }
    pipe();
    let action = match handler {
        0 => libc::SIG_DFL,
        1 => libc::SIG_IGN,
        2 => on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t,
        _ => return -1,
    };
    // SAFETY: a zeroed sigaction is valid (no flags, empty mask); the
    // handler is a function that stays loaded for the life of the
    // process, and `old` receives the previous action.
    let old = unsafe {
        let mut new: libc::sigaction = std::mem::zeroed();
        new.sa_sigaction = action;
        libc::sigemptyset(&mut new.sa_mask);
        new.sa_flags = libc::SA_RESTART;
        let mut old: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(sig, &new, &mut old) != 0 {
            return -1;
        }
        old.sa_sigaction
    };
    match old {
        libc::SIG_DFL => 0,
        libc::SIG_IGN => 1,
        _ => 2,
    }
}

/// The action installed for `sig` now.
fn current(sig: i32) -> libc::sighandler_t {
    // SAFETY: a null new action only reads the current one into `old`.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        libc::sigaction(sig, std::ptr::null(), &mut old);
        old.sa_sigaction
    }
}

/// Signal.raise0.
pub(crate) fn raise(sig: i32) {
    // SAFETY: raise(3) with any number is safe; a bad one fails.
    unsafe {
        libc::raise(sig);
    }
}

/// The next signal for the Signal Dispatcher: blocks until one comes.
pub(crate) fn wait() -> i32 {
    let fd = pipe().0;
    let mut b = 0u8;
    loop {
        // SAFETY: `b` is one writable byte.
        let n = unsafe { libc::read(fd, (&raw mut b).cast(), 1) };
        if n == 1 {
            return i32::from(b);
        }
    }
}
