//! jdk.internal.misc.Unsafe: reads, writes and compare-and-sets at an
//! offset in an object, or at an address outside the heap when the
//! object is null. Most of java.util.concurrent, the String code and the
//! I/O buffers stand on it. HotSpot binds these to its own C++
//! (JVM_RegisterJDKInternalMiscUnsafeMethods, unsafe.cpp); cortado's go
//! through the heap's checked access, or memory.rs for an address, so a
//! wrong offset is a panic, not a stray write.
use super::{Native, boolean, int, nothing, r, reference};
use crate::abort::Abort;
use crate::heap::Ref;
use crate::interp::Thread;
use crate::object::{self, Kind};
use crate::runtime::Vm;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const UNSAFE: &str = "jdk/internal/misc/Unsafe";

/// get and put for each type: `getInt(Object o, long offset)` and
/// `putInt(Object o, long offset, int x)`, and the Volatile versions,
/// which since chapter 15 are sequentially consistent accesses (the
/// Acquire, Release and Opaque ones are Java that calls these).
macro_rules! access {
    ($kind:expr, $vol:expr) => {
        (
            (|vm, _, a| get(vm, a, $kind, $vol)) as Native,
            (|vm, _, a| put(vm, a, $kind, $vol)) as Native,
        )
    };
}

pub(super) fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    if class != UNSAFE {
        return None;
    }
    let vol = name.ends_with("Volatile");
    let base = name.strip_suffix("Volatile").unwrap_or(name);
    let typed = |prefix: &str| -> Option<Kind> {
        Some(match base.strip_prefix(prefix)? {
            "Reference" => Kind::Ref,
            "Boolean" => Kind::Boolean,
            "Byte" => Kind::Byte,
            "Short" => Kind::Short,
            "Char" => Kind::Char,
            "Int" => Kind::Int,
            "Long" => Kind::Long,
            "Float" => Kind::Float,
            "Double" => Kind::Double,
            _ => return None,
        })
    };
    // Only the (Object, long) forms are native; getInt(long) is Java.
    if desc.starts_with("(Ljava/lang/Object;J") {
        let pair = |k: Kind| match (k, vol) {
            (Kind::Ref, false) => access!(Kind::Ref, false),
            (Kind::Boolean, false) => access!(Kind::Boolean, false),
            (Kind::Byte, false) => access!(Kind::Byte, false),
            (Kind::Short, false) => access!(Kind::Short, false),
            (Kind::Char, false) => access!(Kind::Char, false),
            (Kind::Int, false) => access!(Kind::Int, false),
            (Kind::Long, false) => access!(Kind::Long, false),
            (Kind::Float, false) => access!(Kind::Float, false),
            (Kind::Double, false) => access!(Kind::Double, false),
            (Kind::Ref, true) => access!(Kind::Ref, true),
            (Kind::Boolean, true) => access!(Kind::Boolean, true),
            (Kind::Byte, true) => access!(Kind::Byte, true),
            (Kind::Short, true) => access!(Kind::Short, true),
            (Kind::Char, true) => access!(Kind::Char, true),
            (Kind::Int, true) => access!(Kind::Int, true),
            (Kind::Long, true) => access!(Kind::Long, true),
            (Kind::Float, true) => access!(Kind::Float, true),
            (Kind::Double, true) => access!(Kind::Double, true),
        };
        if let Some(k) = typed("get") {
            return Some(pair(k).0);
        }
        if let Some(k) = typed("put") {
            return Some(pair(k).1);
        }
    }
    let f: Native = match name {
        "registerNatives" => nothing,
        // Unsafe_FullFence and the Java loadFence/storeFence that call it:
        // `mfence` on x86-64 (a locked instruction would do too).
        "fullFence" => |_, _, _| {
            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
            Ok(0)
        },
        // Compare-and-swap: one `lock cmpxchg` on an object's field, or,
        // for an address, under the lock of Unsafe's memory.
        "compareAndSetInt" => |vm, _, a| {
            let old = cas(vm, a, Kind::Int, a[4], a[5])?;
            Ok(boolean(old as u32 == a[4] as u32))
        },
        "compareAndExchangeInt" => |vm, _, a| cas(vm, a, Kind::Int, a[4], a[5]),
        "compareAndSetLong" => |vm, _, a| {
            let old = cas(vm, a, Kind::Long, a[4], a[6])?;
            Ok(boolean(old == a[4]))
        },
        "compareAndExchangeLong" => {
            |vm, _, a| cas(vm, a, Kind::Long, a[4], a[6])
        }
        "compareAndSetReference" => |vm, _, a| {
            let old = cas(vm, a, Kind::Ref, a[4], a[5])?;
            Ok(boolean(old as u32 == a[4] as u32))
        },
        "compareAndExchangeReference" => {
            |vm, _, a| cas(vm, a, Kind::Ref, a[4], a[5])
        }
        // HotSpot's find_field_offset: a field the class itself declares,
        // found by name; anything else is an InternalError.
        "objectFieldOffset1" => |vm, _, a| {
            let name = vm.string(r(a[2]));
            let c = vm.class_of_mirror(r(a[1]));
            let k = c.map(|c| &vm.classes[c]);
            let f = k.and_then(|k| {
                k.fields.iter().find(|f| f.name == name && !f.injected)
            });
            match f {
                Some(f) => Ok(f.offset as u64),
                None => Err(Abort::exception("java.lang.InternalError", name)),
            }
        },
        "arrayBaseOffset0" => |vm, _, a| {
            let k = elem(vm, r(a[1]))?;
            Ok(int(object::array_base(k) as i32))
        },
        "arrayIndexScale0" => |vm, _, a| {
            let k = elem(vm, r(a[1]))?;
            Ok(int(k.size() as i32))
        },
        "ensureClassInitialized0" => |vm, t, a| {
            if let Some(c) = vm.class_of_mirror(r(a[1])) {
                vm.initialize(t, c)?;
            }
            Ok(0)
        },
        "shouldBeInitialized0" => |vm, _, a| {
            let c = vm.class_of_mirror(r(a[1]));
            let done = c.is_none_or(|c| {
                vm.classes[c].state.get() == crate::class::State::Initialized
            });
            Ok(boolean(!done))
        },
        "allocateInstance" => |vm, t, a| allocate_instance(vm, t, r(a[1])),
        "throwException" => |_, _, a| Err(Abort::thrown(r(a[1]))),
        "allocateMemory0" => {
            |vm, _, a| Ok(vm.memory.lock().unwrap().allocate(a[1]))
        }
        "reallocateMemory0" => |vm, _, a| {
            let mut m = vm.memory.lock().unwrap();
            if a[1] == 0 {
                return Ok(m.allocate(a[3]));
            }
            m.reallocate(a[1], a[3]).ok_or_else(|| bad_address(a[1]))
        },
        "freeMemory0" => |vm, _, a| {
            if a[1] != 0 && !vm.memory.lock().unwrap().free(a[1]) {
                return Err(bad_address(a[1]));
            }
            Ok(0)
        },
        "setMemory0" => |vm, _, a| {
            let (o, off, n, v) = (r(a[1]), a[2] as i64, a[4], a[6] as u8);
            for i in 0..n as i64 {
                write(vm, o, off + i, Kind::Byte, u64::from(v))?;
            }
            Ok(0)
        },
        "copyMemory0" => |vm, _, a| {
            let (s, so, d, dof, n) =
                (r(a[1]), a[2] as i64, r(a[4]), a[5] as i64, a[7]);
            if s != 0 && d != 0 {
                vm.heap.copy(s, so as usize, d, dof as usize, n as usize);
                return Ok(0);
            }
            for i in 0..n as i64 {
                let b = read(vm, s, so + i, Kind::Byte)?;
                write(vm, d, dof + i, Kind::Byte, b)?;
            }
            Ok(0)
        },
        "getLoadAverage0" => |_, _, _| Ok(int(-1)),
        // LockSupport.park: waits for the thread's permit, a deadline or
        // an interrupt, as a safe thread (Unsafe_Park, Parker::park).
        // isAbsolute: `time` is a deadline in milliseconds since the
        // epoch; else nanoseconds from now, 0 for no limit.
        "park" => |vm, t, a| {
            let (absolute, time) = (a[1] as u32 != 0, a[2] as i64);
            let deadline = if absolute {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as i64);
                let ms = (time - now).max(0) as u64;
                Some(Instant::now() + Duration::from_millis(ms))
            } else if time > 0 {
                Some(Instant::now() + Duration::from_nanos(time as u64))
            } else {
                None
            };
            if absolute && deadline.is_some_and(|d| d <= Instant::now()) {
                return Ok(0);
            }
            let e = vm.thread_entry(vm.index);
            if e.interrupted.load(Ordering::Acquire) {
                return Ok(0);
            }
            vm.blocking(t, || {
                e.parker.park(deadline);
            });
            Ok(0)
        },
        "unpark" => |vm, _, a| {
            if r(a[1]) != 0
                && let Some(e) = vm.entry_of_object(r(a[1]))
            {
                e.parker.unpark();
            }
            Ok(0)
        },
        // The same for a java.lang.reflect.Field (chapter 15:
        // Thread$ThreadNumbering, the first class that asks, is loaded
        // when a program names no thread it starts).
        // Chapter 19: an instance field for the first, a static one for
        // the others, or IllegalArgumentException, as HotSpot's
        // find_field_offset and Unsafe_StaticFieldBase0 check.
        "objectFieldOffset0" => |vm, _, a| {
            let (c, slot) = reflected_field(vm, r(a[1]), false)?;
            Ok(vm.classes[c].fields[slot].offset as u64)
        },
        "staticFieldOffset0" => |vm, _, a| {
            let (c, slot) = reflected_field(vm, r(a[1]), true)?;
            Ok(vm.classes[c].fields[slot].offset as u64)
        },
        "staticFieldBase0" => |vm, _, a| {
            let (c, _) = reflected_field(vm, r(a[1]), true)?;
            // The block is made when the class is linked (preparation).
            vm.link(c)?;
            Ok(reference(vm.classes[c].statics.get()))
        },
        _ => return None,
    };
    Some(f)
}

/// The class and index of the field a java.lang.reflect.Field names, if
/// it is static or not as `want_static` says.
fn reflected_field(
    vm: &Vm,
    f: Ref,
    want_static: bool,
) -> Result<(usize, usize), Abort> {
    let (c, slot) = vm
        .reflected(f)
        .filter(|&(c, slot)| slot < vm.classes[c].fields.len())
        .ok_or_else(|| Abort::exception("java.lang.InternalError", "Field"))?;
    if vm.classes[c].fields[slot].is_static() != want_static {
        let e = "java.lang.IllegalArgumentException";
        return Err(Abort::exception(e, ""));
    }
    Ok((c, slot))
}

fn get(vm: &mut Vm, a: &[u64], k: Kind, vol: bool) -> Result<u64, Abort> {
    let (o, off) = (r(a[1]), a[2] as i64);
    if vol && o != 0 {
        return Ok(object::load_volatile(&vm.heap, o, off as usize, k));
    }
    read(vm, o, off, k)
}

fn put(vm: &mut Vm, a: &[u64], k: Kind, vol: bool) -> Result<u64, Abort> {
    let (o, off) = (r(a[1]), a[2] as i64);
    if vol && o != 0 {
        object::store_volatile(&vm.heap, o, off as usize, k, a[4]);
        return Ok(0);
    }
    write(vm, o, off, k, a[4])?;
    Ok(0)
}

/// Compare-and-swap of an int, a long or a reference at `a[2]` in object
/// `a[1]`, or at address `a[2]` if it is null: what was there.
fn cas(
    vm: &mut Vm,
    a: &[u64],
    k: Kind,
    old: u64,
    new: u64,
) -> Result<u64, Abort> {
    let (o, off) = (r(a[1]), a[2] as i64);
    if o != 0 {
        let h = &vm.heap;
        let off = off as usize;
        return Ok(match k {
            Kind::Long => h.cas::<i64>(o, off, old as i64, new as i64) as u64,
            _ => {
                let was = h.cas::<u32>(o, off, old as u32, new as u32);
                if k == Kind::Ref && was == old as u32 {
                    h.dirty(o); // the write barrier
                }
                u64::from(was)
            }
        });
    }
    let n = k.size();
    let mut m = vm.memory.lock().unwrap();
    let b = m
        .bytes(off as u64, n)
        .ok_or_else(|| bad_address(off as u64))?;
    let mut w = [0u8; 8];
    w[..n].copy_from_slice(b);
    let was = u64::from_le_bytes(w);
    let mask = if n == 8 { u64::MAX } else { (1 << (8 * n)) - 1 };
    if was & mask == old & mask {
        b.copy_from_slice(&new.to_le_bytes()[..n]);
    }
    Ok(was)
}

fn bad_address(at: u64) -> Abort {
    let e = format!("Unsafe: no memory was allocated at {at:#x}");
    Abort::exception("java.lang.InternalError", e)
}

/// The value of type `k` at `off` in object `o`, or at address `off`
/// if `o` is null, as a slot holds it.
fn read(vm: &mut Vm, o: Ref, off: i64, k: Kind) -> Result<u64, Abort> {
    if o != 0 {
        return Ok(object::load(&vm.heap, o, off as usize, k));
    }
    let mut m = vm.memory.lock().unwrap();
    let b = m
        .bytes(off as u64, k.size())
        .ok_or_else(|| bad_address(off as u64))?;
    let mut w = [0u8; 8];
    w[..b.len()].copy_from_slice(b);
    let v = u64::from_le_bytes(w);
    Ok(match k {
        Kind::Byte => int(i32::from(v as u8 as i8)),
        Kind::Short => int(i32::from(v as u16 as i16)),
        _ => v,
    })
}

fn write(vm: &mut Vm, o: Ref, off: i64, k: Kind, v: u64) -> Result<(), Abort> {
    if o != 0 {
        object::store(&vm.heap, o, off as usize, k, v);
        return Ok(());
    }
    let n = k.size();
    let mut m = vm.memory.lock().unwrap();
    let b = m
        .bytes(off as u64, n)
        .ok_or_else(|| bad_address(off as u64))?;
    let v = if k == Kind::Boolean { v & 1 } else { v };
    b.copy_from_slice(&v.to_le_bytes()[..n]);
    Ok(())
}

/// The element kind of an array class's Class object.
fn elem(vm: &Vm, m: Ref) -> Result<Kind, Abort> {
    let a = vm.class_of_mirror(m).and_then(|c| vm.classes[c].array);
    a.map(|a| a.elem).ok_or_else(|| {
        Abort::exception(
            "java.lang.IllegalArgumentException",
            "not an array class",
        )
    })
}

/// Unsafe.allocateInstance: an object whose constructor never runs, of a
/// class initialized first (Unsafe_AllocateInstance).
fn allocate_instance(
    vm: &mut Vm,
    t: &mut Thread,
    m: Ref,
) -> Result<u64, Abort> {
    let Some(c) = vm.class_of_mirror(m) else {
        let e = "java.lang.InstantiationException";
        return Err(Abort::exception(e, vm.mirror_name(m)));
    };
    vm.initialize(t, c)?;
    let o = vm.new_object(c).map_err(|e| match e.exception_class() {
        Some("java.lang.InstantiationError") => Abort::exception(
            "java.lang.InstantiationException",
            vm.mirror_name(m),
        ),
        _ => e,
    })?;
    Ok(reference(o))
}
