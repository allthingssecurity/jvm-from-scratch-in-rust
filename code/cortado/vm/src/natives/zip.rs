//! java.util.zip's natives: Inflater, CRC32 and Adler32 (chapter 20).
//!
//! Since JDK 9, ZipFile reads a jar's central directory in Java (through
//! RandomAccessFile) and calls C only to inflate entries and to check
//! CRC-32s; libzip.so is zlib. cortado's are the zip crate. Inflater's
//! `long address` is an index into a table of the VM's, plus one, where
//! zlib's is a pointer to a z_stream; Java only hands it back.
use super::{Native, boolean, int, npe, r};
use crate::abort::Abort;
use crate::heap::Ref;
use crate::object::{self, Kind};
use crate::runtime::Vm;

/// The inflaters Java holds, by address - 1.
#[derive(Default)]
pub(crate) struct Inflaters(Vec<Option<zip::Inflater>>);

const INFLATER: &str = "java/util/zip/Inflater";

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        (INFLATER, "initIDs") => super::nothing,
        (INFLATER, "init") => |vm, _, a| {
            let inf = zip::Inflater::new(a[0] != 0);
            let t = &mut vm.native.lock().unwrap().inflaters.0;
            let i = match t.iter().position(|s| s.is_none()) {
                Some(i) => {
                    t[i] = Some(inf);
                    i
                }
                None => {
                    t.push(Some(inf));
                    t.len() - 1
                }
            };
            Ok(i as u64 + 1)
        },
        (INFLATER, "end") => |vm, _, a| {
            with_slot(vm, a[0], |s| *s = None)?;
            Ok(0)
        },
        (INFLATER, "reset") => |vm, _, a| {
            with_inflater(vm, a[0], |i| i.reset())?;
            Ok(0)
        },
        (INFLATER, "getAdler") => {
            |vm, _, a| Ok(int(with_inflater(vm, a[0], |i| i.adler())? as i32))
        }
        // setDictionary(long addr, byte[] b, int off, int len)
        (INFLATER, "setDictionary") => |vm, _, a| {
            let d = array_bytes(vm, r(a[2]), a[3] as i32, a[4] as i32)?;
            set_dictionary(vm, a[0], &d)
        },
        // setDictionaryBuffer(long addr, long buf, int len)
        (INFLATER, "setDictionaryBuffer") => |vm, _, a| {
            let d = memory_bytes(vm, a[2], a[4] as i32)?;
            set_dictionary(vm, a[0], &d)
        },
        // The four inflate natives: (this, long addr, input, output),
        // each side an array with offset and length, or an address
        // (a direct buffer) and a length.
        (INFLATER, "inflateBytesBytes") => |vm, _, a| {
            let input = array_bytes(vm, r(a[3]), a[4] as i32, a[5] as i32)?;
            let out = Out::Array(r(a[6]), a[7] as i32, a[8] as i32);
            inflate(vm, r(a[0]), a[1], &input, out)
        },
        (INFLATER, "inflateBytesBuffer") => |vm, _, a| {
            let input = array_bytes(vm, r(a[3]), a[4] as i32, a[5] as i32)?;
            let out = Out::Memory(a[6], a[8] as i32);
            inflate(vm, r(a[0]), a[1], &input, out)
        },
        (INFLATER, "inflateBufferBytes") => |vm, _, a| {
            let input = memory_bytes(vm, a[3], a[5] as i32)?;
            let out = Out::Array(r(a[6]), a[7] as i32, a[8] as i32);
            inflate(vm, r(a[0]), a[1], &input, out)
        },
        (INFLATER, "inflateBufferBuffer") => |vm, _, a| {
            let input = memory_bytes(vm, a[3], a[5] as i32)?;
            let out = Out::Memory(a[6], a[8] as i32);
            inflate(vm, r(a[0]), a[1], &input, out)
        },
        // CRC32.update(int crc, int b), updateBytes0(int crc, byte[] b,
        // int off, int len), updateByteBuffer0(int crc, long addr,
        // int off, int len); Adler32's are the same without the 0.
        ("java/util/zip/CRC32", "update") => |_, _, a| {
            let mut c = zip::Crc32::from(a[0] as u32);
            c.update(&[a[1] as u8]);
            Ok(int(c.value() as i32))
        },
        ("java/util/zip/CRC32", "updateBytes0") => |vm, _, a| {
            let b = array_bytes(vm, r(a[1]), a[2] as i32, a[3] as i32)?;
            let mut c = zip::Crc32::from(a[0] as u32);
            c.update(&b);
            Ok(int(c.value() as i32))
        },
        ("java/util/zip/CRC32", "updateByteBuffer0") => |vm, _, a| {
            let at = a[1].wrapping_add(a[3] as i32 as u64);
            let b = memory_bytes(vm, at, a[4] as i32)?;
            let mut c = zip::Crc32::from(a[0] as u32);
            c.update(&b);
            Ok(int(c.value() as i32))
        },
        ("java/util/zip/Adler32", "update") => |_, _, a| {
            let mut c = zip::Adler32::from(a[0] as u32);
            c.update(&[a[1] as u8]);
            Ok(int(c.value() as i32))
        },
        ("java/util/zip/Adler32", "updateBytes") => |vm, _, a| {
            let b = array_bytes(vm, r(a[1]), a[2] as i32, a[3] as i32)?;
            let mut c = zip::Adler32::from(a[0] as u32);
            c.update(&b);
            Ok(int(c.value() as i32))
        },
        ("java/util/zip/Adler32", "updateByteBuffer") => |vm, _, a| {
            let at = a[1].wrapping_add(a[3] as i32 as u64);
            let b = memory_bytes(vm, at, a[4] as i32)?;
            let mut c = zip::Adler32::from(a[0] as u32);
            c.update(&b);
            Ok(int(c.value() as i32))
        },
        _ => return None,
    };
    Some(f)
}

/// Runs `f` on the stream at `addr`'s slot, under the natives' lock
/// (chapter 15: the table is the VM's, shared by its threads).
fn with_slot<R>(
    vm: &Vm,
    addr: u64,
    f: impl FnOnce(&mut Option<zip::Inflater>) -> R,
) -> Result<R, Abort> {
    let i = (addr as usize).wrapping_sub(1);
    let mut st = vm.native.lock().unwrap();
    let s = st.inflaters.0.get_mut(i).ok_or_else(|| {
        let e = format!("Inflater: no stream at address {addr}");
        Abort::exception("java.lang.InternalError", e)
    })?;
    Ok(f(s))
}

/// Runs `f` on the live stream at `addr`.
fn with_inflater<R>(
    vm: &Vm,
    addr: u64,
    f: impl FnOnce(&mut zip::Inflater) -> R,
) -> Result<R, Abort> {
    with_slot(vm, addr, |s| s.as_mut().map(f))?.ok_or_else(|| {
        let e = format!("Inflater: stream {addr} was ended");
        Abort::exception("java.lang.InternalError", e)
    })
}

/// Inflater.c's checkSetDictionaryResult: a wrong dictionary is an
/// IllegalArgumentException.
fn set_dictionary(vm: &mut Vm, addr: u64, d: &[u8]) -> Result<u64, Abort> {
    with_inflater(vm, addr, |i| i.set_dictionary(d))?.map_err(|m| {
        Abort::exception("java.lang.IllegalArgumentException", m)
    })?;
    Ok(0)
}

enum Out {
    Array(Ref, i32, i32),
    Memory(u64, i32),
}

/// One inflate call, its result packed as Inflater.c packs it: input
/// used in bits 0-30, output in 31-61, finished in 62, needDict in 63.
fn inflate(
    vm: &mut Vm,
    this: Ref,
    addr: u64,
    input: &[u8],
    out: Out,
) -> Result<u64, Abort> {
    let len = match out {
        Out::Array(b, off, len) => {
            array_range(vm, b, off, len)?;
            len
        }
        Out::Memory(_, len) => len,
    };
    let mut buf = vec![0u8; len.max(0) as usize];
    let r = with_inflater(vm, addr, |i| i.inflate(input, &mut buf))?;
    let p = match r {
        Ok(p) => p,
        Err(e) => {
            // Inflater.c sets inputConsumed and outputConsumed before
            // it throws; cortado stops at a unit's start, so it reports
            // what was used before the call failed: nothing.
            for f in ["inputConsumed", "outputConsumed"] {
                if let Some((_, f)) =
                    vm.find_field(vm.class_id_of(this), f, "I")
                {
                    vm.heap.put::<i32>(this, f.offset, 0);
                }
            }
            let x = "java.util.zip.DataFormatException";
            return Err(Abort::exception(x, e.what));
        }
    };
    match out {
        Out::Array(b, off, _) => {
            let at = object::array_base(Kind::Byte) + off as usize;
            vm.heap.put_bytes(b, at, &buf[..p.written]);
        }
        Out::Memory(at, _) => {
            let mut mem = vm.memory.lock().unwrap();
            let m = mem.bytes(at, p.written).ok_or_else(|| bad_address(at))?;
            m.copy_from_slice(&buf[..p.written]);
        }
    }
    Ok(p.read as u64
        | (p.written as u64) << 31
        | boolean(p.finished) << 62
        | boolean(p.need_dict) << 63)
}

fn bad_address(at: u64) -> Abort {
    let e = format!("no memory was allocated at {at:#x}");
    Abort::exception("java.lang.InternalError", e)
}

/// Checks `off` and `len` against byte[] `b`, as the natives' callers in
/// Java have already done; a failure here is an exception anyway, not a
/// stray read.
pub(crate) fn array_range(
    vm: &Vm,
    b: Ref,
    off: i32,
    len: i32,
) -> Result<(), Abort> {
    if b == 0 {
        return Err(npe());
    }
    let n = vm.heap.get::<i32>(b, object::LENGTH);
    if off < 0 || len < 0 || i64::from(off) + i64::from(len) > i64::from(n) {
        let e = "java.lang.ArrayIndexOutOfBoundsException";
        return Err(Abort::exception(e, format!("{off}, {len} of {n}")));
    }
    Ok(())
}

/// A copy of `len` bytes of byte[] `b` from `off`.
pub(crate) fn array_bytes(
    vm: &Vm,
    b: Ref,
    off: i32,
    len: i32,
) -> Result<Vec<u8>, Abort> {
    array_range(vm, b, off, len)?;
    let at = object::array_base(Kind::Byte) + off as usize;
    Ok(vm.heap.bytes(b, at, len as usize))
}

/// A copy of `len` bytes at an address Unsafe handed out.
pub(crate) fn memory_bytes(
    vm: &mut Vm,
    at: u64,
    len: i32,
) -> Result<Vec<u8>, Abort> {
    let n = len.max(0) as usize;
    if n == 0 {
        return Ok(Vec::new());
    }
    let mut mem = vm.memory.lock().unwrap();
    let b = mem.bytes(at, n).ok_or_else(|| bad_address(at))?;
    Ok(b.to_vec())
}
