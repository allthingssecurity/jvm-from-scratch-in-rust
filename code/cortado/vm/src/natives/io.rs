//! java.io's natives for the three standard streams. System.out is a
//! PrintStream on a BufferedOutputStream on a FileOutputStream on file
//! descriptor 1; the bytes leave Java in FileOutputStream.writeBytes,
//! which libjava implements with write(2). cortado writes them with
//! Rust's standard streams, flushed each time, so that standard output
//! and standard error interleave as they do in HotSpot. Files are
//! chapter 12's.
use super::{Native, int, nothing, npe, r};
use crate::abort::Abort;
use crate::heap::Ref;
use crate::object::{self, Kind};
use crate::runtime::Vm;
use std::io::{Read, Seek, Write};

pub(super) fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    let f: Native = match (class, name, desc) {
        ("java/io/FileDescriptor", "initIDs", _)
        | ("java/io/FileInputStream", "initIDs", _)
        | ("java/io/FileOutputStream", "initIDs", _) => nothing,
        // A Windows handle; -1 elsewhere.
        ("java/io/FileDescriptor", "getHandle", _) => {
            |_, _, _| Ok(-1i64 as u64)
        }
        // Whether fd was opened with O_APPEND: not for the standard
        // streams cortado writes.
        ("java/io/FileDescriptor", "getAppend", _) => |_, _, _| Ok(0),
        ("java/io/FileOutputStream", "writeBytes", "([BIIZ)V") => |vm, _, a| {
            let fd = vm.fd_of(r(a[0]));
            let bytes = vm.byte_range(r(a[1]), a[2] as i32, a[3] as i32)?;
            let done = match fd {
                1 => std::io::stdout()
                    .write_all(&bytes)
                    .and_then(|_| std::io::stdout().flush()),
                2 => std::io::stderr().write_all(&bytes),
                _ => return Err(Abort::unsupported("writing to a file", 12)),
            };
            done.map_err(|e| {
                Abort::exception("java.io.IOException", e.to_string())
            })?;
            Ok(0)
        },
        ("java/io/FileInputStream", "readBytes", "([BII)I") => |vm, _, a| {
            let fd = vm.fd_of(r(a[0]));
            let (b, off, len) = (r(a[1]), a[2] as i32, a[3] as i32);
            vm.byte_range(b, off, len)?;
            let mut buf = vec![0; len as usize];
            let n = if fd == 0 {
                std::io::stdin().read(&mut buf)
            } else {
                (&*vm.file(fd)?).read(&mut buf)
            }
            .map_err(io_error)?;
            if n == 0 && len > 0 {
                return Ok(int(-1));
            }
            let base = object::array_base(Kind::Byte) + off as usize;
            for (i, &x) in buf[..n].iter().enumerate() {
                vm.heap.put::<u8>(b, base + i, x);
            }
            Ok(int(n as i32))
        },
        _ => return files(class, name),
    };
    Some(f)
}

/// Files, for the class loaders: FileInputStream on a file, the
/// UnixFileSystem questions File asks, and closing (io_util_md.c,
/// UnixFileSystem_md.c). cortado keeps each open file in a table under
/// its descriptor's number, so no Rust code needs a raw descriptor.
fn files(class: &str, name: &str) -> Option<Native> {
    const FIS: &str = "java/io/FileInputStream";
    const UFS: &str = "java/io/UnixFileSystem";
    let f: Native = match (class, name) {
        (UFS, "initIDs") => nothing,
        (FIS, "open0") => |vm, _, a| {
            let path = vm.string(r(a[1]));
            let file = std::fs::File::open(&path)
                .ok()
                .filter(|f| f.metadata().is_ok_and(|m| !m.is_dir()));
            let Some(file) = file else {
                let e = "java.io.FileNotFoundException";
                let why = if std::path::Path::new(&path).is_dir() {
                    "Is a directory"
                } else {
                    "No such file or directory"
                };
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
        (FIS, "read0") => |vm, _, a| {
            let mut b = [0u8];
            let n = (&*vm.file(vm.fd_of(r(a[0])))?).read(&mut b);
            Ok(int(if n.map_err(io_error)? == 0 {
                -1
            } else {
                i32::from(b[0])
            }))
        },
        (FIS, "available0") => |vm, _, a| {
            let f = vm.file(vm.fd_of(r(a[0])))?;
            let mut f = &*f;
            let len = f.metadata().map_err(io_error)?.len();
            let pos = f.stream_position().map_err(io_error)?;
            Ok(int(len.saturating_sub(pos).min(i32::MAX as u64) as i32))
        },
        (FIS, "length0") => |vm, _, a| {
            let f = vm.file(vm.fd_of(r(a[0])))?;
            Ok(f.metadata().map_err(io_error)?.len())
        },
        (FIS, "position0") => |vm, _, a| {
            let f = vm.file(vm.fd_of(r(a[0])))?;
            let mut f = &*f;
            f.stream_position().map_err(io_error)
        },
        (FIS, "skip0") => |vm, _, a| {
            let f = vm.file(vm.fd_of(r(a[0])))?;
            let mut f = &*f;
            let from = f.stream_position().map_err(io_error)?;
            let to = f
                .seek(std::io::SeekFrom::Current(a[1] as i64))
                .map_err(io_error)?;
            Ok(to.wrapping_sub(from))
        },
        ("java/io/FileDescriptor", "close0") => |vm, _, a| {
            let at = vm.off("java/io/FileDescriptor", "fd");
            let fd = vm.heap.get::<i32>(r(a[0]), at);
            if fd > 2 {
                // A File of Rust's (dropping it closes it), or a raw
                // descriptor from NIO (chapter 20).
                super::nio::close_fd(vm, fd)?;
            }
            vm.heap.put::<i32>(r(a[0]), at, -1);
            Ok(0)
        },
        ("java/io/FileCleanable", "cleanupClose0") => |vm, _, a| {
            super::nio::close_fd(vm, a[0] as i32)?;
            Ok(0)
        },
        // canonicalize_md.c: the real path of the longest part that
        // exists, with the rest appended as it is.
        (UFS, "canonicalize0") => |vm, _, a| {
            let p = vm.string(r(a[1]));
            let c = canonical(&p);
            Ok(super::reference(vm.new_string(&c)?))
        },
        (UFS, "getBooleanAttributes0") => |vm, _, a| {
            // BA_EXISTS 1, BA_REGULAR 2, BA_DIRECTORY 4 (FileSystem.java)
            let p = vm.file_path(r(a[1]));
            Ok(int(match std::fs::metadata(p) {
                Ok(m) if m.is_dir() => 0x5,
                Ok(m) if m.is_file() => 0x3,
                Ok(_) => 0x1,
                Err(_) => 0,
            }))
        },
        (UFS, "getLength0") => |vm, _, a| {
            let p = vm.file_path(r(a[1]));
            Ok(std::fs::metadata(p).map_or(0, |m| m.len()))
        },
        (UFS, "getLastModifiedTime0") => |vm, _, a| {
            let p = vm.file_path(r(a[1]));
            let t = std::fs::metadata(p).and_then(|m| m.modified());
            let ms = t
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            Ok(ms.map_or(0, |d| d.as_millis() as u64))
        },
        // ACCESS_READ 4, ACCESS_WRITE 2, ACCESS_EXECUTE 1: cortado
        // answers from the permission bits for the owner.
        (UFS, "checkAccess0") => |vm, _, a| {
            use std::os::unix::fs::PermissionsExt;
            let p = vm.file_path(r(a[1]));
            let want = (a[2] as u32 & 7) << 6;
            let m = std::fs::metadata(p).map(|m| m.permissions().mode());
            Ok(super::boolean(m.is_ok_and(|m| m & want == want)))
        },
        (UFS, "list0") => |vm, _, a| {
            let p = vm.file_path(r(a[1]));
            let Ok(dir) = std::fs::read_dir(p) else {
                return Ok(0);
            };
            let mut names: Vec<String> = dir
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            let mut refs = Vec::new();
            for n in names {
                refs.push(vm.new_string(&n)?);
            }
            Ok(super::reference(
                vm.new_ref_array("java/lang/String", &refs)?,
            ))
        },
        _ => return None,
    };
    Some(f)
}

fn io_error(e: std::io::Error) -> Abort {
    Abort::exception("java.io.IOException", e.to_string())
}

/// The canonical form of `p`: symbolic links, `.` and `..` resolved in
/// the part that exists.
fn canonical(p: &str) -> String {
    let path = std::path::Path::new(p);
    let mut head = path.to_path_buf();
    let mut tail = Vec::new();
    loop {
        if let Ok(c) = std::fs::canonicalize(&head) {
            let mut c = c;
            for t in tail.iter().rev() {
                c.push(t);
            }
            return c.display().to_string();
        }
        match (head.file_name().map(|n| n.to_owned()), head.parent()) {
            (Some(n), Some(parent)) => {
                tail.push(n);
                head = parent.to_path_buf();
            }
            _ => return p.to_string(),
        }
    }
}

impl Vm {
    /// The open file behind descriptor `fd`.
    pub(super) fn file(
        &mut self,
        fd: i32,
    ) -> Result<std::sync::Arc<std::fs::File>, Abort> {
        self.files.lock().unwrap().get(&fd).cloned().ok_or_else(|| {
            Abort::exception("java.io.IOException", "Stream Closed")
        })
    }

    pub(super) fn set_fd(&mut self, stream: Ref, fd: i32) {
        let desc = "Ljava/io/FileDescriptor;";
        let f = self.find_field(self.class_id_of(stream), "fd", desc);
        let Some((_, f)) = f else { return };
        let d = self.heap.get::<u32>(stream, f.offset);
        let at = self.off("java/io/FileDescriptor", "fd");
        self.heap.put::<i32>(d, at, fd);
    }

    /// File.path.
    pub(super) fn file_path(&self, file: Ref) -> String {
        let p = self.heap.get::<u32>(file, self.off("java/io/File", "path"));
        self.string(p)
    }

    /// The file descriptor of a FileInputStream or FileOutputStream:
    /// its `fd` object's `fd` int.
    pub(super) fn fd_of(&self, stream: Ref) -> i32 {
        let desc = "Ljava/io/FileDescriptor;";
        let f = self.find_field(self.class_id_of(stream), "fd", desc);
        let Some((_, f)) = f else { return -1 };
        let d = self.heap.get::<u32>(stream, f.offset);
        if d == 0 {
            return -1;
        }
        self.heap
            .get::<i32>(d, self.off("java/io/FileDescriptor", "fd"))
    }

    /// `len` bytes of byte[] `b` from `off`, checked as libjava checks
    /// them (outOfBounds in io_util.c).
    fn byte_range(&self, b: Ref, off: i32, len: i32) -> Result<Vec<u8>, Abort> {
        if b == 0 {
            return Err(npe());
        }
        let n = self.heap.get::<i32>(b, object::LENGTH);
        if off < 0 || len < 0 || i64::from(off) + i64::from(len) > i64::from(n)
        {
            let e = "java.lang.IndexOutOfBoundsException";
            return Err(Abort::exception(e, ""));
        }
        let base = object::array_base(Kind::Byte) + off as usize;
        Ok((0..len as usize)
            .map(|i| self.heap.get::<u8>(b, base + i))
            .collect())
    }
}
