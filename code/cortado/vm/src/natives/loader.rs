//! java.lang.ClassLoader's natives (ClassLoader.c, JVM_DefineClassWithSource,
//! JVM_FindLoadedClass): the JDK's own class loader objects, written in
//! Java, ask the VM what they have loaded and give it the bytes of a
//! class to define. cortado's Boot, Platform and App loaders stand
//! behind the three built-in loader objects, and (chapter 20) a
//! `Loader::Program` behind each loader of the program's own.
use super::{Native, r, reference};
use crate::abort::Abort;
use crate::class::Loader;

const CL: &str = "java/lang/ClassLoader";

pub(super) fn lookup(class: &str, name: &str, _desc: &str) -> Option<Native> {
    let f: Native = match (class, name) {
        (CL, "findLoadedClass0") => |vm, _, a| {
            let Some(l) = vm.loader_of_object(r(a[0])) else {
                return Ok(0);
            };
            let n = vm.string(r(a[1])).replace('.', "/");
            if let Some(id) = vm.lookup(l, &n) {
                return Ok(reference(vm.mirror(id)?));
            }
            // The platform loader's own classes come from lib/modules.
            // HotSpot lets the JDK's Java code read them (ImageReader,
            // NIO, libnio); cortado defines the class when the platform
            // loader first asks whether it has it, so that the loader
            // finds it loaded and reads nothing.
            if l != Loader::Platform {
                return Ok(0);
            }
            let pkg = crate::class::package(&n);
            if vm.platform_module_of(pkg).is_none() {
                return Ok(0);
            }
            match vm.load_with(Loader::Platform, &n) {
                Ok(id) => Ok(reference(vm.mirror(id)?)),
                Err(e) if e.exception_class().is_some() => Ok(0),
                Err(e) => Err(e),
            }
        },
        // defineClass1(ClassLoader loader, String name, byte[] b, int off,
        //              int len, ProtectionDomain pd, String source)
        (CL, "defineClass1") => |vm, _, a| {
            let bytes = vm.byte_array(r(a[2]), a[3] as i32, a[4] as i32)?;
            define(vm, a, &bytes)
        },
        // No -ea or -esa: no assertion directives
        // (JVM_AssertionStatusDirectives).
        (CL, "retrieveDirectives") => |vm, t, _| {
            let id = vm.load_with(
                Loader::Boot,
                "java/lang/AssertionStatusDirectives",
            )?;
            let o = vm.construct(t, id, "()V", &[])?;
            let a = "java/lang/AssertionStatusDirectives";
            let strings = vm.new_ref_array("java/lang/String", &[])?;
            let bools = vm.array_class(Loader::Boot, "[Z")?;
            for f in ["classes", "packages"] {
                vm.heap.put_ref(o, vm.off(a, f), strings);
            }
            for f in ["classEnabled", "packageEnabled"] {
                let z = vm.new_array(bools, 0)?;
                vm.heap.put_ref(o, vm.off(a, f), z);
            }
            Ok(reference(o))
        },
        (NL, "findBuiltinLib") => |_, _, _| Ok(0),
        (NL, "load") => load_library,
        (NL, "unload") => |_, _, _| Ok(0),
        // findEntry0(long handle, String name): dlsym.
        ("jdk/internal/loader/NativeLibrary", "findEntry0") => |vm, _, a| {
            let handle = a[0] as usize;
            if handle == 0 {
                return Ok(0);
            }
            let name = vm.string(r(a[2]));
            Ok(crate::jni::symbol(handle, &name) as u64)
        },
        _ => return None,
    };
    Some(f)
}

/// defineClass1 and defineClass2 once they have the bytes: `a` holds
/// the loader, the name, the bytes' place, the ProtectionDomain and the
/// source. A loader of the program's own becomes a `Loader::Program`
/// the first time it defines a class (chapter 20; until then cortado
/// had only the JDK's three).
pub(super) fn define(
    vm: &mut crate::runtime::Vm,
    a: &[u64],
    bytes: &[u8],
) -> Result<u64, Abort> {
    let l = vm.loader_of_object_or_new(r(a[0]));
    let name = match r(a[1]) {
        0 => None,
        s => Some(vm.string(s).replace('.', "/")),
    };
    let source = match r(a[6]) {
        0 => "__JVM_DefineClass__".to_string(),
        s => vm.string(s),
    };
    let id = vm.define_by_loader(l, name.as_deref(), bytes, &source)?;
    let pd = r(a[5]);
    if pd != 0 {
        vm.protection_domains.lock().unwrap().insert(id, pd);
    }
    Ok(reference(vm.mirror(id)?))
}

const NL: &str = "jdk/internal/loader/NativeLibraries";
const IMPL: &str = "jdk/internal/loader/NativeLibraries$NativeLibraryImpl";

/// NativeLibraries.load(NativeLibraryImpl impl, String name, boolean
/// isBuiltin, boolean throwExceptionIfFail): dlopen the library, run its
/// JNI_OnLoad, and record its handle and JNI version (NativeLibraries.c).
/// A library the boot loader asks for (libnio, libzip...) stays closed:
/// java.base's natives are Rust in cortado, unless -Xjni:jdk.
fn load_library(
    vm: &mut crate::runtime::Vm,
    t: &mut crate::interp::Thread,
    a: &[u64],
) -> Result<u64, Abort> {
    let (lib, path, throw) = (r(a[0]), vm.string(r(a[1])), a[3] != 0);
    let from = vm.heap.get::<u32>(lib, vm.off(IMPL, "fromClass"));
    let loader = vm
        .class_of_mirror(from)
        .map_or(Loader::Boot, |c| vm.classes[c].loader);
    if loader == Loader::Boot && !vm.jdk_libraries {
        return Ok(1);
    }
    // The JDK's libraries are linked against HotSpot's libjvm.so (for
    // its JVM_ functions): it has to be there first, symbols global.
    let none = vm.globals.lock().unwrap().libraries.is_empty();
    if loader == Loader::Boot && none {
        let jvm = format!("{}/lib/server/libjvm.so", vm.props.java_home);
        let h = crate::jni::open_global(&jvm).map_err(|m| {
            Abort::exception("java.lang.UnsatisfiedLinkError", m)
        })?;
        if vm.trace.natives {
            eprintln!("[library] opened {jvm} (for the JDK's libraries)");
        }
        vm.globals.lock().unwrap().libraries.push((jvm, h));
    }
    let handle = match crate::jni::open_library(&path) {
        Ok(h) => h,
        Err(msg) if throw => {
            let e = "java.lang.UnsatisfiedLinkError";
            return Err(Abort::exception(e, format!("{path}: {msg}")));
        }
        Err(_) => return Ok(0),
    };
    if vm.trace.natives {
        eprintln!("[library] opened {path}");
    }
    vm.globals
        .lock()
        .unwrap()
        .libraries
        .push((path.clone(), handle));
    let version = vm.jni_on_load(t, handle, loader)?;
    let ok = [
        0x0001_0001,
        0x0001_0002,
        0x0001_0004,
        0x0001_0006,
        0x0001_0008,
    ]
    .contains(&version)
        || (0x0009_0000..=crate::jni::JNI_VERSION).contains(&version);
    if !ok {
        let e = "java.lang.UnsatisfiedLinkError";
        let msg = format!(
            "unsupported JNI version 0x{version:08X} required by {path}"
        );
        return Err(Abort::exception(e, msg));
    }
    vm.heap.put::<i32>(lib, vm.off(IMPL, "jniVersion"), version);
    vm.heap
        .put::<i64>(lib, vm.off(IMPL, "handle"), handle as i64);
    Ok(1)
}
