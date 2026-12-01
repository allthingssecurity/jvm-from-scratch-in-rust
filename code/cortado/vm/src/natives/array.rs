//! java.lang.reflect.Array.get and set (chapter 20: Spring's binder
//! boxes a primitive's default value with Array.get), after HotSpot's
//! Reflection::array_get and array_set: elements are boxed on the way
//! out, unboxed and widened (JLS 5.1.2) on the way in.
use super::{Native, npe, r, reference};
use crate::abort::Abort;
use crate::heap::Ref;
use crate::object::{self, Kind};
use crate::runtime::Vm;

const ARRAY: &str = "java/lang/reflect/Array";

pub(super) fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    let f: Native = match (class, name, desc) {
        (ARRAY, "get", "(Ljava/lang/Object;I)Ljava/lang/Object;") => {
            |vm, t, a| {
                let (arr, i) = (r(a[0]), a[1] as i32);
                let (kind, at) = element(vm, arr, i)?;
                let v = object::load(&vm.heap, arr, at, kind);
                if kind == Kind::Ref {
                    return Ok(v);
                }
                Ok(reference(vm.box_value(t, kind, v)?))
            }
        }
        (ARRAY, "set", "(Ljava/lang/Object;ILjava/lang/Object;)V") => {
            |vm, _, a| {
                let (arr, i, v) = (r(a[0]), a[1] as i32, r(a[2]));
                let (kind, at) = element(vm, arr, i)?;
                let bits = if kind == Kind::Ref {
                    check_store(vm, arr, v)?;
                    u64::from(v)
                } else {
                    widen(vm, v, kind)?
                };
                object::store(&vm.heap, arr, at, kind, bits);
                Ok(0)
            }
        }
        _ => return None,
    };
    Some(f)
}

fn illegal(m: &str) -> Abort {
    Abort::exception("java.lang.IllegalArgumentException", m)
}

/// The element kind of array `arr` and the offset of element `i`.
fn element(vm: &Vm, arr: Ref, i: i32) -> Result<(Kind, usize), Abort> {
    if arr == 0 {
        return Err(npe());
    }
    let Some(a) = vm.classes[vm.class_id_of(arr)].array else {
        return Err(illegal("Argument is not an array"));
    };
    let len = vm.heap.get::<i32>(arr, object::LENGTH);
    if i < 0 || i >= len {
        let e = "java.lang.ArrayIndexOutOfBoundsException";
        return Err(Abort::exception(e, ""));
    }
    Ok((
        a.elem,
        object::array_base(a.elem) + i as usize * a.elem.size(),
    ))
}

/// A reference stored into an array must fit its component type.
fn check_store(vm: &Vm, arr: Ref, v: Ref) -> Result<(), Abort> {
    if v == 0 {
        return Ok(());
    }
    let a = vm.classes[vm.class_id_of(arr)].array;
    let Some(component) = a.and_then(|a| a.component) else {
        return Ok(());
    };
    if vm.is_subtype(vm.class_id_of(v), component) {
        Ok(())
    } else {
        Err(illegal("array element type mismatch"))
    }
}

/// The primitive in box `v`, widened to `to` (JLS 5.1.2), as a slot.
fn widen(vm: &Vm, v: Ref, to: Kind) -> Result<u64, Abort> {
    if v == 0 {
        return Err(illegal(""));
    }
    let from = match vm.classes[vm.class_id_of(v)].name.as_str() {
        "java/lang/Boolean" => Kind::Boolean,
        "java/lang/Byte" => Kind::Byte,
        "java/lang/Character" => Kind::Char,
        "java/lang/Short" => Kind::Short,
        "java/lang/Integer" => Kind::Int,
        "java/lang/Long" => Kind::Long,
        "java/lang/Float" => Kind::Float,
        "java/lang/Double" => Kind::Double,
        _ => return Err(illegal("argument type mismatch")),
    };
    let id = vm.class_id_of(v);
    let d = from.letter().to_string();
    let Some((_, f)) = vm.find_field(id, "value", &d) else {
        return Err(illegal("argument type mismatch"));
    };
    let raw = object::load(&vm.heap, v, f.offset, from);
    // An integral value as i64, a floating one as f64.
    let as_long = |k: Kind| -> i64 {
        match k {
            Kind::Long => raw as i64,
            Kind::Char => i64::from(raw as u16),
            _ => i64::from(raw as i32),
        }
    };
    let ok = from == to
        || matches!(
            (from, to),
            (Kind::Byte, Kind::Short | Kind::Int | Kind::Long)
                | (Kind::Short | Kind::Char, Kind::Int)
                | (Kind::Short | Kind::Char | Kind::Int, Kind::Long)
                | (
                    Kind::Byte | Kind::Short | Kind::Char | Kind::Int,
                    Kind::Float | Kind::Double
                )
                | (Kind::Long, Kind::Float | Kind::Double)
                | (Kind::Float, Kind::Double)
        );
    if !ok {
        return Err(illegal("argument type mismatch"));
    }
    if from == to {
        return Ok(raw);
    }
    Ok(match to {
        Kind::Short | Kind::Int => super::int(as_long(from) as i32),
        Kind::Long => as_long(from) as u64,
        Kind::Float => {
            let x = if from == Kind::Long {
                as_long(from) as f32
            } else {
                as_long(from) as i32 as f32
            };
            u64::from(x.to_bits())
        }
        Kind::Double => {
            let x = match from {
                Kind::Float => f64::from(f32::from_bits(raw as u32)),
                _ => as_long(from) as f64,
            };
            x.to_bits()
        }
        _ => raw,
    })
}
