//! Class.getDeclaredClasses0, getNestMembers0 and
//! Executable.getParameters0 (chapter 20: Spring looks for nested
//! @Configuration classes with getDeclaredClasses, and names injected
//! parameters with getParameters), from the class file's InnerClasses,
//! NestMembers and MethodParameters attributes, as JVM_GetDeclaredClasses,
//! JVM_GetNestMembers and JVM_GetMethodParameters read them.
use super::{Native, r, reference};
use crate::abort::Abort;
use crate::class::ClassId;
use crate::interp::Thread;
use crate::runtime::Vm;
use classfile::Attribute;

const CLASS: &str = "java/lang/Class";

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    if class == "java/lang/reflect/Executable" && name == "getParameters0" {
        return Some(parameters);
    }
    if class != CLASS {
        return None;
    }
    let f: Native = match name {
        // The member classes this class declares: InnerClasses entries
        // whose outer class is this class. Arrays and primitive types
        // declare none.
        "getDeclaredClasses0" => |vm, _, a| {
            let Some(c) = vm.class_of_mirror(r(a[0])) else {
                return Ok(reference(vm.new_ref_array(CLASS, &[])?));
            };
            let names = attribute_names(vm, c, true);
            let loader = vm.classes[c].loader;
            let mut out = Vec::new();
            for n in names {
                let id = vm.load_with(loader, &n)?;
                out.push(vm.mirror(id)?);
            }
            Ok(reference(vm.new_ref_array(CLASS, &out)?))
        },
        // The nest: its host first, then the members the host lists
        // that load (HotSpot skips those that do not).
        "getNestMembers0" => |vm, _, a| {
            let Some(c) = vm.class_of_mirror(r(a[0])) else {
                return Ok(reference(vm.new_ref_array(CLASS, &[a[0] as u32])?));
            };
            let host = vm.nest_host(c);
            let mut out = vec![vm.mirror(host)?];
            let loader = vm.classes[host].loader;
            for n in attribute_names(vm, host, false) {
                match vm.load_with(loader, &n) {
                    Ok(id) => out.push(vm.mirror(id)?),
                    Err(e) if e.exception_class().is_some() => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(reference(vm.new_ref_array(CLASS, &out)?))
        },
        _ => return None,
    };
    Some(f)
}

/// The class names an attribute of class `c` lists: the member classes
/// of InnerClasses (`inner` true), or NestMembers.
fn attribute_names(vm: &Vm, c: ClassId, inner: bool) -> Vec<String> {
    let k = &vm.classes[c];
    let Some(f) = k.file.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for a in &f.attributes {
        match a {
            Attribute::InnerClasses(v) if inner => {
                for e in v {
                    if e.inner == 0
                        || f.pool.class_name(e.outer) != Some(&k.name)
                    {
                        continue;
                    }
                    if let Some(n) = f.pool.class_name(e.inner) {
                        out.push(n.to_string());
                    }
                }
            }
            Attribute::NestMembers(v) if !inner => {
                out.extend(
                    v.iter()
                        .filter_map(|&i| f.pool.class_name(i))
                        .map(str::to_string),
                );
            }
            _ => {}
        }
    }
    out
}

/// The Parameter objects of a Method or Constructor, or null when its
/// class file has no MethodParameters attribute (javac without
/// -parameters); Java then makes "arg0", "arg1"... itself.
fn parameters(vm: &mut Vm, _: &mut Thread, a: &[u64]) -> Result<u64, Abort> {
    let this = r(a[0]);
    let Some((c, slot)) = vm.reflected(this) else {
        return Ok(0);
    };
    let k = vm.classes[c];
    let Some(f) = k.file.as_ref() else {
        return Ok(0);
    };
    let Some(m) = f.methods.get(slot) else {
        return Ok(0);
    };
    let params = m.attributes.iter().find_map(|x| match x {
        Attribute::MethodParameters(v) => Some(v),
        _ => None,
    });
    let Some(params) = params else {
        return Ok(0);
    };
    const P: &str = "java/lang/reflect/Parameter";
    let id = vm.load_with(crate::class::Loader::Boot, P)?;
    vm.link(id)?;
    let mut out = Vec::new();
    for (i, p) in params.iter().enumerate() {
        let name = match p.name {
            0 => 0,
            n => match f.pool.utf8(n) {
                Some(s) => vm.intern(s)?,
                None => {
                    let e = "Wrong type at constant pool index";
                    let x = "java.lang.IllegalArgumentException";
                    return Err(Abort::exception(x, e));
                }
            },
        };
        let o = vm.new_object(id)?;
        vm.heap.put_ref(o, vm.off(P, "name"), name);
        vm.heap
            .put::<i32>(o, vm.off(P, "modifiers"), i32::from(p.access));
        vm.heap.put_ref(o, vm.off(P, "executable"), this);
        vm.heap.put::<i32>(o, vm.off(P, "index"), i as i32);
        out.push(o);
    }
    Ok(reference(vm.new_ref_array(P, &out)?))
}
