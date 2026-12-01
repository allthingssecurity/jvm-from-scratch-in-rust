//! sun.nio.ch and java.net's natives (chapter 20): sockets, epoll,
//! eventfd and the channel reads and writes that embedded Tomcat's NIO
//! connector stands on, after libnio's and libnet's C (Net.c, IOUtil.c,
//! EPoll.c, SocketDispatcher.c, UnixFileDispatcherImpl.c...).
//!
//! The system calls are in os.rs; this module turns Java's arguments into
//! Rust ones and errno into the exceptions the C code throws. Buffers are
//! addresses Unsafe handed out (memory.rs): IOUtil copies a heap
//! ByteBuffer into a temporary direct one before it calls read or write,
//! so every byte that crosses goes through a checked slice.
//!
//! cortado's sockets are IPv4 only: Net.isIPv6Available0 and
//! InetAddress.isIPv6Supported say no, and the JDK then makes AF_INET
//! sockets everywhere, as HotSpot does with -Djava.net.preferIPv4Stack.
//!
//! With chapter 15's threads, a native that may wait in the kernel
//! (accept, connect, poll, epoll_wait, read, write) makes its system call
//! as a safe thread, through `Vm::blocking`, as HotSpot moves a thread to
//! `_thread_in_native`: a collection may run meanwhile and move objects.
//! So the call touches neither the heap nor `vm.memory`: it reads into or
//! writes from a buffer of its own, copied under the memory lock before
//! or after; and a reference the native needs afterwards is kept where
//! the collector updates it (`keeping`).
use super::{Native, boolean, int, nothing, npe, r, reference};
use crate::abort::Abort;
use crate::class::Loader;
use crate::heap::Ref;
use crate::interp::Thread;
use crate::os::{self, Errno, Fd, V4};
use crate::runtime::Vm;

/// IOStatus.java: what a read or write returns besides a count.
const EOF: i32 = -1;
const UNAVAILABLE: i32 = -2;
const INTERRUPTED: i32 = -3;

const IOUTIL: &str = "sun/nio/ch/IOUtil";
const NET: &str = "sun/nio/ch/Net";
const EPOLL: &str = "sun/nio/ch/EPoll";
const UFD: &str = "sun/nio/ch/UnixFileDispatcherImpl";
const FD: &str = "java/io/FileDescriptor";

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        (IOUTIL, "initIDs") | (NET, "initIDs") => nothing,
        ("sun/nio/ch/FileDispatcherImpl", "init0") => nothing,
        (IOUTIL, "iovMax") => |_, _, _| Ok(int(os::iov_max() as i32)),
        (IOUTIL, "writevMax") => |_, _, _| Ok(int(i32::MAX)),
        (IOUTIL, "fdLimit") => |_, _, _| {
            let n = os::fd_limit().map_err(|e| io_error(e, "getrlimit"))?;
            Ok(int(n.map_or(i32::MAX, |n| n.min(i32::MAX as u64) as i32)))
        },
        (IOUTIL, "fdVal") => |vm, _, a| Ok(int(fd_val(vm, r(a[0]))?)),
        (IOUTIL, "setfdVal") => |vm, _, a| {
            set_fd_val(vm, r(a[0]), a[1] as i32)?;
            Ok(0)
        },
        (IOUTIL, "configureBlocking") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            os::set_blocking(fd, a[1] != 0)
                .map_err(|e| io_error(e, "Configure blocking failed"))?;
            Ok(0)
        },
        (IOUTIL, "makePipe") => |_, _, a| {
            let (rd, wr) =
                os::pipe(a[0] != 0).map_err(|e| io_error(e, "Pipe failed"))?;
            Ok(((rd as u64) << 32) | u64::from(wr as u32))
        },
        // Reads until the descriptor would block; true if it read any.
        (IOUTIL, "drain") => |_, _, a| {
            let mut buf = [0u8; 16];
            let mut total = 0;
            loop {
                match os::read(a[0] as Fd, &mut buf) {
                    Ok(n) if n == buf.len() => total += n,
                    Ok(n) => return Ok(boolean(total + n > 0)),
                    Err(Errno(libc::EAGAIN)) => return Ok(boolean(total > 0)),
                    Err(e) => return Err(io_error(e, "Drain")),
                }
            }
        },
        (IOUTIL, "drain1") => |vm, t, a| {
            let mut buf = [0u8; 1];
            match vm.blocking(t, || os::read(a[0] as Fd, &mut buf)) {
                Ok(n) => Ok(int(n as i32)),
                Err(Errno(libc::EAGAIN)) => Ok(0),
                Err(Errno(libc::EINTR)) => Ok(int(INTERRUPTED)),
                Err(e) => Err(io_error(e, "Drain")),
            }
        },
        (IOUTIL, "write1") => |_, _, a| {
            let n = os::write(a[0] as Fd, &[a[1] as u8]);
            converted(n, false)
        },
        _ => return net(class, name).or_else(|| dispatch(class, name)),
    };
    Some(f)
}

/// sun.nio.ch.Net and java.net's own natives.
fn net(class: &str, name: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        (NET, "isIPv6Available0") => |_, _, _| Ok(0),
        (NET, "isReusePortAvailable0") => |_, _, _| Ok(1),
        (NET, "isExclusiveBindAvailable") => |_, _, _| Ok(int(-1)),
        (
            NET,
            "shouldSetBothIPv4AndIPv6Options0"
            | "canIPv6SocketJoinIPv4Group0"
            | "canJoin6WithIPv4Group0"
            | "canUseIPv6OptionsWithIPv4LocalAddress0"
            | "shouldShutdownWriteBeforeClose0",
        ) => |_, _, _| Ok(0),
        (NET, "pollinValue") => |_, _, _| Ok(int(i32::from(libc::POLLIN))),
        (NET, "polloutValue" | "pollconnValue") => {
            |_, _, _| Ok(int(i32::from(libc::POLLOUT)))
        }
        (NET, "pollerrValue") => |_, _, _| Ok(int(i32::from(libc::POLLERR))),
        (NET, "pollhupValue") => |_, _, _| Ok(int(i32::from(libc::POLLHUP))),
        (NET, "pollnvalValue") => |_, _, _| Ok(int(i32::from(libc::POLLNVAL))),
        // socket0(boolean preferIPv6, boolean stream, boolean reuse,
        // boolean fastLoopback)
        (NET, "socket0") => |_, _, a| {
            let kind = if a[1] != 0 {
                libc::SOCK_STREAM
            } else {
                libc::SOCK_DGRAM
            };
            let fd = os::socket(libc::AF_INET, kind)
                .map_err(|e| socket_error(e, "socket"))?;
            if a[2] != 0 {
                let (l, o) = (libc::SOL_SOCKET, libc::SO_REUSEADDR);
                if let Err(e) = os::set_int_option(fd, l, o, 1) {
                    let _ = os::close(fd);
                    return Err(socket_error(e, "setsockopt"));
                }
            }
            Ok(int(fd))
        },
        // bind0(FileDescriptor fd, boolean preferIPv6, boolean
        // useExclBind, InetAddress addr, int port)
        (NET, "bind0") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let addr = inet4(vm, r(a[3]))?;
            let port = a[4] as u16;
            os::bind(fd, V4 { addr, port })
                .map_err(|e| socket_error(e, "Bind failed"))?;
            Ok(0)
        },
        (NET, "listen") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            os::listen(fd, a[1] as i32)
                .map_err(|e| socket_error(e, "listen"))?;
            Ok(0)
        },
        // connect0(boolean preferIPv6, FileDescriptor fd, InetAddress
        // remote, int remotePort): 1, or UNAVAILABLE while a
        // non-blocking connect is in progress.
        (NET, "connect0") => |vm, t, a| {
            let fd = fd_val(vm, r(a[1]))?;
            let addr = inet4(vm, r(a[2]))?;
            let to = V4 {
                addr,
                port: a[3] as u16,
            };
            match vm.blocking(t, || os::connect(fd, to)) {
                Ok(()) => Ok(int(1)),
                Err(Errno(libc::EINPROGRESS)) => Ok(int(UNAVAILABLE)),
                Err(Errno(libc::EINTR)) => Ok(int(INTERRUPTED)),
                Err(e) => Err(socket_error(e, "connect")),
            }
        },
        // accept(FileDescriptor fd, FileDescriptor newfd,
        // InetSocketAddress[] isaa)
        (NET, "accept") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let mut kept = [r(a[1]), r(a[2])];
            let got = keeping(vm, t, &mut kept, || os::accept(fd));
            let [newfd, isaa] = kept;
            let (s, peer) = match got {
                Ok(x) => x,
                Err(Errno(libc::EAGAIN)) => return Ok(int(UNAVAILABLE)),
                Err(Errno(libc::EINTR)) => return Ok(int(INTERRUPTED)),
                Err(e) => return Err(io_error(e, "Accept failed")),
            };
            set_fd_val(vm, newfd, s)?;
            // No collection moves isaa from here on: Java code that a
            // native calls runs with nesting above 1 (safepoint.rs).
            let isa = socket_address(vm, t, peer)?;
            let base = crate::object::array_base(crate::object::Kind::Ref);
            vm.heap.put_ref(isaa, base, isa);
            Ok(int(1))
        },
        (NET, "localPort") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let l = os::local_address(fd)
                .map_err(|e| socket_error(e, "getsockname"))?;
            Ok(int(i32::from(l.port)))
        },
        (NET, "localInetAddress") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let l = os::local_address(fd)
                .map_err(|e| socket_error(e, "getsockname"))?;
            Ok(reference(new_inet4(vm, t, l.addr)?))
        },
        (NET, "remotePort") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let p = os::remote_address(fd)
                .map_err(|e| socket_error(e, "getpeername"))?;
            Ok(int(i32::from(p.port)))
        },
        (NET, "remoteInetAddress") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let p = os::remote_address(fd)
                .map_err(|e| socket_error(e, "getpeername"))?;
            Ok(reference(new_inet4(vm, t, p.addr)?))
        },
        // getIntOption0(FileDescriptor fd, boolean mayNeedConversion,
        // int level, int opt)
        (NET, "getIntOption0") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let (level, opt) = (a[2] as i32, a[3] as i32);
            let what = "sun.nio.ch.Net.getIntOption";
            if level == libc::SOL_SOCKET && opt == libc::SO_LINGER {
                let l = os::linger(fd).map_err(|e| socket_error(e, what))?;
                return Ok(int(l.unwrap_or(-1)));
            }
            let v = os::int_option(fd, level, opt)
                .map_err(|e| socket_error(e, what))?;
            Ok(int(v))
        },
        // setIntOption0(FileDescriptor fd, boolean mayNeedConversion,
        // int level, int opt, int arg, boolean isIPv6)
        (NET, "setIntOption0") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let (level, opt, arg) = (a[2] as i32, a[3] as i32, a[4] as i32);
            let what = "sun.nio.ch.Net.setIntOption";
            let done = if level == libc::SOL_SOCKET && opt == libc::SO_LINGER {
                os::set_linger(fd, (arg >= 0).then_some(arg))
            } else {
                os::set_int_option(fd, level, opt, arg)
            };
            done.map_err(|e| socket_error(e, what))?;
            Ok(0)
        },
        (NET, "shutdown") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            // Net.SHUT_RD 0, SHUT_WR 1, SHUT_RDWR 2: the same as Linux's.
            match os::shutdown(fd, a[1] as i32) {
                Ok(()) | Err(Errno(libc::ENOTCONN)) => Ok(0),
                Err(e) => Err(socket_error(e, "shutdown")),
            }
        },
        // poll(FileDescriptor fd, int events, long timeout): revents.
        (NET, "poll") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let ms = (a[2] as i64).clamp(-1, i64::from(i32::MAX)) as i32;
            match vm.blocking(t, || os::poll(fd, a[1] as i16, ms)) {
                Ok(rev) => Ok(int(i32::from(rev))),
                Err(Errno(libc::EINTR)) => Ok(0),
                Err(e) => Err(socket_error(e, "poll failed")),
            }
        },
        // pollConnect(FileDescriptor fd, long timeout): has a
        // non-blocking connect finished? SO_ERROR says how.
        (NET, "pollConnect") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let ms = (a[1] as i64).clamp(-1, i64::from(i32::MAX)) as i32;
            match vm.blocking(t, || os::poll(fd, libc::POLLOUT, ms)) {
                Ok(0) | Err(Errno(libc::EINTR)) => return Ok(0),
                Ok(_) => {}
                Err(e) => return Err(socket_error(e, "poll failed")),
            }
            let err = os::int_option(fd, libc::SOL_SOCKET, libc::SO_ERROR)
                .map_err(|e| socket_error(e, "getsockopt"))?;
            if err != 0 {
                return Err(socket_error(Errno(err), "connect"));
            }
            Ok(1)
        },
        (NET, "available") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let n = os::available(fd).map_err(|e| io_error(e, "ioctl"))?;
            Ok(int(n))
        },
        // InetAddress and its subclasses cache field ids in C; nothing
        // to do here.
        ("java/net/InetAddress", "init")
        | ("java/net/Inet4Address", "init")
        | ("java/net/Inet6Address", "init")
        | ("java/net/NetworkInterface", "init") => nothing,
        // getAll(): every interface with its IPv4 addresses, through
        // the constructor NetworkInterface(name, index, addrs), as
        // NetworkInterface.c's createNetworkInterface fills the same
        // fields. Tomcat asks when it stops, for an address to connect
        // to its own acceptor (AbstractEndpoint.getUnlockAddress).
        (NI, "getAll") => |vm, t, _| {
            let all =
                os::interfaces().map_err(|e| socket_error(e, "getifaddrs"))?;
            let mut out = Vec::new();
            for i in &all {
                out.push(network_interface(vm, t, i)?);
            }
            Ok(reference(vm.new_ref_array(NI, &out)?))
        },
        // isUp0(String name, int index) and the other flags.
        (NI, "isUp0") => |vm, _, a| flag(vm, a[0], libc::IFF_UP),
        (NI, "isLoopback0") => |vm, _, a| flag(vm, a[0], libc::IFF_LOOPBACK),
        (NI, "isP2P0") => |vm, _, a| flag(vm, a[0], libc::IFF_POINTOPOINT),
        (NI, "supportsMulticast0") => {
            |vm, _, a| flag(vm, a[0], libc::IFF_MULTICAST)
        }
        ("java/net/InetAddress", "isIPv6Supported") => |_, _, _| Ok(0),
        ("java/net/InetAddress", "isIPv4Available") => |_, _, _| Ok(1),
        // Linux has all three since 4.12 (jdk.net's LinuxSocketOptions.c
        // probes for them with a socket; the lab's kernel is 7.0).
        (
            "jdk/net/LinuxSocketOptions",
            "quickAckSupported0"
            | "keepAliveOptionsSupported0"
            | "incomingNapiIdSupported0",
        ) => |_, _, _| Ok(1),
        _ => return None,
    };
    Some(f)
}

/// Reads and writes, epoll and eventfd, the native thread and closing.
fn dispatch(class: &str, name: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        // SocketDispatcher.read0(FileDescriptor fd, long address, int len)
        ("sun/nio/ch/SocketDispatcher", "read0") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            match read_into(vm, t, a[1], a[3] as i32, |b| os::read(fd, b))? {
                Err(Errno(libc::ECONNRESET | libc::EPIPE)) => {
                    let e = "sun.net.ConnectionResetException";
                    Err(Abort::exception(e, "Connection reset"))
                }
                n => converted(n, true),
            }
        },
        ("sun/nio/ch/SocketDispatcher", "write0") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            match write_from(vm, t, a[1], a[3] as i32, |b| os::write(fd, b))? {
                Err(Errno(libc::ECONNRESET | libc::EPIPE)) => {
                    let e = "java.io.IOException";
                    Err(Abort::exception(e, "Connection reset by peer"))
                }
                n => converted(n, false),
            }
        },
        (UFD, "read0") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let n = read_into(vm, t, a[1], a[3] as i32, |b| os::read(fd, b))?;
            converted(n, true)
        },
        (UFD, "write0") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let n = write_from(vm, t, a[1], a[3] as i32, |b| os::write(fd, b))?;
            converted(n, false)
        },
        // pread0(FileDescriptor fd, long address, int len, long position)
        (UFD, "pread0") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let at = a[4] as i64;
            let n =
                read_into(vm, t, a[1], a[3] as i32, |b| os::pread(fd, b, at))?;
            converted(n, true)
        },
        (UFD, "pwrite0") => |vm, t, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let at = a[4] as i64;
            let n = write_from(vm, t, a[1], a[3] as i32, |b| {
                os::pwrite(fd, b, at)
            })?;
            converted(n, false)
        },
        // seek0(FileDescriptor fd, long offset): offset < 0 asks where.
        (UFD, "seek0") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let off = a[1] as i64;
            let r = if off < 0 {
                os::lseek(fd, 0, libc::SEEK_CUR)
            } else {
                os::lseek(fd, off, libc::SEEK_SET)
            };
            r.map(|p| p as u64)
                .map_err(|e| io_error(e, "lseek64 failed"))
        },
        (UFD, "size0") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let n = os::file_size(fd).map_err(|e| io_error(e, "fstat64"))?;
            Ok(n as u64)
        },
        (UFD, "truncate0") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            os::ftruncate(fd, a[1] as i64)
                .map_err(|e| io_error(e, "Truncation failed"))?;
            Ok(0)
        },
        (UFD, "force0") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            os::fsync(fd).map_err(|e| io_error(e, "Force failed"))?;
            Ok(0)
        },
        (UFD, "closeIntFD") => |vm, _, a| {
            close_fd(vm, a[0] as Fd)?;
            Ok(0)
        },
        // The descriptor every closing socket is dup2'ed onto first, so
        // that its number is not reused while another thread may still
        // use it (UnixDispatcher.c: preCloseFD).
        ("sun/nio/ch/UnixDispatcher", "init") => |vm, _, _| {
            let (a, b) =
                os::socketpair().map_err(|e| io_error(e, "socketpair"))?;
            let _ = os::close(b);
            vm.native.lock().unwrap().pre_close = Some(a);
            Ok(0)
        },
        ("sun/nio/ch/UnixDispatcher", "preClose0") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            let pre = vm.native.lock().unwrap().pre_close;
            if let Some(p) = pre {
                os::dup2(p, fd).map_err(|e| io_error(e, "dup2 failed"))?;
            }
            Ok(0)
        },
        ("sun/nio/ch/UnixDispatcher", "close0") => |vm, _, a| {
            let fd = fd_val(vm, r(a[0]))?;
            if fd != -1 {
                close_fd(vm, fd)?;
            }
            Ok(0)
        },
        // The thread that blocks in I/O, to be signalled out of it when
        // another thread closes the channel (chapter 15's threads).
        ("sun/nio/ch/NativeThread", "init") => |_, _, _| {
            os::install_interrupt_handler()
                .map_err(|e| io_error(e, "sigaction"))?;
            Ok(0)
        },
        ("sun/nio/ch/NativeThread", "current0") => {
            |_, _, _| Ok(os::thread_self())
        }
        ("sun/nio/ch/NativeThread", "signal") => |_, _, a| {
            os::signal_thread(a[0])
                .map_err(|e| io_error(e, "Thread signal"))?;
            Ok(0)
        },
        ("sun/nio/ch/NativeThread", "supportPendingSignals0") => {
            |_, _, _| Ok(0)
        }
        (EPOLL, "eventSize") => |_, _, _| Ok(int(os::EPOLL_EVENT_SIZE as i32)),
        (EPOLL, "eventsOffset") => {
            |_, _, _| Ok(int(os::EPOLL_EVENTS_OFFSET as i32))
        }
        (EPOLL, "dataOffset") => {
            |_, _, _| Ok(int(os::EPOLL_DATA_OFFSET as i32))
        }
        (EPOLL, "create") => |_, _, _| {
            let fd =
                os::epoll_create().map_err(|e| io_error(e, "epoll_create"))?;
            Ok(int(fd))
        },
        // ctl(int epfd, int opcode, int fd, int events): errno or 0.
        (EPOLL, "ctl") => |_, _, a| {
            let e =
                os::epoll_ctl(a[0] as Fd, a[1] as i32, a[2] as Fd, a[3] as u32);
            Ok(int(e))
        },
        // wait(int epfd, long pollAddress, int numfds, int timeout)
        (EPOLL, "wait") => |vm, t, a| {
            let (epfd, n) = (a[0] as Fd, a[3] as i32);
            let size = n.max(0) as usize * os::EPOLL_EVENT_SIZE;
            let ms = a[4] as i32;
            let mut out = vec![0u8; size];
            let got = vm.blocking(t, || os::epoll_wait(epfd, &mut out, ms));
            match got {
                Ok(n) => {
                    let k = n * os::EPOLL_EVENT_SIZE;
                    put_memory(vm, a[1], &out[..k])?;
                    Ok(int(n as i32))
                }
                Err(Errno(libc::EINTR)) => Ok(int(INTERRUPTED)),
                Err(e) => Err(io_error(e, "epoll_wait failed")),
            }
        },
        ("sun/nio/ch/EventFD", "eventfd0") => |_, _, _| {
            let fd =
                os::eventfd().map_err(|e| io_error(e, "eventfd failed"))?;
            Ok(int(fd))
        },
        ("sun/nio/ch/EventFD", "set0") => |_, _, a| {
            let one = 1u64.to_ne_bytes();
            converted(os::write(a[0] as Fd, &one), false)
        },
        _ => return None,
    };
    Some(f)
}

/// FileDescriptor.fd, as IOUtil.c's fdval reads it.
pub(crate) fn fd_val(vm: &Vm, fdo: Ref) -> Result<Fd, Abort> {
    if fdo == 0 {
        return Err(npe());
    }
    Ok(vm.heap.get::<i32>(fdo, vm.off(FD, "fd")))
}

fn set_fd_val(vm: &mut Vm, fdo: Ref, fd: Fd) -> Result<(), Abort> {
    if fdo == 0 {
        return Err(npe());
    }
    vm.heap.put::<i32>(fdo, vm.off(FD, "fd"), fd);
    Ok(())
}

/// Closes a descriptor: through the File that owns it if Rust opened it
/// (FileInputStream, RandomAccessFile), with close(2) otherwise.
pub(crate) fn close_fd(vm: &mut Vm, fd: Fd) -> Result<(), Abort> {
    if vm.files.lock().unwrap().remove(&fd).is_some() {
        return Ok(());
    }
    match os::close(fd) {
        Ok(()) | Err(Errno(libc::ECONNRESET)) => Ok(()),
        Err(e) => Err(io_error(e, "Close failed")),
    }
}

/// Copies `b` to an address Unsafe handed out.
fn put_memory(vm: &Vm, at: u64, b: &[u8]) -> Result<(), Abort> {
    let mut mem = vm.memory.lock().unwrap();
    let m = mem.bytes(at, b.len()).ok_or_else(|| bad_address(at))?;
    m.copy_from_slice(b);
    Ok(())
}

/// A read of up to `len` bytes into the memory at `at` by `f`, which
/// may block: into a buffer of its own, as a safe thread, then copied.
fn read_into(
    vm: &mut Vm,
    t: &mut Thread,
    at: u64,
    len: i32,
    f: impl FnOnce(&mut [u8]) -> Result<usize, Errno>,
) -> Result<Result<usize, Errno>, Abort> {
    let n = len.max(0) as usize;
    if vm.memory.lock().unwrap().bytes(at, n).is_none() {
        return Err(bad_address(at));
    }
    let mut buf = vec![0u8; n];
    let got = vm.blocking(t, || f(&mut buf));
    if let Ok(k) = got {
        put_memory(vm, at, &buf[..k.min(n)])?;
    }
    Ok(got)
}

/// A write of the `len` bytes at `at` by `f`, which may block: from a
/// copy, as a safe thread.
fn write_from(
    vm: &mut Vm,
    t: &mut Thread,
    at: u64,
    len: i32,
    f: impl FnOnce(&[u8]) -> Result<usize, Errno>,
) -> Result<Result<usize, Errno>, Abort> {
    let buf = super::zip::memory_bytes(vm, at, len)?;
    Ok(vm.blocking(t, || f(&buf)))
}

/// Runs `f`, which blocks, as a safe thread, while the references in
/// `refs` stay roots the collector updates (this thread's JNI local
/// handles); afterwards `refs` holds where they are now.
fn keeping<R>(
    vm: &mut Vm,
    t: &mut Thread,
    refs: &mut [Ref],
    f: impl FnOnce() -> R,
) -> R {
    let n = vm.jni.locals.len();
    vm.jni.locals.extend_from_slice(refs);
    let r = vm.blocking(t, f);
    refs.copy_from_slice(&vm.jni.locals[n..n + refs.len()]);
    vm.jni.locals.truncate(n);
    r
}

fn bad_address(at: u64) -> Abort {
    let e = format!("no memory was allocated at {at:#x}");
    Abort::exception("java.lang.InternalError", e)
}

/// IOUtil.c's convertReturnVal: a count, EOF, UNAVAILABLE, INTERRUPTED,
/// or an IOException.
fn converted(n: Result<usize, Errno>, reading: bool) -> Result<u64, Abort> {
    match n {
        Ok(0) if reading => Ok(int(EOF)),
        Ok(n) => Ok(int(n as i32)),
        Err(Errno(libc::EAGAIN)) => Ok(int(UNAVAILABLE)),
        Err(Errno(libc::EINTR)) => Ok(int(INTERRUPTED)),
        Err(e) => {
            let what = if reading {
                "Read failed"
            } else {
                "Write failed"
            };
            Err(io_error(e, what))
        }
    }
}

/// JNU_ThrowIOExceptionWithLastError: strerror's text, or `what` when
/// there is none.
pub(crate) fn io_error(e: Errno, what: &str) -> Abort {
    let m = if e.0 == 0 {
        what.to_string()
    } else {
        e.message()
    };
    Abort::exception("java.io.IOException", m)
}

/// Net.c's handleSocketError: the exception class follows errno.
fn socket_error(e: Errno, what: &str) -> Abort {
    let class = match e.0 {
        libc::EPROTO => "java.net.ProtocolException",
        libc::ECONNREFUSED | libc::ETIMEDOUT | libc::ENOTCONN => {
            "java.net.ConnectException"
        }
        libc::EHOSTUNREACH => "java.net.NoRouteToHostException",
        libc::EADDRINUSE | libc::EADDRNOTAVAIL | libc::EACCES => {
            "java.net.BindException"
        }
        _ => "java.net.SocketException",
    };
    let m = if e.0 == 0 {
        what.to_string()
    } else {
        e.message()
    };
    Abort::exception(class, m)
}

const NI: &str = "java/net/NetworkInterface";

/// `new NetworkInterface(name, index, addrs)`, with empty arrays for
/// its bindings and sub-interfaces (cortado lists neither).
fn network_interface(
    vm: &mut Vm,
    t: &mut Thread,
    i: &os::Interface,
) -> Result<Ref, Abort> {
    let mut addrs = Vec::new();
    for &a in &i.addrs {
        addrs.push(new_inet4(vm, t, a)?);
    }
    let addrs = vm.new_ref_array(INET, &addrs)?;
    let name = vm.new_string(&i.name)?;
    let c = vm.load_with(Loader::Boot, NI)?;
    let d = "(Ljava/lang/String;I[Ljava/net/InetAddress;)V";
    let args = [u64::from(name), u64::from(i.index), u64::from(addrs)];
    let ni = vm.construct(t, c, d, &args)?;
    let bindings = vm.new_ref_array("java/net/InterfaceAddress", &[])?;
    vm.heap.put_ref(ni, vm.off(NI, "bindings"), bindings);
    let childs = vm.new_ref_array(NI, &[])?;
    vm.heap.put_ref(ni, vm.off(NI, "childs"), childs);
    vm.heap.put_ref(ni, vm.off(NI, "displayName"), name);
    Ok(ni)
}

/// Whether the interface named by String `name` has `bit` among its
/// flags; an interface that is gone has none.
fn flag(vm: &mut Vm, name: u64, bit: i32) -> Result<u64, Abort> {
    let name = vm.string(r(name));
    let all = os::interfaces().map_err(|e| socket_error(e, "getifaddrs"))?;
    let on = all
        .iter()
        .find(|i| i.name == name)
        .is_some_and(|i| i.flags & bit as u32 != 0);
    Ok(boolean(on))
}

const INET: &str = "java/net/InetAddress";
const HOLDER: &str = "java/net/InetAddress$InetAddressHolder";
/// InetAddress.IPv4 and IPv6, the values of holder.family.
const IPV4: i32 = 1;

/// The IPv4 address of an InetAddress. An Inet6Address is accepted when
/// it is the wildcard, loopback or an IPv4-mapped address, the cases an
/// IPv4-only stack can take.
fn inet4(vm: &mut Vm, ia: Ref) -> Result<[u8; 4], Abort> {
    if ia == 0 {
        return Err(npe());
    }
    let holder = vm.heap.get::<u32>(ia, vm.off(INET, "holder"));
    let family = vm.heap.get::<i32>(holder, vm.off(HOLDER, "family"));
    if family == IPV4 {
        let a = vm.heap.get::<i32>(holder, vm.off(HOLDER, "address"));
        return Ok(a.to_be_bytes());
    }
    let h6 = "java/net/Inet6Address$Inet6AddressHolder";
    vm.load_with(Loader::Boot, h6)?;
    let holder6 = vm
        .heap
        .get::<u32>(ia, vm.off("java/net/Inet6Address", "holder6"));
    let bytes = vm.heap.get::<u32>(holder6, vm.off(h6, "ipaddress"));
    let b = super::zip::array_bytes(vm, bytes, 0, 16)?;
    if b.iter().all(|&x| x == 0) {
        return Ok([0; 4]);
    }
    if b[..15].iter().all(|&x| x == 0) && b[15] == 1 {
        return Ok([127, 0, 0, 1]);
    }
    if b[..10].iter().all(|&x| x == 0) && b[10] == 0xff && b[11] == 0xff {
        return Ok([b[12], b[13], b[14], b[15]]);
    }
    let e = "java.net.SocketException";
    Err(Abort::exception(e, "Protocol family unavailable"))
}

/// `new Inet4Address()` with its address set, as net_util.c's
/// NET_SockaddrToInetAddress makes one.
fn new_inet4(vm: &mut Vm, t: &mut Thread, a: [u8; 4]) -> Result<Ref, Abort> {
    let c = vm.load_with(Loader::Boot, "java/net/Inet4Address")?;
    let ia = vm.construct(t, c, "()V", &[])?;
    let holder = vm.heap.get::<u32>(ia, vm.off(INET, "holder"));
    let at = vm.off(HOLDER, "address");
    vm.heap.put::<i32>(holder, at, i32::from_be_bytes(a));
    vm.heap.put::<i32>(holder, vm.off(HOLDER, "family"), IPV4);
    Ok(ia)
}

/// `new InetSocketAddress(address, port)`.
fn socket_address(vm: &mut Vm, t: &mut Thread, a: V4) -> Result<Ref, Abort> {
    let ia = new_inet4(vm, t, a.addr)?;
    let c = vm.load_with(Loader::Boot, "java/net/InetSocketAddress")?;
    let args = [u64::from(ia), u64::from(a.port)];
    vm.construct(t, c, "(Ljava/net/InetAddress;I)V", &args)
}
