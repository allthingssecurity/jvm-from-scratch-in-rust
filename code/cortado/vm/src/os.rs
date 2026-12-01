//! The system calls behind java.nio and java.net (chapter 20): sockets,
//! poll and epoll, eventfd, reads and writes on file descriptors, and the
//! few file system calls sun.nio.fs makes.
//!
//! The JDK makes these calls from C (libnio, libnet). cortado makes them
//! from Rust through libc, and this is the one module where it does: each
//! function here takes Rust types (slices, integers, `&CStr`), makes one
//! call, and returns `Result<_, Errno>`, so the natives in natives/nio.rs
//! and natives/fs.rs stay free of `unsafe`. Every block says why it is
//! sound; the argument is nearly always the same: the pointers passed are
//! to Rust values that live across the call, with their real lengths.
#![allow(unsafe_code)]

use std::ffi::CStr;

/// A file descriptor, as Java's FileDescriptor.fd holds it.
pub type Fd = i32;

/// An `errno` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Errno(pub i32);

impl Errno {
    fn last() -> Errno {
        Errno(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
    }

    /// strerror's text, which the JDK puts in its exceptions'
    /// messages ("Address already in use").
    pub fn message(self) -> String {
        let mut buf = [0u8; 256];
        // SAFETY: the buffer is ours and its length is passed; the
        // GNU-compatible strerror_r of libc's crate is the XSI one, which
        // writes a NUL-terminated string into it.
        let r = unsafe {
            libc::strerror_r(self.0, buf.as_mut_ptr().cast(), buf.len())
        };
        if r != 0 {
            return format!("errno {}", self.0);
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).into_owned()
    }
}

fn check(r: isize) -> Result<usize, Errno> {
    if r < 0 {
        Err(Errno::last())
    } else {
        Ok(r as usize)
    }
}

fn check_fd(r: i32) -> Result<Fd, Errno> {
    if r < 0 { Err(Errno::last()) } else { Ok(r) }
}

pub fn read(fd: Fd, buf: &mut [u8]) -> Result<usize, Errno> {
    // SAFETY: `buf` is valid for writes of buf.len() bytes for the
    // duration of the call.
    check(unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) })
}

pub fn write(fd: Fd, buf: &[u8]) -> Result<usize, Errno> {
    // SAFETY: `buf` is valid for reads of buf.len() bytes.
    check(unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) })
}

pub fn pread(fd: Fd, buf: &mut [u8], at: i64) -> Result<usize, Errno> {
    // SAFETY: as in `read`.
    check(unsafe { libc::pread(fd, buf.as_mut_ptr().cast(), buf.len(), at) })
}

pub fn pwrite(fd: Fd, buf: &[u8], at: i64) -> Result<usize, Errno> {
    // SAFETY: as in `write`.
    check(unsafe { libc::pwrite(fd, buf.as_ptr().cast(), buf.len(), at) })
}

pub fn lseek(fd: Fd, at: i64, whence: i32) -> Result<i64, Errno> {
    // SAFETY: no pointers.
    let r = unsafe { libc::lseek(fd, at, whence) };
    if r < 0 { Err(Errno::last()) } else { Ok(r) }
}

pub fn close(fd: Fd) -> Result<(), Errno> {
    // SAFETY: no pointers. Closing a descriptor Rust code owns (a File
    // in Vm::files) would be a double close later; the natives close
    // only descriptors the Java side owns.
    check(unsafe { libc::close(fd) } as isize).map(|_| ())
}

pub fn dup(fd: Fd) -> Result<Fd, Errno> {
    // SAFETY: no pointers.
    check_fd(unsafe { libc::dup(fd) })
}

pub fn dup2(from: Fd, to: Fd) -> Result<Fd, Errno> {
    // SAFETY: no pointers.
    check_fd(unsafe { libc::dup2(from, to) })
}

/// What fstat says: the file's size.
pub fn file_size(fd: Fd) -> Result<i64, Errno> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `st` is a stat buffer of the right size; fstat fills it
    // completely when it returns 0, and only then is it read.
    let r = unsafe { libc::fstat(fd, st.as_mut_ptr()) };
    check(r as isize)?;
    // SAFETY: initialized by the successful fstat above.
    Ok(unsafe { st.assume_init() }.st_size)
}

pub fn ftruncate(fd: Fd, len: i64) -> Result<(), Errno> {
    // SAFETY: no pointers.
    check(unsafe { libc::ftruncate(fd, len) } as isize).map(|_| ())
}

pub fn fsync(fd: Fd) -> Result<(), Errno> {
    // SAFETY: no pointers.
    check(unsafe { libc::fsync(fd) } as isize).map(|_| ())
}

/// O_NONBLOCK on or off (IOUtil.c's configureBlocking).
pub fn set_blocking(fd: Fd, blocking: bool) -> Result<(), Errno> {
    // SAFETY: F_GETFL and F_SETFL take no pointers.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    check(flags as isize)?;
    let new = if blocking {
        flags & !libc::O_NONBLOCK
    } else {
        flags | libc::O_NONBLOCK
    };
    if new == flags {
        return Ok(());
    }
    // SAFETY: as above.
    check(unsafe { libc::fcntl(fd, libc::F_SETFL, new) } as isize).map(|_| ())
}

/// pipe(2), both ends non-blocking if asked: (read end, write end).
pub fn pipe(blocking: bool) -> Result<(Fd, Fd), Errno> {
    let mut fds = [0i32; 2];
    let flags = if blocking { 0 } else { libc::O_NONBLOCK };
    // SAFETY: `fds` has room for the two descriptors pipe2 writes.
    check(unsafe { libc::pipe2(fds.as_mut_ptr(), flags) } as isize)?;
    Ok((fds[0], fds[1]))
}

/// A connected pair of Unix sockets.
pub fn socketpair() -> Result<(Fd, Fd), Errno> {
    let mut sp = [0i32; 2];
    // SAFETY: `sp` has room for the two descriptors.
    let r = unsafe {
        libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, sp.as_mut_ptr())
    };
    check(r as isize)?;
    Ok((sp[0], sp[1]))
}

pub fn socket(domain: i32, kind: i32) -> Result<Fd, Errno> {
    // SAFETY: no pointers.
    check_fd(unsafe { libc::socket(domain, kind, 0) })
}

pub fn set_int_option(
    fd: Fd,
    level: i32,
    opt: i32,
    v: i32,
) -> Result<(), Errno> {
    // SAFETY: the option value is an int on our stack, its size passed.
    let r = unsafe {
        libc::setsockopt(
            fd,
            level,
            opt,
            (&raw const v).cast(),
            size_of::<i32>() as libc::socklen_t,
        )
    };
    check(r as isize).map(|_| ())
}

pub fn int_option(fd: Fd, level: i32, opt: i32) -> Result<i32, Errno> {
    let mut v: i32 = 0;
    let mut n = size_of::<i32>() as libc::socklen_t;
    // SAFETY: room for an int, its size in `n`.
    let r = unsafe {
        libc::getsockopt(fd, level, opt, (&raw mut v).cast(), &mut n)
    };
    check(r as isize)?;
    Ok(v)
}

/// SO_LINGER: Some(seconds) to linger, None for off.
pub fn set_linger(fd: Fd, secs: Option<i32>) -> Result<(), Errno> {
    let l = libc::linger {
        l_onoff: i32::from(secs.is_some()),
        l_linger: secs.unwrap_or(0),
    };
    // SAFETY: a linger struct on our stack, its size passed.
    let r = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            (&raw const l).cast(),
            size_of::<libc::linger>() as libc::socklen_t,
        )
    };
    check(r as isize).map(|_| ())
}

pub fn linger(fd: Fd) -> Result<Option<i32>, Errno> {
    let mut l = libc::linger {
        l_onoff: 0,
        l_linger: 0,
    };
    let mut n = size_of::<libc::linger>() as libc::socklen_t;
    // SAFETY: room for a linger struct, its size in `n`.
    let r = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            (&raw mut l).cast(),
            &mut n,
        )
    };
    check(r as isize)?;
    Ok((l.l_onoff != 0).then_some(l.l_linger))
}

/// An IPv4 address and port, host order for the port; cortado's sockets
/// are IPv4 only (Net.isIPv6Available0 says no).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V4 {
    pub addr: [u8; 4],
    pub port: u16,
}

fn sockaddr(a: V4) -> libc::sockaddr_in {
    libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: a.port.to_be(),
        sin_addr: libc::in_addr {
            s_addr: u32::from_ne_bytes(a.addr),
        },
        sin_zero: [0; 8],
    }
}

fn v4(sa: &libc::sockaddr_in) -> V4 {
    V4 {
        addr: sa.sin_addr.s_addr.to_ne_bytes(),
        port: u16::from_be(sa.sin_port),
    }
}

pub fn bind(fd: Fd, a: V4) -> Result<(), Errno> {
    let sa = sockaddr(a);
    // SAFETY: a sockaddr_in on our stack, its size passed.
    let r = unsafe {
        libc::bind(
            fd,
            (&raw const sa).cast(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    };
    check(r as isize).map(|_| ())
}

pub fn connect(fd: Fd, a: V4) -> Result<(), Errno> {
    let sa = sockaddr(a);
    // SAFETY: as in `bind`.
    let r = unsafe {
        libc::connect(
            fd,
            (&raw const sa).cast(),
            size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    };
    check(r as isize).map(|_| ())
}

pub fn listen(fd: Fd, backlog: i32) -> Result<(), Errno> {
    // SAFETY: no pointers.
    check(unsafe { libc::listen(fd, backlog) } as isize).map(|_| ())
}

/// accept(2), retried on ECONNABORTED as Net.c does: the new socket and
/// the peer's address.
pub fn accept(fd: Fd) -> Result<(Fd, V4), Errno> {
    loop {
        let mut sa = sockaddr(V4 {
            addr: [0; 4],
            port: 0,
        });
        let mut n = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        // SAFETY: room for a sockaddr_in, its size in `n`; the kernel
        // writes at most that much.
        let r = unsafe { libc::accept(fd, (&raw mut sa).cast(), &mut n) };
        match check_fd(r) {
            Err(Errno(libc::ECONNABORTED)) => continue,
            Err(e) => return Err(e),
            Ok(s) => return Ok((s, v4(&sa))),
        }
    }
}

fn name_of(fd: Fd, peer: bool) -> Result<V4, Errno> {
    let mut sa = sockaddr(V4 {
        addr: [0; 4],
        port: 0,
    });
    let mut n = size_of::<libc::sockaddr_in>() as libc::socklen_t;
    let p = (&raw mut sa).cast();
    // SAFETY: room for a sockaddr_in, its size in `n`.
    let r = unsafe {
        if peer {
            libc::getpeername(fd, p, &mut n)
        } else {
            libc::getsockname(fd, p, &mut n)
        }
    };
    check(r as isize)?;
    Ok(v4(&sa))
}

pub fn local_address(fd: Fd) -> Result<V4, Errno> {
    name_of(fd, false)
}

pub fn remote_address(fd: Fd) -> Result<V4, Errno> {
    name_of(fd, true)
}

pub fn shutdown(fd: Fd, how: i32) -> Result<(), Errno> {
    // SAFETY: no pointers.
    check(unsafe { libc::shutdown(fd, how) } as isize).map(|_| ())
}

/// poll(2) on one descriptor: its revents, 0 on a timeout.
pub fn poll(fd: Fd, events: i16, timeout_ms: i32) -> Result<i16, Errno> {
    let mut p = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    // SAFETY: one pollfd on our stack, and the count 1.
    let r = unsafe { libc::poll(&mut p, 1, timeout_ms) };
    check(r as isize)?;
    Ok(p.revents)
}

/// A network interface as getifaddrs(3) lists it: its name, index,
/// flags (IFF_UP...) and IPv4 addresses (cortado is IPv4 only).
pub struct Interface {
    pub name: String,
    pub index: u32,
    pub flags: u32,
    pub addrs: Vec<[u8; 4]>,
}

/// Every interface, in the order getifaddrs gives them, each once.
pub fn interfaces() -> Result<Vec<Interface>, Errno> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs writes a list head to `list`, freed below.
    check(unsafe { libc::getifaddrs(&mut list) } as isize)?;
    let mut out: Vec<Interface> = Vec::new();
    let mut p = list;
    while !p.is_null() {
        // SAFETY: `p` is a node of the list getifaddrs made, which lives
        // until freeifaddrs; its name is a NUL-terminated string, and
        // ifa_addr, when not null, points to a sockaddr whose family
        // says its type.
        let (name, flags, addr, index) = unsafe {
            let ifa = &*p;
            let name = CStr::from_ptr(ifa.ifa_name);
            let a = ifa.ifa_addr;
            let addr = (!a.is_null()
                && i32::from((*a).sa_family) == libc::AF_INET)
                .then(|| {
                    let sin = &*a.cast::<libc::sockaddr_in>();
                    sin.sin_addr.s_addr.to_ne_bytes()
                });
            let index = libc::if_nametoindex(ifa.ifa_name);
            p = ifa.ifa_next;
            (
                name.to_string_lossy().into_owned(),
                ifa.ifa_flags,
                addr,
                index,
            )
        };
        let i = match out.iter().position(|i| i.name == name) {
            Some(i) => i,
            None => {
                out.push(Interface {
                    name,
                    index,
                    flags,
                    addrs: Vec::new(),
                });
                out.len() - 1
            }
        };
        out[i].addrs.extend(addr);
    }
    // SAFETY: the list getifaddrs made, freed once, no node used after.
    unsafe { libc::freeifaddrs(list) };
    Ok(out)
}

/// Bytes ready to read (FIONREAD).
pub fn available(fd: Fd) -> Result<i32, Errno> {
    let mut n: i32 = 0;
    // SAFETY: FIONREAD writes one int, to `n`.
    let r = unsafe { libc::ioctl(fd, libc::FIONREAD, &mut n) };
    check(r as isize)?;
    Ok(n)
}

pub fn epoll_create() -> Result<Fd, Errno> {
    // SAFETY: no pointers.
    check_fd(unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) })
}

/// epoll_ctl with the descriptor itself as the event's data, as
/// EPoll.c does; returns errno, or 0.
pub fn epoll_ctl(epfd: Fd, op: i32, fd: Fd, events: u32) -> i32 {
    let mut ev = libc::epoll_event {
        events,
        u64: fd as u64,
    };
    // SAFETY: an epoll_event on our stack; the kernel reads it.
    let r = unsafe { libc::epoll_ctl(epfd, op, fd, &mut ev) };
    if r == 0 { 0 } else { Errno::last().0 }
}

/// The size of struct epoll_event, and the offsets of its two fields:
/// packed on x86-64, 12 bytes (EPoll.java reads them with Unsafe).
pub const EPOLL_EVENT_SIZE: usize = size_of::<libc::epoll_event>();
pub const EPOLL_EVENTS_OFFSET: usize = 0;
pub const EPOLL_DATA_OFFSET: usize = 4;

/// epoll_wait into `out`, which holds out.len() / 12 events in the
/// kernel's own layout; returns how many it filled.
pub fn epoll_wait(
    epfd: Fd,
    out: &mut [u8],
    timeout: i32,
) -> Result<usize, Errno> {
    let max = out.len() / EPOLL_EVENT_SIZE;
    let mut evs = vec![libc::epoll_event { events: 0, u64: 0 }; max.max(1)];
    // SAFETY: `evs` holds `max` events (at least one slot), the count
    // passed is `max`.
    let r = unsafe {
        libc::epoll_wait(epfd, evs.as_mut_ptr(), max as i32, timeout)
    };
    let n = check(r as isize)?;
    for (i, e) in evs.iter().take(n).enumerate() {
        let at = i * EPOLL_EVENT_SIZE;
        let (events, data) = (e.events, e.u64);
        out[at..at + 4].copy_from_slice(&events.to_ne_bytes());
        out[at + 4..at + 12].copy_from_slice(&data.to_ne_bytes());
    }
    Ok(n)
}

pub fn eventfd() -> Result<Fd, Errno> {
    // SAFETY: no pointers.
    check_fd(unsafe { libc::eventfd(0, 0) })
}

/// RLIMIT_NOFILE's hard limit (IOUtil.fdLimit), None if unlimited.
pub fn fd_limit() -> Result<Option<u64>, Errno> {
    let mut rl = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: an rlimit on our stack.
    let r = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) };
    check(r as isize)?;
    Ok((rl.rlim_max != libc::RLIM_INFINITY).then_some(rl.rlim_max))
}

pub fn iov_max() -> i64 {
    // SAFETY: no pointers.
    let n = unsafe { libc::sysconf(libc::_SC_IOV_MAX) };
    if n < 0 { 16 } else { n }
}

/// This thread's pthread_t: NativeThread.current, so that a thread
/// blocked in I/O can be signalled when another closes its channel.
pub fn thread_self() -> u64 {
    // SAFETY: no arguments; pthread_self cannot fail.
    unsafe { libc::pthread_self() as u64 }
}

/// The signal NativeThread uses to interrupt a blocked call
/// (NativeThread.c: __SIGRTMAX - 2).
pub fn interrupt_signal() -> i32 {
    libc::SIGRTMAX() - 2
}

extern "C" fn nothing(_: i32) {}

/// A handler that does nothing, without SA_RESTART, so that the signal
/// makes a blocked system call fail with EINTR (NativeThread.init).
pub fn install_interrupt_handler() -> Result<(), Errno> {
    // SAFETY: a zeroed sigaction is a valid starting point (empty mask,
    // no flags); the handler is a plain extern "C" function that
    // touches nothing.
    let r = unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = nothing as extern "C" fn(i32) as usize;
        libc::sigemptyset(&mut sa.sa_mask);
        libc::sigaction(interrupt_signal(), &sa, std::ptr::null_mut())
    };
    check(r as isize).map(|_| ())
}

pub fn signal_thread(thread: u64) -> Result<(), Errno> {
    // SAFETY: pthread_kill takes a thread id and a signal number; an id
    // that names no thread is ESRCH, not undefined behaviour, on glibc
    // for a thread that has been joined only; NativeThread only signals
    // threads it recorded as blocked in I/O.
    let r = unsafe {
        libc::pthread_kill(thread as libc::pthread_t, interrupt_signal())
    };
    if r == 0 { Ok(()) } else { Err(Errno(r)) }
}

/// open(2) for sun.nio.fs.
pub fn open(path: &CStr, flags: i32, mode: u32) -> Result<Fd, Errno> {
    // SAFETY: `path` is NUL-terminated and lives across the call.
    check_fd(unsafe { libc::open(path.as_ptr(), flags, mode) })
}

/// access(2): Ok if allowed.
pub fn access(path: &CStr, mode: i32) -> Result<(), Errno> {
    // SAFETY: as in `open`.
    check(unsafe { libc::access(path.as_ptr(), mode) } as isize).map(|_| ())
}

pub fn mkdir(path: &CStr, mode: u32) -> Result<(), Errno> {
    // SAFETY: as in `open`.
    check(unsafe { libc::mkdir(path.as_ptr(), mode) } as isize).map(|_| ())
}

pub fn unlink(path: &CStr) -> Result<(), Errno> {
    // SAFETY: as in `open`.
    check(unsafe { libc::unlink(path.as_ptr()) } as isize).map(|_| ())
}

pub fn rmdir(path: &CStr) -> Result<(), Errno> {
    // SAFETY: as in `open`.
    check(unsafe { libc::rmdir(path.as_ptr()) } as isize).map(|_| ())
}

/// The fields of struct stat that UnixFileAttributes keeps.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stat {
    pub mode: i32,
    pub ino: i64,
    pub dev: i64,
    pub rdev: i64,
    pub nlink: i32,
    pub uid: i32,
    pub gid: i32,
    pub size: i64,
    pub atime: (i64, i64),
    pub mtime: (i64, i64),
    pub ctime: (i64, i64),
}

/// stat(2), or lstat(2) when `follow` is false.
pub fn stat(path: &CStr, follow: bool) -> Result<Stat, Errno> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `path` is NUL-terminated; `st` is a stat buffer that the
    // call fills when it returns 0, and only then is it read.
    let r = unsafe {
        if follow {
            libc::stat(path.as_ptr(), st.as_mut_ptr())
        } else {
            libc::lstat(path.as_ptr(), st.as_mut_ptr())
        }
    };
    check(r as isize)?;
    // SAFETY: initialized by the successful call above.
    let s = unsafe { st.assume_init() };
    Ok(Stat {
        mode: s.st_mode as i32,
        ino: s.st_ino as i64,
        dev: s.st_dev as i64,
        rdev: s.st_rdev as i64,
        nlink: s.st_nlink as i32,
        uid: s.st_uid as i32,
        gid: s.st_gid as i32,
        size: s.st_size,
        atime: (s.st_atime, s.st_atime_nsec),
        mtime: (s.st_mtime, s.st_mtime_nsec),
        ctime: (s.st_ctime, s.st_ctime_nsec),
    })
}

/// A file mapped into memory, private and copy-on-write: what libjimage
/// does with lib/modules, and what NativeImageBuffer.getNativeMap hands
/// Java as a direct ByteBuffer.
pub struct Mapping {
    ptr: std::ptr::NonNull<u8>,
    len: usize,
}

impl Mapping {
    /// The whole file at `path`.
    pub fn of_file(path: &CStr) -> Result<Mapping, Errno> {
        let fd = open(path, libc::O_RDONLY | libc::O_CLOEXEC, 0)?;
        let len = file_size(fd);
        let len = match len {
            Ok(n) if n > 0 => n as usize,
            Ok(_) => {
                let _ = close(fd);
                return Err(Errno(libc::EINVAL));
            }
            Err(e) => {
                let _ = close(fd);
                return Err(e);
            }
        };
        // SAFETY: a fresh mapping chosen by the kernel (null hint) of a
        // descriptor we opened; nothing else refers to that range.
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE,
                fd,
                0,
            )
        };
        let _ = close(fd); // the mapping keeps the file
        if p == libc::MAP_FAILED {
            return Err(Errno::last());
        }
        let ptr =
            std::ptr::NonNull::new(p.cast()).ok_or(Errno(libc::EFAULT))?;
        Ok(Mapping { ptr, len })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn bytes(&self) -> &[u8] {
        // SAFETY: `ptr` maps `len` readable bytes for as long as `self`
        // lives, and the slice borrows `self`. The file must not shrink
        // while mapped (a read past its end would be SIGBUS): lib/modules
        // does not change under a running JDK, which HotSpot assumes too.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as in `bytes`; the mapping is private and writable, so
        // writes go to this process's copy of a page, and `&mut self`
        // makes this the only slice.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

// SAFETY: a Mapping owns its pages as a Vec owns its buffer: nothing
// else refers to them, and `bytes_mut` needs `&mut self`, so moving one
// to another thread or sharing `&Mapping` (read only) is sound (chapter
// 15's threads reach it through memory.rs's Mutex).
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: the range came from mmap in `of_file` and is unmapped
        // once, here; no slice of it can outlive `self`.
        unsafe { libc::munmap(self.ptr.as_ptr().cast(), self.len) };
    }
}

/// Whether `fd` is a terminal.
pub fn isatty(fd: Fd) -> bool {
    // SAFETY: no pointers.
    unsafe { libc::isatty(fd) == 1 }
}
