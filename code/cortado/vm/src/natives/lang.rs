//! java.lang's natives: Object, System, Class, String, the bits of
//! floats and doubles, Runtime and Shutdown.
use super::{Native, boolean, int, nothing, npe, r, reference};
use crate::abort::Abort;
use crate::class::{ClassId, Loader};
use crate::heap::Ref;
use crate::interp::Thread;
use crate::mirror::{CLASS, PRIMITIVES};
use crate::object::{self, Kind};
use crate::runtime::Vm;
use classfile::{Attribute, access};
use std::io::Write;
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub(super) fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    let f: Native = match (class, name, desc) {
        ("java/lang/Object", "hashCode", "()I") => {
            |vm, _, a| Ok(int(vm.identity_hash(r(a[0]))))
        }
        ("java/lang/Object", "getClass", _) => |vm, _, a| {
            let id = vm.class_id_of(r(a[0]));
            Ok(reference(vm.mirror(id)?))
        },
        ("java/lang/Object", "clone", _) => {
            |vm, _, a| Ok(reference(vm.clone_object(r(a[0]))?))
        }
        // Monitors (chapter 15, monitor.rs). wait0 throws an
        // InterruptedException, with the interrupt cleared, if the thread
        // is interrupted before or while it waits (ObjectMonitor::wait).
        ("java/lang/Object", "notify", "()V") => |vm, _, a| {
            vm.notify(r(a[0]), false)?;
            Ok(0)
        },
        ("java/lang/Object", "notifyAll", "()V") => |vm, _, a| {
            vm.notify(r(a[0]), true)?;
            Ok(0)
        },
        ("java/lang/Object", "wait0", "(J)V") => |vm, t, a| {
            let ms = a[1] as i64;
            if ms < 0 {
                let e = "java.lang.IllegalArgumentException";
                return Err(Abort::exception(e, "timeout value is negative"));
            }
            if vm.wait(t, r(a[0]), ms)? {
                let e = "java.lang.InterruptedException";
                return Err(Abort::exception(e, ""));
            }
            Ok(0)
        },
        ("java/lang/System", "registerNatives", _) => nothing,
        ("java/lang/ClassLoader", "registerNatives", _) => nothing,
        ("java/lang/System", "currentTimeMillis", _) => |_, _, _| {
            let t = SystemTime::now().duration_since(UNIX_EPOCH);
            Ok(t.map_or(0, |d| d.as_millis() as u64))
        },
        ("java/lang/System", "nanoTime", _) => |_, _, _| Ok(nano_time() as u64),
        ("java/lang/System", "arraycopy", _) => |vm, _, a| {
            let (src, sp, dst, dp) =
                (r(a[0]), a[1] as i32, r(a[2]), a[3] as i32);
            vm.arraycopy(src, sp, dst, dp, a[4] as i32).map(|_| 0)
        },
        ("java/lang/System", "identityHashCode", _) => |vm, _, a| {
            if a[0] == 0 {
                return Ok(0);
            }
            Ok(int(vm.identity_hash(r(a[0]))))
        },
        // System.in, out and err are static final, so Java code cannot
        // set them: the VM does, for System.setOut and for initPhase1.
        ("java/lang/System", "setIn0", _) => |vm, _, a| set_std(vm, "in", a[0]),
        ("java/lang/System", "setOut0", _) => {
            |vm, _, a| set_std(vm, "out", a[0])
        }
        ("java/lang/System", "setErr0", _) => {
            |vm, _, a| set_std(vm, "err", a[0])
        }
        ("java/lang/System", "mapLibraryName", _) => |vm, _, a| {
            let n = vm.string(r(a[0]));
            Ok(reference(vm.new_string(&format!("lib{n}.so"))?))
        },
        ("java/lang/String", "intern", "()Ljava/lang/String;") => |vm, _, a| {
            let units = vm.string_units(r(a[0]));
            Ok(reference(vm.intern_units(&units)?))
        },
        ("java/lang/StringUTF16", "isBigEndian", "()Z") => |_, _, _| Ok(0),
        // Java's floats and doubles are IEEE 754 values, and so are
        // Rust's: their bits travel through the slots unchanged.
        ("java/lang/Float", "floatToRawIntBits" | "intBitsToFloat", _) => {
            |_, _, a| Ok(a[0])
        }
        ("java/lang/Double", "doubleToRawLongBits" | "longBitsToDouble", _) => {
            |_, _, a| Ok(a[0])
        }
        ("java/lang/Runtime", "availableProcessors", "()I") => |_, _, _| {
            let n = std::thread::available_parallelism();
            Ok(int(n.map_or(1, |n| n.get() as i32)))
        },
        // -Xmx, the heap's capacity now, and what of it is free
        // (chapter 13). The most it can hold leaves out one survivor
        // space, which is always empty, as in HotSpot (chapter 14).
        ("java/lang/Runtime", "maxMemory", "()J") => {
            |vm, _, _| Ok((vm.heap.size() - vm.heap.to().capacity()) as u64)
        }
        ("java/lang/Runtime", "totalMemory", "()J") => {
            |vm, _, _| Ok(vm.heap.capacity() as u64)
        }
        ("java/lang/Runtime", "freeMemory", "()J") => {
            |vm, _, _| Ok((vm.heap.capacity() - vm.heap.used()) as u64)
        }
        // System.gc(): a full collection, where one may run (gc.rs).
        ("java/lang/Runtime", "gc", "()V") => |vm, t, _| {
            if vm.gc_allowed() {
                vm.collect(t, &mut [], &[], crate::gc::SYSTEM_GC, 0);
            }
            Ok(0)
        },
        ("java/lang/Shutdown", "beforeHalt", "()V") => nothing,
        ("java/lang/Shutdown", "halt0", "(I)V") => |_, _, a| {
            let _ = std::io::stdout().flush();
            std::process::exit(a[0] as i32)
        },
        _ => return class_natives(class, name, desc),
    };
    Some(f)
}

/// The natives of java.lang.Class (Class.c's table, 30 of them,
/// registered by Class.registerNatives in HotSpot), the ones the boot
/// and our programs reach.
fn class_natives(class: &str, name: &str, desc: &str) -> Option<Native> {
    if class != CLASS {
        return None;
    }
    let f: Native = match (name, desc) {
        ("registerNatives", _) => nothing,
        // HotSpot answers from -ea and -da; cortado has neither.
        ("desiredAssertionStatus0", _) => |_, _, _| Ok(0),
        ("getPrimitiveClass", _) => |vm, _, a| {
            let n = vm.string(r(a[0]));
            let p = PRIMITIVES.iter().find(|p| p.1 == n);
            let Some(&(c, _)) = p else {
                return Err(Abort::exception(
                    "java.lang.ClassNotFoundException",
                    n,
                ));
            };
            Ok(reference(vm.primitive_mirror(c)?))
        },
        // Class names are interned, as HotSpot's java_lang_Class::name
        // does, and cached in Class.name.
        ("initClassName", _) => |vm, _, a| {
            let n = vm.mirror_name(r(a[0]));
            let s = vm.intern(&n)?;
            let at = vm.off(CLASS, "name");
            vm.heap.put_ref(r(a[0]), at, s);
            Ok(reference(s))
        },
        ("isArray", _) => |vm, _, a| {
            let c = vm.class_of_mirror(r(a[0]));
            Ok(boolean(c.is_some_and(|c| vm.classes[c].array.is_some())))
        },
        ("isPrimitive", _) => {
            |vm, _, a| Ok(boolean(vm.class_of_mirror(r(a[0])).is_none()))
        }
        ("isInterface", _) => |vm, _, a| {
            let c = vm.class_of_mirror(r(a[0]));
            Ok(boolean(c.is_some_and(|c| vm.classes[c].is_interface())))
        },
        ("isHidden", _) => |vm, _, a| {
            let c = vm.class_of_mirror(r(a[0]));
            Ok(boolean(c.is_some_and(|c| vm.classes[c].hidden.is_some())))
        },
        ("isRecord0", _) => |vm, _, a| {
            let c = vm.class_of_mirror(r(a[0]));
            let rec =
                c.and_then(|c| vm.classes[c].file.as_ref())
                    .is_some_and(|f| {
                        f.attributes
                            .iter()
                            .any(|x| matches!(x, Attribute::Record(_)))
                    });
            Ok(boolean(rec))
        },
        ("isInstance", _) => |vm, _, a| {
            let (m, o) = (r(a[0]), r(a[1]));
            let Some(c) = vm.class_of_mirror(m) else {
                return Ok(0);
            };
            Ok(boolean(o != 0 && vm.is_subtype(vm.class_id_of(o), c)))
        },
        ("isAssignableFrom", _) => |vm, _, a| {
            let (m, other) = (r(a[0]), r(a[1]));
            if other == 0 {
                return Err(npe());
            }
            Ok(boolean(
                match (vm.class_of_mirror(m), vm.class_of_mirror(other)) {
                    (Some(t), Some(s)) => vm.is_subtype(s, t),
                    _ => m == other,
                },
            ))
        },
        ("getSuperclass", _) => |vm, _, a| {
            let Some(c) = vm.class_of_mirror(r(a[0])) else {
                return Ok(0);
            };
            let k = &vm.classes[c];
            match k.super_class {
                Some(s) if !k.is_interface() => Ok(reference(vm.mirror(s)?)),
                _ => Ok(0),
            }
        },
        ("getInterfaces0", _) => |vm, _, a| {
            let ids = match vm.class_of_mirror(r(a[0])) {
                Some(c) => vm.classes[c].interfaces.clone(),
                None => Vec::new(),
            };
            let mirrors = ids
                .iter()
                .map(|&i| vm.mirror(i))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(reference(vm.new_ref_array(CLASS, &mirrors)?))
        },
        ("getModifiers", _) => |vm, _, a| Ok(int(vm.modifiers(r(a[0])))),
        ("getClassAccessFlagsRaw0", _) => |vm, _, a| {
            let c = vm.class_of_mirror(r(a[0]));
            Ok(int(c.map_or(0, |c| i32::from(vm.classes[c].access()))))
        },
        ("getClassFileVersion0", _) => |vm, _, a| {
            let c = vm.class_of_mirror(r(a[0]));
            let f = c.and_then(|c| vm.classes[c].file.as_ref());
            let v = f.map_or(65, |f| {
                (u32::from(f.minor) << 16) | u32::from(f.major)
            });
            Ok(int(v as i32))
        },
        ("getNestHost0", _) => |vm, _, a| {
            let Some(c) = vm.class_of_mirror(r(a[0])) else {
                return Ok(a[0]);
            };
            let h = vm.nest_host(c);
            Ok(reference(vm.mirror(h)?))
        },
        ("getDeclaringClass0", _) => |vm, _, a| match vm.inner_entry(r(a[0])) {
            Some((outer, _)) if !outer.is_empty() => {
                let c = vm.class_of_mirror(r(a[0])).expect("a class");
                let l = vm.classes[c].loader;
                let id = vm.load_with(l, &outer)?;
                Ok(reference(vm.mirror(id)?))
            }
            _ => Ok(0),
        },
        ("getSimpleBinaryName0", _) => |vm, _, a| match vm.inner_entry(r(a[0]))
        {
            Some((_, n)) if !n.is_empty() => Ok(reference(vm.intern(&n)?)),
            _ => Ok(0),
        },
        ("getEnclosingMethod0", _) => |_, _, _| Ok(0),
        // A sealed class's PermittedSubclasses (JVMS 4.7.31) as Class
        // objects, those that load; null for a class that is not sealed
        // (JVM_GetPermittedSubclasses).
        ("getPermittedSubclasses0", _) => |vm, _, a| {
            let Some(c) = vm.class_of_mirror(r(a[0])) else {
                return Ok(0);
            };
            let k = vm.classes[c];
            let Some(f) = k.file.as_ref() else {
                return Ok(0);
            };
            let names: Option<Vec<String>> =
                f.attributes.iter().find_map(|x| match x {
                    Attribute::PermittedSubclasses(v) => Some(
                        v.iter()
                            .filter_map(|&i| f.pool.class_name(i))
                            .map(str::to_string)
                            .collect(),
                    ),
                    _ => None,
                });
            let Some(names) = names else { return Ok(0) };
            let mut out = Vec::new();
            for n in names {
                if let Ok(id) = vm.load_from(k, &n) {
                    out.push(vm.mirror(id)?);
                }
            }
            Ok(reference(vm.new_ref_array(CLASS, &out)?))
        },
        ("getGenericSignature0", _) => |vm, _, a| {
            let c = vm.class_of_mirror(r(a[0]));
            let f = c.and_then(|c| vm.classes[c].file.as_ref());
            let sig = f.and_then(|f| {
                f.attributes.iter().find_map(|x| match x {
                    Attribute::Signature(i) => {
                        f.pool.utf8(*i).map(str::to_string)
                    }
                    _ => None,
                })
            });
            match sig {
                Some(s) => Ok(reference(vm.intern(&s)?)),
                None => Ok(0),
            }
        },
        // Chapter 20: what defineClass was given, or for a class cortado
        // found on the class path itself, what URLClassLoader would have
        // given it (until chapter 20 a stub that answered null).
        ("getProtectionDomain0", _) => {
            |vm, t, a| Ok(reference(vm.protection_domain(t, r(a[0]))?))
        }
        ("getSigners" | "getRawTypeAnnotations", _) => |_, _, _| Ok(0),
        // Chapter 12: reflection (reflect.rs).
        ("getDeclaredMethods0", _) => |vm, _, a| {
            Ok(reference(vm.declared_methods(r(a[0]), a[1] != 0, false)?))
        },
        ("getDeclaredConstructors0", _) => |vm, _, a| {
            Ok(reference(vm.declared_methods(r(a[0]), a[1] != 0, true)?))
        },
        ("getDeclaredFields0", _) => {
            |vm, _, a| Ok(reference(vm.declared_fields(r(a[0]), a[1] != 0)?))
        }
        ("getRawAnnotations", _) => {
            |vm, _, a| Ok(reference(vm.class_annotations(r(a[0]))?))
        }
        // A jdk.internal.reflect.ConstantPool whose constantPoolOop is the
        // mirror: the JDK's annotation parser reads the class's constants
        // through it (natives/reflect.rs).
        ("getConstantPool", _) => |vm, _, a| {
            let id = vm.load_with(Loader::Boot, CONSTANT_POOL)?;
            vm.link(id)?;
            let o = vm.new_object(id)?;
            let at = vm.off(CONSTANT_POOL, "constantPoolOop");
            vm.heap.put_ref(o, at, r(a[0]));
            Ok(reference(o))
        },
        ("setSigners", _) => nothing,
        ("forName0", _) => |vm, t, a| {
            let name = vm.string(r(a[0]));
            let (init, loader, caller) = (a[1] != 0, r(a[2]), r(a[3]));
            vm.for_name(t, &name, init, loader, caller)
        },
        _ => return None,
    };
    Some(f)
}

pub(crate) const CONSTANT_POOL: &str = "jdk/internal/reflect/ConstantPool";

/// A clock that only goes forward, for System.nanoTime: nanoseconds
/// since the first call, plus a day, so that the values look like
/// HotSpot's (large, and never near zero).
fn nano_time() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let s = START.get_or_init(Instant::now);
    s.elapsed().as_nanos() as i64 + 86_400_000_000_000
}

fn set_std(vm: &mut Vm, field: &str, value: u64) -> Result<u64, Abort> {
    let system = vm.known("java/lang/System");
    let (block, off, _) =
        vm.static_field(system, field).expect("System.in/out/err");
    vm.heap.put_ref(block, off, r(value));
    Ok(0)
}

impl Vm {
    /// Object.hashCode for an object that does not override it: a
    /// number made the first time it is asked for and kept in the
    /// object's mark word, so it never changes, even when the collector
    /// moves the object. The generator is HotSpot's default (hashCode=5:
    /// Marsaglia's xor-shift, kept per thread). Since chapter 14 the
    /// mark word also holds the object's age, and the hash keeps 25
    /// bits, as in HotSpot's 32-bit mark word.
    pub(crate) fn identity_hash(&mut self, o: Ref) -> i32 {
        let mark = self.heap.get::<u32>(o, object::MARK);
        let h = mark >> crate::heap::HASH_SHIFT;
        if h != 0 {
            return h as i32;
        }
        let [x, y, z, w] = self.hash_state;
        let t = x ^ (x << 11);
        let v = (w ^ (w >> 19)) ^ (t ^ (t >> 8));
        self.hash_state = [y, z, w, v];
        let mut v = v & 0x01ff_ffff;
        if v == 0 {
            v = 0xbad;
        }
        let m = mark | (v << crate::heap::HASH_SHIFT);
        self.heap.put::<u32>(o, object::MARK, m);
        v as i32
    }

    /// Object.clone: a copy of an array, or of an object whose class
    /// implements Cloneable, with a fresh mark word (no hash yet).
    fn clone_object(&mut self, o: Ref) -> Result<Ref, Abort> {
        let id = self.class_id_of(o);
        let size = match self.classes[id].array {
            Some(a) => {
                let n = self.heap.get::<i32>(o, object::LENGTH) as usize;
                object::array_base(a.elem) + n * a.elem.size()
            }
            None => {
                let cloneable = self.known("java/lang/Cloneable");
                if !self.is_subtype(id, cloneable) {
                    let n = self.classes[id].name.replace('/', ".");
                    let e = "java.lang.CloneNotSupportedException";
                    return Err(Abort::exception(e, n));
                }
                self.classes[id].instance_size
            }
        };
        let c = self.allocate(size)?;
        self.heap.copy(o, 0, c, 0, size);
        self.heap.put::<u32>(c, object::MARK, 0);
        Ok(c)
    }

    /// An array of class `[L<elem>;` holding `refs`.
    pub(crate) fn new_ref_array(
        &mut self,
        elem: &str,
        refs: &[Ref],
    ) -> Result<Ref, Abort> {
        let class = self.array_class(Loader::Boot, &format!("[L{elem};"))?;
        let a = self.new_array(class, refs.len() as i32)?;
        let base = object::array_base(Kind::Ref);
        for (i, &x) in refs.iter().enumerate() {
            self.heap.put_ref(a, base + 4 * i, x);
        }
        Ok(a)
    }

    /// Class.getModifiers: for a nested class, the flags its InnerClasses
    /// entry gives (the class file's own flags cannot say private or
    /// static); for an array, its element's visibility plus final and
    /// abstract (JVMS 4.1, HotSpot's ArrayKlass::compute_modifier_flags).
    fn modifiers(&self, m: Ref) -> i32 {
        let fa = access::FINAL | access::ABSTRACT;
        let Some(c) = self.class_of_mirror(m) else {
            return i32::from(access::PUBLIC | fa);
        };
        let k = &self.classes[c];
        if let Some(a) = k.array {
            let elem = a.component.map_or(i32::from(access::PUBLIC), |e| {
                let m = self.classes[e].mirror.get();
                if m == 0 {
                    i32::from(self.classes[e].access())
                } else {
                    self.modifiers(m)
                }
            });
            let vis =
                i32::from(access::PUBLIC | access::PRIVATE | access::PROTECTED);
            return (elem & vis) | i32::from(fa);
        }
        let inner = k.file.as_ref().and_then(|f| {
            f.attributes.iter().find_map(|x| match x {
                Attribute::InnerClasses(v) => v
                    .iter()
                    .find(|e| f.pool.class_name(e.inner) == Some(&k.name))
                    .map(|e| e.access),
                _ => None,
            })
        });
        let flags = inner.unwrap_or(k.access()) & !access::SUPER;
        i32::from(flags)
    }

    /// The InnerClasses entry of the class of mirror `m`: its outer
    /// class and its simple name ("" when the attribute names none).
    fn inner_entry(&self, m: Ref) -> Option<(String, String)> {
        let k = &self.classes[self.class_of_mirror(m)?];
        let f = k.file.as_ref()?;
        f.attributes.iter().find_map(|x| match x {
            Attribute::InnerClasses(v) => {
                let e = v
                    .iter()
                    .find(|e| f.pool.class_name(e.inner) == Some(&k.name))?;
                let outer =
                    f.pool.class_name(e.outer).unwrap_or("").to_string();
                let name = f.pool.utf8(e.name).unwrap_or("").to_string();
                Some((outer, name))
            }
            _ => None,
        })
    }

    /// Class.getProtectionDomain0: the ProtectionDomain defineClass1 or
    /// defineClass2 passed, or, for a class that cortado's own class
    /// path search defined (chapter 8), the one the application loader
    /// gives every class from that place: SecureClassLoader's, for a
    /// CodeSource of the jar's or directory's URL, made the first time
    /// it is asked for. Spring Boot's launcher finds its jar this way
    /// (Launcher.class.getProtectionDomain().getCodeSource()).
    fn protection_domain(
        &mut self,
        t: &mut Thread,
        mirror: Ref,
    ) -> Result<Ref, Abort> {
        let Some(id) = self.class_of_mirror(mirror) else {
            return Ok(0);
        };
        if let Some(&pd) = self.protection_domains.lock().unwrap().get(&id) {
            return Ok(pd);
        }
        let url = self.app_sources.lock().unwrap().get(&id).cloned();
        let Some(url) = url else { return Ok(0) };
        let loader = self.app_loader_object();
        let boot = |vm: &mut Vm, n| vm.load_with(Loader::Boot, n);
        let url_class = boot(self, "java/net/URL")?;
        let s = self.new_string(&url)?;
        let d = "(Ljava/lang/String;)V";
        let u = self.construct(t, url_class, d, &[u64::from(s)])?;
        let cs_class = boot(self, "java/security/CodeSource")?;
        let d = "(Ljava/net/URL;[Ljava/security/CodeSigner;)V";
        let cs = self.construct(t, cs_class, d, &[u64::from(u), 0])?;
        let scl = boot(self, "java/security/SecureClassLoader")?;
        let d = "(Ljava/security/CodeSource;)Ljava/security/ProtectionDomain;";
        let m = *self.classes[scl]
            .method("getProtectionDomain", d)
            .expect("SecureClassLoader.getProtectionDomain");
        let args = [u64::from(loader), u64::from(cs)];
        let pd = self.call_java(t, m, &args)? as Ref;
        self.protection_domains.lock().unwrap().insert(id, pd);
        Ok(pd)
    }

    /// Class.forName(name, initialize, loader, caller): with the loader
    /// object as the initiating loader (JVMS 5.3). The boot loader is
    /// cortado's; a loader object is asked in Java, with loadClass, as
    /// HotSpot asks it (SystemDictionary::load_instance_class_impl).
    fn for_name(
        &mut self,
        t: &mut Thread,
        name: &str,
        init: bool,
        loader: Ref,
        _caller: Ref,
    ) -> Result<u64, Abort> {
        // A class this loader has loaded already is in the VM's table, as
        // in HotSpot's dictionary; anything else, a loader object (the
        // JDK's own ones too) finds in Java, through loadClass.
        let internal = name.replace('.', "/");
        let known = self
            .loader_of_object(loader)
            .and_then(|l| self.lookup(l, &internal));
        if loader != 0 && known.is_none() {
            let s = self.new_string(name)?;
            let d = "(Ljava/lang/String;)Ljava/lang/Class;";
            let c =
                self.call_virtual(t, loader, "loadClass", d, &[u64::from(s)])?;
            if init && let Some(id) = self.class_of_mirror(c as Ref) {
                self.initialize(t, id)?;
            }
            return Ok(c);
        }
        let l = self.loader_of_object(loader).unwrap_or(Loader::Boot);
        let cnfe = || {
            Abort::exception(
                "java.lang.ClassNotFoundException",
                name.to_string(),
            )
        };
        if internal.contains("//") || internal.ends_with('/') {
            return Err(cnfe());
        }
        let id: ClassId = match self.load_with(l, &internal) {
            Ok(id) => id,
            Err(e)
                if e.exception_class()
                    == Some("java.lang.NoClassDefFoundError") =>
            {
                return Err(cnfe());
            }
            Err(e) => return Err(e),
        };
        if init {
            self.initialize(t, id)?;
        }
        Ok(reference(self.mirror(id)?))
    }

    /// System.arraycopy, with HotSpot's checks and messages
    /// (TypeArrayKlass::copy_array, ObjArrayKlass::copy_array).
    pub(crate) fn arraycopy(
        &mut self,
        src: Ref,
        sp: i32,
        dst: Ref,
        dp: i32,
        len: i32,
    ) -> Result<(), Abort> {
        let ase =
            |m: String| Abort::exception("java.lang.ArrayStoreException", m);
        let oob = |m: String| {
            Abort::exception("java.lang.ArrayIndexOutOfBoundsException", m)
        };
        if src == 0 || dst == 0 {
            return Err(npe());
        }
        let (sc, dc) = (self.class_id_of(src), self.class_id_of(dst));
        let name = |vm: &Vm, c: ClassId| vm.classes[c].name.replace('/', ".");
        let Some(sa) = self.classes[sc].array else {
            return Err(ase(format!(
                "arraycopy: source type {} is not an array",
                name(self, sc)
            )));
        };
        let Some(da) = self.classes[dc].array else {
            return Err(ase(format!(
                "arraycopy: destination type {} is not an array",
                name(self, dc)
            )));
        };
        let tname = |k: Kind| match k {
            Kind::Ref => "object array".to_string(),
            k => type_name(k).to_string(),
        };
        if sa.elem != da.elem {
            return Err(ase(format!(
                "arraycopy: type mismatch: can not copy {}[] into {}[]",
                tname(sa.elem),
                tname(da.elem)
            )));
        }
        let slen = self.heap.get::<i32>(src, object::LENGTH);
        let dlen = self.heap.get::<i32>(dst, object::LENGTH);
        let what = tname(sa.elem);
        if sp < 0 {
            return Err(oob(format!(
                "arraycopy: source index {sp} out of bounds for {what}[{slen}]"
            )));
        }
        if dp < 0 {
            return Err(oob(format!(
                "arraycopy: destination index {dp} out of bounds for \
                 {what}[{dlen}]"
            )));
        }
        if len < 0 {
            return Err(oob(format!("arraycopy: length {len} is negative")));
        }
        if i64::from(sp) + i64::from(len) > i64::from(slen) {
            return Err(oob(format!(
                "arraycopy: last source index {} out of bounds for \
                 {what}[{slen}]",
                i64::from(sp) + i64::from(len)
            )));
        }
        if i64::from(dp) + i64::from(len) > i64::from(dlen) {
            return Err(oob(format!(
                "arraycopy: last destination index {} out of bounds for \
                 {what}[{dlen}]",
                i64::from(dp) + i64::from(len)
            )));
        }
        let size = sa.elem.size();
        let base = object::array_base(sa.elem);
        let (so, do_) = (base + sp as usize * size, base + dp as usize * size);
        let need_check = sa.elem == Kind::Ref
            && match (sa.component, da.component) {
                (Some(s), Some(d)) => !self.is_subtype(s, d),
                _ => false,
            };
        if !need_check {
            self.heap.copy(src, so, dst, do_, len as usize * size);
            return Ok(());
        }
        // Element by element, each checked as aastore checks it; what
        // was copied before a failure stays copied.
        let to = da.component.expect("an object array");
        for i in 0..len as usize {
            let v = self.heap.get::<u32>(src, so + 4 * i);
            if v != 0 && !self.is_subtype(self.class_id_of(v), to) {
                return Err(ase(format!(
                    "arraycopy: element type mismatch: can not cast one \
                     of the elements of {}[] to the type of the \
                     destination array, {}",
                    name(self, sa.component.expect("component")),
                    name(self, to)
                )));
            }
            self.heap.put_ref(dst, do_ + 4 * i, v);
        }
        Ok(())
    }
}

/// HotSpot's type2name: what its messages call each primitive type.
fn type_name(k: Kind) -> &'static str {
    match k {
        Kind::Boolean => "boolean",
        Kind::Byte => "byte",
        Kind::Char => "char",
        Kind::Short => "short",
        Kind::Int => "int",
        Kind::Float => "float",
        Kind::Long => "long",
        Kind::Double => "double",
        Kind::Ref => "object",
    }
}
