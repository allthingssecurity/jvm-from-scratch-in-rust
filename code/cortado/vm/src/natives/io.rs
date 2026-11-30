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
use std::io::{Read, Write};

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
            if vm.fd_of(r(a[0])) != 0 {
                return Err(Abort::unsupported("reading a file", 12));
            }
            let (b, off, len) = (r(a[1]), a[2] as i32, a[3] as i32);
            vm.byte_range(b, off, len)?;
            let mut buf = vec![0; len as usize];
            let n = std::io::stdin().read(&mut buf).map_err(|e| {
                Abort::exception("java.io.IOException", e.to_string())
            })?;
            if n == 0 && len > 0 {
                return Ok(int(-1));
            }
            let base = object::array_base(Kind::Byte) + off as usize;
            for (i, &x) in buf[..n].iter().enumerate() {
                vm.heap.put::<u8>(b, base + i, x);
            }
            Ok(int(n as i32))
        },
        _ => return None,
    };
    Some(f)
}

impl Vm {
    /// The file descriptor of a FileInputStream or FileOutputStream:
    /// its `fd` object's `fd` int.
    fn fd_of(&self, stream: Ref) -> i32 {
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
