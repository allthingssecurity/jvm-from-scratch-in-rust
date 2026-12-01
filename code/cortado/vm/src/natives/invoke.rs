//! java.lang.invoke's natives: MethodHandleNatives (registered by its
//! registerNatives; HotSpot binds them to its own C++, MHN_methods in
//! methodHandles.cpp) and ClassLoader.defineClass0, which defines the
//! classes Lookup.defineHiddenClass spins (JVM_LookupDefineClass).
//! invoke.rs and loader.rs do the work.
use super::{Native, nothing, r, reference};
use crate::abort::Abort;
use crate::heap::Ref;
use crate::interp::Thread;
use crate::runtime::Vm;

const MHN: &str = "java/lang/invoke/MethodHandleNatives";

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        (MHN, "registerNatives") => nothing,
        // Product builds of HotSpot have no named constants to report.
        (MHN, "getNamedCon") => |_, _, _| Ok(0),
        (MHN, "resolve") => |vm, _, a| {
            // resolve(MemberName self, Class<?> caller, int lookupMode,
            //         boolean speculativeResolve)
            Ok(reference(vm.resolve_member_name(r(a[0]), a[3] != 0)?))
        },
        (MHN, "expand") => |vm, _, a| {
            vm.expand_member_name(r(a[0]))?;
            Ok(0)
        },
        (MHN, "init") => |_, _, _| {
            let e = "a MemberName from a java.lang.reflect object";
            Err(Abort::unsupported(e, 12))
        },
        (MHN, "getMemberVMInfo") => {
            |vm, t, a| Ok(reference(vm.member_vm_info(t, r(a[0]))?))
        }
        (MHN, "objectFieldOffset") => {
            |vm, _, a| Ok(vm.member_field_offset(r(a[0]), false)? as u64)
        }
        (MHN, "staticFieldOffset") => {
            |vm, _, a| Ok(vm.member_field_offset(r(a[0]), true)? as u64)
        }
        (MHN, "staticFieldBase") => {
            |vm, _, a| Ok(reference(vm.member_static_base(r(a[0]))?))
        }
        // No compiled code depends on a call site yet (chapter 16), so
        // setting its target is a store.
        (MHN, "setCallSiteTargetNormal" | "setCallSiteTargetVolatile") => {
            |vm, _, a| {
                let at = vm.off("java/lang/invoke/CallSite", "target");
                vm.heap.put::<u32>(r(a[0]), at, r(a[1]));
                Ok(0)
            }
        }
        (MHN, "copyOutBootstrapArguments") => |_, _, _| {
            let e = "bootstrap arguments pulled by the JDK";
            Err(Abort::unsupported(e, 0))
        },
        // Reached only through reflection: a call from bytecode is linked
        // by the VM (HotSpot's MH_invoke_UOE).
        ("java/lang/invoke/MethodHandle", "invoke" | "invokeExact") => {
            |_, _, _| {
                let e = "java.lang.UnsupportedOperationException";
                Err(Abort::exception(
                    e,
                    "cannot reflectively invoke MethodHandle",
                ))
            }
        }
        ("java/lang/ClassLoader", "defineClass0") => define_class0,
        // The method handle code looks for pregenerated classes through
        // the JDK's boot loader object (ClassSpecializer.loadSpecies),
        // whose initializer gives the boot loader an unnamed module. With
        // no modules before chapter 12 there is nothing to tie it to.
        ("jdk/internal/loader/BootLoader", "setBootLoaderUnnamedModule0") => {
            nothing
        }
        // The class, if the boot loader can find it; null if not.
        ("java/lang/ClassLoader", "findBootstrapClass") => |vm, _, a| {
            let name = vm.string(r(a[0])).replace('.', "/");
            match vm.load_with(crate::class::Loader::Boot, &name) {
                Ok(id) => Ok(reference(vm.mirror(id)?)),
                Err(e) if e.exception_class().is_some() => Ok(0),
                Err(e) => Err(e),
            }
        },
        _ => return None,
    };
    Some(f)
}

/// ClassLoader.defineClass0(ClassLoader loader, Class<?> lookup,
/// String name, byte[] b, int off, int len, ProtectionDomain pd,
/// boolean initialize, int flags, Object classData).
fn define_class0(vm: &mut Vm, t: &mut Thread, a: &[u64]) -> Result<u64, Abort> {
    const NESTMATE: u64 = 0x1;
    const HIDDEN: u64 = 0x2;
    let (lookup, b, off, len) = (r(a[1]), r(a[3]), a[4] as i32, a[5] as i32);
    let (init, flags, data) = (a[7] != 0, a[8], r(a[9]));
    let Some(lookup) = vm.class_of_mirror(lookup) else {
        let e = "java.lang.IllegalArgumentException";
        return Err(Abort::exception(e, "a lookup class is needed"));
    };
    let bytes = vm.byte_array(b, off, len)?;
    let id = if flags & HIDDEN != 0 {
        vm.define_hidden(lookup, &bytes, flags & NESTMATE != 0)?
    } else {
        let name = vm.string(r(a[2])).replace('.', "/");
        vm.define_by_lookup(lookup, &name, &bytes)?
    };
    let m = vm.mirror(id)?;
    if data != 0 {
        let at = vm.off("java/lang/Class", "classData");
        vm.heap.put::<u32>(m, at, data);
    }
    vm.link(id)?;
    if init {
        vm.initialize(t, id)?;
    }
    Ok(reference(m))
}

impl Vm {
    /// `len` bytes of byte[] `b` from `off`.
    fn byte_array(&self, b: Ref, off: i32, len: i32) -> Result<Vec<u8>, Abort> {
        let n = self.heap.get::<i32>(b, crate::object::LENGTH);
        if off < 0 || len < 0 || i64::from(off) + i64::from(len) > i64::from(n)
        {
            let e = "java.lang.ArrayIndexOutOfBoundsException";
            return Err(Abort::exception(e, ""));
        }
        let base = crate::object::array_base(crate::object::Kind::Byte);
        let at = base + off as usize;
        Ok((0..len as usize)
            .map(|i| self.heap.get::<u8>(b, at + i))
            .collect())
    }
}
