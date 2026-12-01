//! Files beyond chapter 12's FileInputStream (chapter 20):
//! RandomAccessFile, which ZipFile reads every jar with, the part of
//! sun.nio.fs.UnixNativeDispatcher that java.nio.file's Files and Path
//! reach in a Spring Boot start, and two more java.io.File questions.
//!
//! sun.nio.fs passes paths as addresses of NUL-terminated bytes that
//! Unsafe handed out (sun.nio.fs.NativeBuffer), and throws UnixException
//! with errno, which the Java side turns into NoSuchFileException and
//! the rest. cortado tells sun.nio.fs that it has none of the *at system
//! calls (init returns 0), so the JDK uses opendir and stat by path.
use super::{Native, boolean, int, nothing, r, reference};
use crate::abort::Abort;
use crate::class::Loader;
use crate::heap::Ref;
use crate::interp::Thread;
use crate::os::{self, Errno};
use crate::runtime::Vm;
use std::ffi::CString;
use std::io::{Read, Seek, SeekFrom, Write};

/// The directories opendir0 opened, by handle - 1.
#[derive(Default)]
pub(crate) struct Dirs(Vec<Option<std::fs::ReadDir>>);

const RAF: &str = "java/io/RandomAccessFile";
const UND: &str = "sun/nio/fs/UnixNativeDispatcher";

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        (RAF, "initIDs") => nothing,
        // open0(String name, int mode): RandomAccessFile's O_RDONLY 1,
        // O_RDWR 2, O_SYNC 4, O_DSYNC 8.
        (RAF, "open0") => |vm, _, a| {
            let path = vm.string(r(a[1]));
            let mode = a[2] as i32;
            let mut o = std::fs::OpenOptions::new();
            o.read(true);
            if mode & 2 != 0 {
                o.write(true).create(true).truncate(false);
            }
            let file = o
                .open(&path)
                .ok()
                .filter(|f| f.metadata().is_ok_and(|m| !m.is_dir()));
            let Some(file) = file else {
                let why = if std::path::Path::new(&path).is_dir() {
                    "Is a directory"
                } else {
                    "No such file or directory"
                };
                let e = "java.io.FileNotFoundException";
                return Err(Abort::exception(e, format!("{path} ({why})")));
            };
            let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
            vm.files
                .lock()
                .unwrap()
                .insert(fd, std::sync::Arc::new(file));
            vm.set_fd(r(a[0]), fd);
            Ok(0)
        },
        (RAF, "read0") => |vm, _, a| {
            let mut b = [0u8];
            let f = vm.file(vm.fd_of(r(a[0])))?;
            let n = (&*f).read(&mut b);
            Ok(int(if n.map_err(io_error)? == 0 {
                -1
            } else {
                i32::from(b[0])
            }))
        },
        (RAF, "readBytes0") => |vm, _, a| {
            let (b, off, len) = (r(a[1]), a[2] as i32, a[3] as i32);
            super::zip::array_range(vm, b, off, len)?;
            let mut buf = vec![0u8; len as usize];
            let f = vm.file(vm.fd_of(r(a[0])))?;
            let n = (&*f).read(&mut buf).map_err(io_error)?;
            if n == 0 && len > 0 {
                return Ok(int(-1));
            }
            let at = crate::object::array_base(crate::object::Kind::Byte);
            vm.heap.put_bytes(b, at + off as usize, &buf[..n]);
            Ok(int(n as i32))
        },
        (RAF, "write0") => |vm, _, a| {
            let f = vm.file(vm.fd_of(r(a[0])))?;
            let mut f = &*f;
            f.write_all(&[a[1] as u8]).map_err(io_error)?;
            Ok(0)
        },
        (RAF, "writeBytes0") => |vm, _, a| {
            let b =
                super::zip::array_bytes(vm, r(a[1]), a[2] as i32, a[3] as i32)?;
            let f = vm.file(vm.fd_of(r(a[0])))?;
            let mut f = &*f;
            f.write_all(&b).map_err(io_error)?;
            Ok(0)
        },
        (RAF, "getFilePointer") => |vm, _, a| {
            let f = vm.file(vm.fd_of(r(a[0])))?;
            let mut f = &*f;
            f.stream_position().map_err(io_error)
        },
        (RAF, "seek0") => |vm, _, a| {
            let f = vm.file(vm.fd_of(r(a[0])))?;
            let mut f = &*f;
            f.seek(SeekFrom::Start(a[1])).map_err(io_error)?;
            Ok(0)
        },
        (RAF, "length0") => |vm, _, a| {
            let f = vm.file(vm.fd_of(r(a[0])))?;
            Ok(f.metadata().map_err(io_error)?.len())
        },
        (RAF, "setLength0") => |vm, _, a| {
            let f = vm.file(vm.fd_of(r(a[0])))?;
            f.set_len(a[1]).map_err(io_error)?;
            Ok(0)
        },
        // java.io.File's mkdir and delete.
        ("java/io/UnixFileSystem", "createDirectory0") => |vm, _, a| {
            let p = vm.file_path(r(a[1]));
            Ok(boolean(std::fs::create_dir(p).is_ok()))
        },
        ("java/io/UnixFileSystem", "delete0") => |vm, _, a| {
            let p = vm.file_path(r(a[1]));
            let ok = std::fs::remove_file(&p).is_ok()
                || std::fs::remove_dir(&p).is_ok();
            Ok(boolean(ok))
        },
        _ => return nio_fs(class, name),
    };
    Some(f)
}

/// sun.nio.fs.UnixNativeDispatcher, the part a Spring Boot start uses.
fn nio_fs(class: &str, name: &str) -> Option<Native> {
    if class != UND {
        return None;
    }
    let f: Native = match name {
        // No SUPPORTS_OPENAT (2), no xattr, no birth time.
        "init" => |_, _, _| Ok(0),
        "getcwd" => |vm, t, _| {
            let d = std::env::current_dir().map_err(|_| Errno(libc::ENOENT));
            let d = unix(vm, t, d)?;
            use std::os::unix::ffi::OsStrExt;
            Ok(reference(vm.new_bytes(d.as_os_str().as_bytes())?))
        },
        "strerror" => |vm, _, a| {
            let m = Errno(a[0] as i32).message();
            Ok(reference(vm.new_bytes(m.as_bytes())?))
        },
        // open0(long path, int flags, int mode)
        "open0" => |vm, t, a| {
            let p = c_path(vm, a[0])?;
            let r = os::open(&p, a[2] as i32, a[3] as u32);
            Ok(int(unix(vm, t, r)?))
        },
        "close0" => |vm, t, a| match os::close(a[0] as i32) {
            Ok(()) | Err(Errno(libc::EINTR)) => Ok(0),
            Err(e) => unix(vm, t, Err(e)),
        },
        "dup" => |vm, t, a| {
            let r = os::dup(a[0] as i32);
            Ok(int(unix(vm, t, r)?))
        },
        // stat0(long path, UnixFileAttributes attrs): errno, or 0.
        "stat0" => |vm, _, a| {
            let p = c_path(vm, a[0])?;
            match os::stat(&p, true) {
                Ok(s) => {
                    put_stat(vm, r(a[2]), &s);
                    Ok(0)
                }
                Err(e) => Ok(int(e.0)),
            }
        },
        "lstat0" => |vm, t, a| {
            let p = c_path(vm, a[0])?;
            let s = unix(vm, t, os::stat(&p, false))?;
            put_stat(vm, r(a[2]), &s);
            Ok(0)
        },
        // access0(long path, int amode): errno, or 0.
        "access0" => |vm, _, a| {
            let p = c_path(vm, a[0])?;
            Ok(int(os::access(&p, a[2] as i32).err().map_or(0, |e| e.0)))
        },
        "mkdir0" => |vm, t, a| {
            let p = c_path(vm, a[0])?;
            unix(vm, t, os::mkdir(&p, a[2] as u32))?;
            Ok(0)
        },
        "rmdir0" => |vm, t, a| {
            let p = c_path(vm, a[0])?;
            unix(vm, t, os::rmdir(&p))?;
            Ok(0)
        },
        "unlink0" => |vm, t, a| {
            let p = c_path(vm, a[0])?;
            unix(vm, t, os::unlink(&p))?;
            Ok(0)
        },
        "realpath0" => |vm, t, a| {
            let p = c_path(vm, a[0])?;
            use std::os::unix::ffi::{OsStrExt, OsStringExt};
            let path = std::ffi::OsString::from_vec(p.into_bytes());
            let r = std::fs::canonicalize(path).map_err(errno);
            let real = unix(vm, t, r)?;
            Ok(reference(vm.new_bytes(real.as_os_str().as_bytes())?))
        },
        "readlink0" => |vm, t, a| {
            let p = c_path(vm, a[0])?;
            use std::os::unix::ffi::{OsStrExt, OsStringExt};
            let path = std::ffi::OsString::from_vec(p.into_bytes());
            let target = unix(vm, t, std::fs::read_link(path).map_err(errno))?;
            Ok(reference(vm.new_bytes(target.as_os_str().as_bytes())?))
        },
        "opendir0" => |vm, t, a| {
            let p = c_path(vm, a[0])?;
            use std::os::unix::ffi::OsStringExt;
            let path = std::ffi::OsString::from_vec(p.into_bytes());
            let d = unix(vm, t, std::fs::read_dir(path).map_err(errno))?;
            let mut st = vm.native.lock().unwrap();
            st.dirs.0.push(Some(d));
            Ok(st.dirs.0.len() as u64)
        },
        // The next name, or null at the end. Rust's read_dir leaves out
        // "." and "..", which the JDK skips anyway.
        "readdir0" => |vm, t, a| {
            let i = (a[0] as usize).wrapping_sub(1);
            let next = match vm.native.lock().unwrap().dirs.0.get_mut(i) {
                Some(Some(d)) => d.next(),
                _ => Some(Err(std::io::Error::from_raw_os_error(libc::EBADF))),
            };
            match next {
                None => Ok(0),
                Some(Ok(e)) => {
                    use std::os::unix::ffi::OsStrExt;
                    let n = e.file_name();
                    Ok(reference(vm.new_bytes(n.as_bytes())?))
                }
                Some(Err(e)) => unix(vm, t, Err(errno(e))),
            }
        },
        "closedir" => |vm, _, a| {
            let i = (a[0] as usize).wrapping_sub(1);
            if let Some(d) = vm.native.lock().unwrap().dirs.0.get_mut(i) {
                *d = None;
            }
            Ok(0)
        },
        // read0(int fd, long address, int len) and write0.
        "read0" => |vm, t, a| {
            let at = a[1];
            let n = (a[3] as i32).max(0) as usize;
            let r = match vm.memory.lock().unwrap().bytes(at, n) {
                Some(b) => os::read(a[0] as i32, b),
                None => Err(Errno(libc::EFAULT)),
            };
            Ok(int(unix(vm, t, r)? as i32))
        },
        "write0" => |vm, t, a| {
            let at = a[1];
            let n = (a[3] as i32).max(0) as usize;
            let r = match vm.memory.lock().unwrap().bytes(at, n) {
                Some(b) => os::write(a[0] as i32, b),
                None => Err(Errno(libc::EFAULT)),
            };
            Ok(int(unix(vm, t, r)? as i32))
        },
        _ => return None,
    };
    Some(f)
}

fn io_error(e: std::io::Error) -> Abort {
    Abort::exception("java.io.IOException", e.to_string())
}

fn errno(e: std::io::Error) -> Errno {
    Errno(e.raw_os_error().unwrap_or(libc::EIO))
}

/// The value, or `throw new UnixException(errno)` as
/// UnixNativeDispatcher.c's throwUnixException does.
fn unix<T>(
    vm: &mut Vm,
    t: &mut Thread,
    r: Result<T, Errno>,
) -> Result<T, Abort> {
    match r {
        Ok(v) => Ok(v),
        Err(e) => {
            let c = vm.load_with(Loader::Boot, "sun/nio/fs/UnixException")?;
            let x = vm.construct(t, c, "(I)V", &[super::int(e.0)])?;
            Err(Abort::thrown(x))
        }
    }
}

/// The NUL-terminated path at `at` (a NativeBuffer).
fn c_path(vm: &mut Vm, at: u64) -> Result<CString, Abort> {
    let mut bytes = Vec::new();
    for i in 0..libc::PATH_MAX as u64 {
        let b = vm.memory.lock().unwrap().bytes(at + i, 1).map(|b| b[0]);
        match b {
            Some(0) => {
                return CString::new(bytes).map_err(|_| {
                    Abort::exception("java.lang.InternalError", "bad path")
                });
            }
            Some(x) => bytes.push(x),
            None => break,
        }
    }
    let e = format!("no path at {at:#x}");
    Err(Abort::exception("java.lang.InternalError", e))
}

/// UnixFileAttributes' fields, as copy_stat64_attributes fills them.
fn put_stat(vm: &mut Vm, o: Ref, s: &os::Stat) {
    const UFA: &str = "sun/nio/fs/UnixFileAttributes";
    let ints = [
        ("st_mode", s.mode),
        ("st_nlink", s.nlink),
        ("st_uid", s.uid),
        ("st_gid", s.gid),
    ];
    for (f, v) in ints {
        vm.heap.put::<i32>(o, vm.off(UFA, f), v);
    }
    let longs = [
        ("st_ino", s.ino),
        ("st_dev", s.dev),
        ("st_rdev", s.rdev),
        ("st_size", s.size),
        ("st_atime_sec", s.atime.0),
        ("st_atime_nsec", s.atime.1),
        ("st_mtime_sec", s.mtime.0),
        ("st_mtime_nsec", s.mtime.1),
        ("st_ctime_sec", s.ctime.0),
        ("st_ctime_nsec", s.ctime.1),
    ];
    for (f, v) in longs {
        vm.heap.put::<i64>(o, vm.off(UFA, f), v);
    }
}
