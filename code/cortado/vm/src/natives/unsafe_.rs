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

const UNSAFE: &str = "jdk/internal/misc/Unsafe";

/// get and put for each type: `getInt(Object o, long offset)` and
/// `putInt(Object o, long offset, int x)`; the Volatile versions are the
/// same with one thread (chapter 15 is where they differ).
macro_rules! access {
    ($kind:expr) => {
        (
            (|vm, _, a| get(vm, a, $kind)) as Native,
            (|vm, _, a| put(vm, a, $kind)) as Native,
        )
    };
}

pub(super) fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    if class != UNSAFE {
        return None;
    }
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
        let pair = |k: Kind| match k {
            Kind::Ref => access!(Kind::Ref),
            Kind::Boolean => access!(Kind::Boolean),
            Kind::Byte => access!(Kind::Byte),
            Kind::Short => access!(Kind::Short),
            Kind::Char => access!(Kind::Char),
            Kind::Int => access!(Kind::Int),
            Kind::Long => access!(Kind::Long),
            Kind::Float => access!(Kind::Float),
            Kind::Double => access!(Kind::Double),
        };
        if let Some(k) = typed("get") {
            return Some(pair(k).0);
        }
        if let Some(k) = typed("put") {
            return Some(pair(k).1);
        }
    }
    let f: Native = match name {
        "registerNatives" | "fullFence" => nothing,
        "compareAndSetInt" => |vm, _, a| {
            let (o, off) = (r(a[1]), a[2] as i64);
            let v = read(vm, o, off, Kind::Int)?;
            let ok = v as u32 == a[4] as u32;
            if ok {
                write(vm, o, off, Kind::Int, a[5])?;
            }
            Ok(boolean(ok))
        },
        "compareAndExchangeInt" => |vm, _, a| {
            let (o, off) = (r(a[1]), a[2] as i64);
            let v = read(vm, o, off, Kind::Int)?;
            if v as u32 == a[4] as u32 {
                write(vm, o, off, Kind::Int, a[5])?;
            }
            Ok(v)
        },
        "compareAndSetLong" => |vm, _, a| {
            let (o, off) = (r(a[1]), a[2] as i64);
            let v = read(vm, o, off, Kind::Long)?;
            let ok = v == a[4];
            if ok {
                write(vm, o, off, Kind::Long, a[6])?;
            }
            Ok(boolean(ok))
        },
        "compareAndExchangeLong" => |vm, _, a| {
            let (o, off) = (r(a[1]), a[2] as i64);
            let v = read(vm, o, off, Kind::Long)?;
            if v == a[4] {
                write(vm, o, off, Kind::Long, a[6])?;
            }
            Ok(v)
        },
        "compareAndSetReference" => |vm, _, a| {
            let (o, off) = (r(a[1]), a[2] as i64);
            let v = read(vm, o, off, Kind::Ref)?;
            let ok = v as u32 == a[4] as u32;
            if ok {
                write(vm, o, off, Kind::Ref, a[5])?;
            }
            Ok(boolean(ok))
        },
        "compareAndExchangeReference" => |vm, _, a| {
            let (o, off) = (r(a[1]), a[2] as i64);
            let v = read(vm, o, off, Kind::Ref)?;
            if v as u32 == a[4] as u32 {
                write(vm, o, off, Kind::Ref, a[5])?;
            }
            Ok(v)
        },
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
        "allocateMemory0" => |vm, _, a| Ok(vm.memory.allocate(a[1])),
        "reallocateMemory0" => |vm, _, a| {
            if a[1] == 0 {
                return Ok(vm.memory.allocate(a[3]));
            }
            vm.memory
                .reallocate(a[1], a[3])
                .ok_or_else(|| bad_address(a[1]))
        },
        "freeMemory0" => |vm, _, a| {
            if a[1] != 0 && !vm.memory.free(a[1]) {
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
        "park" | "unpark" => {
            |_, _, _| Err(Abort::unsupported("Unsafe.park and unpark", 15))
        }
        "objectFieldOffset0" | "staticFieldOffset0" | "staticFieldBase0" => {
            |_, _, _| {
                let e = "Unsafe on a java.lang.reflect.Field";
                Err(Abort::unsupported(e, 12))
            }
        }
        _ => return None,
    };
    Some(f)
}

fn get(vm: &mut Vm, a: &[u64], k: Kind) -> Result<u64, Abort> {
    read(vm, r(a[1]), a[2] as i64, k)
}

fn put(vm: &mut Vm, a: &[u64], k: Kind) -> Result<u64, Abort> {
    write(vm, r(a[1]), a[2] as i64, k, a[4])?;
    Ok(0)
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
    let b = vm
        .memory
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
        object::store(&mut vm.heap, o, off as usize, k, v);
        return Ok(());
    }
    let n = k.size();
    let b = vm
        .memory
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
