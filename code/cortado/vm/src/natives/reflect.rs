//! The few reflection natives the boot needs before chapter 12: who
//! called (Reflection.getCallerClass), and arrays made from a Class
//! object (java.lang.reflect.Array).
use super::{Native, int, r, reference};
use crate::abort::Abort;
use crate::heap::Ref;
use crate::mirror::kind_of;
use crate::object;
use classfile::Constant;

pub(super) fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    let f: Native = match (class, name, desc) {
        // JVM_GetCallerClass: the innermost frame is the caller-sensitive
        // method that asked; its caller is the answer, passing over
        // Method.invoke, the reflection machinery's own frames, and hidden
        // ones (LambdaForms).
        (
            "jdk/internal/reflect/Reflection",
            "getCallerClass",
            "()Ljava/lang/Class;",
        ) => |vm, t, _| {
            // Chapter 17: as Java sees the frames, inlined methods too.
            let frames = vm.expand(&t.frames);
            let caller = frames.iter().rev().skip(1).find(|f| {
                let c = &*f.method.class_name;
                !(c == "java/lang/reflect/Method" && f.method.name == "invoke")
                    && !c.starts_with("jdk/internal/reflect/")
                    && !f.method.hidden
            });
            match caller {
                Some(f) => Ok(reference(vm.mirror(f.method.class)?)),
                None => Ok(0),
            }
        },
        ("jdk/internal/reflect/Reflection", "getClassAccessFlags", _) => {
            |vm, _, a| {
                let c = vm.class_of_mirror(r(a[0]));
                Ok(int(c.map_or(0x411, |c| i32::from(vm.classes[c].access()))))
            }
        }
        // JVMS 5.4.4's nestmate test, which method handle lookups ask
        // for private members.
        ("jdk/internal/reflect/Reflection", "areNestMates", _) => |vm, _, a| {
            let (x, y) =
                (vm.class_of_mirror(r(a[0])), vm.class_of_mirror(r(a[1])));
            let (Some(x), Some(y)) = (x, y) else {
                return Ok(0);
            };
            Ok(u64::from(x == y || vm.nest_host(x) == vm.nest_host(y)))
        },
        ("java/lang/reflect/Array", "newArray", _) => |vm, _, a| {
            let (m, n) = (r(a[0]), a[1] as i32);
            let name = match vm.class_of_mirror(m) {
                Some(c) => {
                    let k = &vm.classes[c];
                    if k.array.is_some() {
                        format!("[{}", k.name)
                    } else {
                        format!("[L{};", k.name)
                    }
                }
                None => {
                    let p = vm.primitive_of(m).unwrap_or('V');
                    if kind_of(p).is_none() {
                        let e = "java.lang.IllegalArgumentException";
                        return Err(Abort::exception(e, ""));
                    }
                    format!("[{p}")
                }
            };
            let loader = vm
                .class_of_mirror(m)
                .map_or(crate::class::Loader::Boot, |c| vm.classes[c].loader);
            let class = vm.array_class(loader, &name)?;
            Ok(reference(vm.new_array(class, n)?))
        },
        ("java/lang/reflect/Array", "getLength", _) => |vm, _, a| {
            let o = r(a[0]);
            if o == 0 {
                return Err(super::npe());
            }
            if vm.classes[vm.class_id_of(o)].array.is_none() {
                let e = "java.lang.IllegalArgumentException";
                return Err(Abort::exception(e, "Argument is not an array"));
            }
            Ok(int(vm.heap.get::<i32>(o, object::LENGTH)))
        },
        _ => return constant_pool(class, name),
    };
    Some(f)
}

/// jdk.internal.reflect.ConstantPool, through which the JDK's annotation
/// parser reads constants (ConstantPool.c, JVM_ConstantPoolGetUTF8At and
/// friends). Each native gets the mirror and an index; a wrong index or
/// tag is an IllegalArgumentException, "Wrong type at constant pool
/// index", as in HotSpot.
fn constant_pool(class: &str, name: &str) -> Option<Native> {
    if class != super::lang::CONSTANT_POOL {
        return None;
    }
    let f: Native = match name {
        "getSize0" => |vm, _, a| {
            let c = vm.pool_class(r(a[1]))?;
            Ok(int(vm.classes[c].pool().count() as i32))
        },
        "getUTF8At0" => |vm, _, a| {
            let c = vm.pool_class(r(a[1]))?;
            let s = vm.classes[c].pool().utf8(a[2] as u16).map(str::to_string);
            let s = s.ok_or_else(wrong_type)?;
            Ok(reference(vm.intern(&s)?))
        },
        "getIntAt0" | "getLongAt0" | "getFloatAt0" | "getDoubleAt0" => {
            |vm, _, a| {
                let c = vm.pool_class(r(a[1]))?;
                match vm.classes[c].pool().get(a[2] as u16) {
                    Some(Constant::Integer(v)) => Ok(int(*v)),
                    Some(Constant::Long(v)) => Ok(*v as u64),
                    Some(Constant::Float(v)) => Ok(u64::from(v.to_bits())),
                    Some(Constant::Double(v)) => Ok(v.to_bits()),
                    _ => Err(wrong_type()),
                }
            }
        }
        "getStringAt0" => |vm, _, a| {
            let c = vm.pool_class(r(a[1]))?;
            let pool = vm.classes[c].pool();
            let Some(Constant::String { utf8 }) = pool.get(a[2] as u16) else {
                return Err(wrong_type());
            };
            let s = pool.utf8(*utf8).unwrap_or("").to_string();
            Ok(reference(vm.intern(&s)?))
        },
        "getClassAt0" => |vm, _, a| {
            let c = vm.pool_class(r(a[1]))?;
            let n = vm.classes[c].pool().class_name(a[2] as u16);
            let n = n.ok_or_else(wrong_type)?.to_string();
            let k = vm.classes[c];
            let id = vm.load_from(k, &n)?;
            Ok(reference(vm.mirror(id)?))
        },
        _ => return None,
    };
    Some(f)
}

fn wrong_type() -> Abort {
    let e = "java.lang.IllegalArgumentException";
    Abort::exception(e, "Wrong type at constant pool index")
}

impl crate::runtime::Vm {
    /// The class whose constant pool a ConstantPool object reads.
    fn pool_class(&self, mirror: Ref) -> Result<crate::class::ClassId, Abort> {
        self.class_of_mirror(mirror)
            .filter(|&c| self.classes[c].file.is_some())
            .ok_or_else(wrong_type)
    }
}
