//! Direct ByteBuffers the VM makes itself (chapter 20): the map of
//! lib/modules that the JDK's own jimage reader reads resources from,
//! and the performance counters (jdk.internal.perf.Perf) that ZipFile
//! and the class loaders count in.
//!
//! JNI's NewDirectByteBuffer runs DirectByteBuffer's private constructor
//! (long address, long capacity); cortado does the same, with an address
//! from memory.rs, which Unsafe's accesses resolve as for any other block.
use super::{Native, nothing, r, reference};
use crate::abort::Abort;
use crate::class::Loader;
use crate::heap::Ref;
use crate::interp::Thread;
use crate::runtime::Vm;

const PERF: &str = "jdk/internal/perf/Perf";
const BUFFER: &str = "java/nio/Buffer";

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        // getNativeMap(String imagePath): HotSpot hands back the mapping
        // libjimage made when the VM started (JVM_... in jimage.cpp);
        // cortado maps the file now, privately, once per path.
        ("jdk/internal/jimage/NativeImageBuffer", "getNativeMap") => {
            |vm, t, a| {
                let path = vm.string(r(a[0]));
                let known = vm.native.lock().unwrap().maps.get(&path).copied();
                if let Some((at, len)) = known {
                    return Ok(reference(direct(vm, t, at, len)?));
                }
                let Ok(c) = std::ffi::CString::new(path.clone()) else {
                    return Ok(0);
                };
                // No map means null: BasicImageReader then maps the
                // file itself through FileChannel.
                let Ok(m) = crate::os::Mapping::of_file(&c) else {
                    return Ok(0);
                };
                let len = m.len() as u64;
                let at = vm.memory.lock().unwrap().map(m);
                vm.native.lock().unwrap().maps.insert(path, (at, len));
                Ok(reference(direct(vm, t, at, len)?))
            }
        }
        // defineClass2(ClassLoader loader, String name, ByteBuffer data,
        // int off, int len, ProtectionDomain pd, String source): a class
        // from a direct buffer (ClassLoader.c uses GetDirectBufferAddress;
        // the JDK passes a heap buffer's array to defineClass1 instead).
        // The JDK's module readers define classes this way from the
        // lib/modules map.
        ("java/lang/ClassLoader", "defineClass2") => |vm, _, a| {
            let buf = r(a[2]);
            let address = vm.heap.get::<i64>(buf, vm.off(BUFFER, "address"));
            let (off, len) = (a[3] as i32, a[4] as i32);
            let at = (address as u64).wrapping_add(off as u64);
            let bytes = super::zip::memory_bytes(vm, at, len)?;
            super::loader::define(vm, a, &bytes)
        },
        (PERF, "registerNatives") | (PERF, "detach") => nothing,
        // createLong(String name, int variability, int units, long value):
        // an 8-byte counter. HotSpot puts it in the hsperfdata file that
        // jstat reads; cortado keeps it in memory only.
        (PERF, "createLong") => |vm, t, a| {
            let at = {
                let mut mem = vm.memory.lock().unwrap();
                let at = mem.allocate(8);
                if let Some(b) = mem.bytes(at, 8) {
                    b.copy_from_slice(&a[4].to_le_bytes());
                }
                at
            };
            Ok(reference(direct(vm, t, at, 8)?))
        },
        // createByteArray(String name, int variability, int units,
        // byte[] value, int maxLength)
        (PERF, "createByteArray") => |vm, t, a| {
            let max = (a[5] as i32).max(0);
            let v = r(a[4]);
            let n = if v == 0 {
                0
            } else {
                vm.heap.get::<i32>(v, crate::object::LENGTH).min(max)
            };
            let value = super::zip::array_bytes(vm, v, 0, n)?;
            let at = {
                let mut mem = vm.memory.lock().unwrap();
                let at = mem.allocate(max as u64);
                if let Some(b) = mem.bytes(at, value.len()) {
                    b.copy_from_slice(&value);
                }
                at
            };
            Ok(reference(direct(vm, t, at, max as u64)?))
        },
        (PERF, "highResCounter") => |_, _, _| Ok(nanos()),
        (PERF, "highResFrequency") => |_, _, _| Ok(1_000_000_000),
        (PERF, "attach0") => |_, _, _| {
            let e = "java.io.IOException";
            Err(Abort::exception(e, "no hsperfdata: cortado keeps none"))
        },
        _ => return None,
    };
    Some(f)
}

/// `new DirectByteBuffer(address, capacity)`, as NewDirectByteBuffer.
fn direct(
    vm: &mut Vm,
    t: &mut Thread,
    at: u64,
    len: u64,
) -> Result<Ref, Abort> {
    let c = vm.load_with(Loader::Boot, "java/nio/DirectByteBuffer")?;
    vm.construct(t, c, "(JJ)V", &[at, 0, len, 0])
}

/// A monotonic clock in nanoseconds.
fn nanos() -> u64 {
    use std::sync::OnceLock;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_nanos() as u64
}
