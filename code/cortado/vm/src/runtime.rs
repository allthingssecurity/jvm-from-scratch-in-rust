//! The VM: its class table, its heap, resolution of classes, fields and
//! methods, and the entry point that runs `main`. Loading and linking are
//! in loader.rs, initialization in init.rs.
use crate::abort::Abort;
use crate::class::{
    BootPath, Class, ClassId, ClassPath, ClassRef, Entry, Field, FieldRef,
    Loader, MethodRef, java_signature,
};
use crate::heap::{Heap, Ref};
use crate::interp::{Frame, STACK_SLOTS, Thread};
use crate::memory::Memory;
use crate::object;
use crate::op;
use classfile::descriptor;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::{Mutex, RwLock};

/// What `-Xtrace:` asked to print (on stderr, so a program's own output
/// stays as it is).
#[derive(Debug, Clone, Copy, Default)]
pub struct Trace {
    /// `-Xtrace:class+load`: each class loaded, like `-Xlog:class+load`.
    pub class: bool,
    /// `-Xtrace:class+init`: each class initialized, like
    /// `-Xlog:class+init`.
    pub init: bool,
    /// `-Xtrace:call`: each method entered, natives included.
    pub call: bool,
    /// `-Xtrace:layout`: each class's field offsets, like JOL's output.
    pub layout: bool,
    /// `-Xtrace:heap`: how full the heap is when the program ends.
    pub heap: bool,
    /// `-Xtrace:vtable`: each class's vtable and itable.
    pub vtable: bool,
    /// `-Xtrace:nest`: nest hosts, like `-Xlog:class+nestmates=trace`.
    pub nest: bool,
    /// `-Xtrace:exceptions`: exceptions thrown and caught, frame by frame,
    /// like `-Xlog:exceptions=info`.
    pub exceptions: bool,
    /// `-Xtrace:natives`: each native method the first time it is
    /// called, like `-Xlog:jni+resolve` (`-verbose:jni`).
    pub natives: bool,
    /// `-Xtrace:startuptime`: how long the boot's phases took, like
    /// `-Xlog:startuptime`.
    pub startup: bool,
    /// `-Xtrace:threads`: threads the program starts (and cortado does
    /// not run before chapter 15).
    pub threads: bool,
    /// `-Xtrace:indy`: call sites and dynamic constants as they are
    /// linked, like `-Xlog:methodhandles+indy`.
    pub indy: bool,
    /// `-Xtrace:module`: modules as initPhase2 defines them, like
    /// `-Xlog:module+load`.
    pub module: bool,
    /// `-Xtrace:gc`: each collection, like `-Xlog:gc`.
    pub gc: bool,
    /// `-Xtrace:safepoint`: each safepoint, like `-Xlog:safepoint`
    /// (chapter 15).
    pub safepoint: bool,
    /// `-Xtrace:jit`: each method compiled, like `-XX:+PrintCompilation`
    /// (chapter 16).
    pub jit: bool,
    /// `-Xtrace:ir`: the optimizing JIT's graph of each method it
    /// compiles (chapter 17).
    pub ir: bool,
    /// `-Xtrace:metadata`: what the classes take in Rust's heap, at the
    /// end, like `jcmd VM.metaspace` (chapter 20).
    pub metadata: bool,
}

impl Trace {
    /// `class+load,call`; returns None for a name it does not know.
    /// `class` is chapter 4's name for `class+load`.
    pub fn parse(s: &str) -> Option<Trace> {
        let mut t = Trace::default();
        for what in s.split(',') {
            match what {
                "class" | "class+load" => t.class = true,
                "class+init" => t.init = true,
                "call" => t.call = true,
                "layout" => t.layout = true,
                "heap" => t.heap = true,
                "vtable" => t.vtable = true,
                "nest" => t.nest = true,
                "exceptions" => t.exceptions = true,
                "natives" => t.natives = true,
                "startuptime" => t.startup = true,
                "threads" => t.threads = true,
                "indy" => t.indy = true,
                "module" => t.module = true,
                "gc" => t.gc = true,
                "safepoint" => t.safepoint = true,
                "jit" => t.jit = true,
                "ir" => t.ir = true,
                "metadata" => t.metadata = true,
                _ => return None,
            }
        }
        Some(t)
    }
}

/// Which classes linking verifies (`-Xverify:`), as HotSpot's
/// BytecodeVerificationLocal (the boot loader's classes, off by default)
/// and BytecodeVerificationRemote (everyone else's, on).
#[derive(Debug, Clone, Copy)]
pub struct Verify {
    pub local: bool,
    pub remote: bool,
}

impl Verify {
    /// `none`, `remote` (the default) or `all`.
    pub fn parse(s: &str) -> Option<Verify> {
        let (local, remote) = match s {
            "none" => (false, false),
            "remote" => (false, true),
            "all" => (true, true),
            _ => return None,
        };
        Some(Verify { local, remote })
    }
}

impl Default for Verify {
    fn default() -> Verify {
        Verify {
            local: false,
            remote: true,
        }
    }
}

/// The heap size when `-Xmx` does not give one.
pub const DEFAULT_HEAP: usize = 64 << 20;

/// What every thread of the VM shares (chapter 15): the classes, the
/// heap, the interned Strings, the module graph and the rest, each
/// behind a lock or made of atomics so that threads may use them at
/// once. Each thread reaches it through its own `Vm`.
pub struct Shared {
    pub(crate) classes: crate::class::ClassTable,
    /// Each class under its name and each of its initiating loaders: the
    /// loader that defined it and, for a class the application loader
    /// got from the boot loader, the application loader too (JVMS 5.3).
    pub(crate) by_name: Mutex<HashMap<(Loader, String), ClassId>>,
    pub(crate) boot: BootPath,
    pub(crate) class_path: ClassPath,
    /// Initializations started, for `-Xtrace:class+init`.
    pub(crate) inits: AtomicUsize,
    pub(crate) heap: Heap,
    pub trace: Trace,
    pub verify: Verify,
    /// Field offsets the VM reads and writes in java.base's objects,
    /// found by name the first time (HotSpot's compute_offsets).
    pub(crate) offsets: Mutex<HashMap<(&'static str, &'static str), usize>>,
    /// The interned Strings: literals and String.intern (string.rs).
    pub(crate) interned: Mutex<HashMap<Box<[u16]>, Ref>>,
    /// The java.lang.Class objects of the primitive types (mirror.rs).
    pub(crate) primitives: Mutex<Vec<(char, Ref)>>,
    /// Off-heap memory that Unsafe hands out (memory.rs).
    pub(crate) memory: Mutex<Memory>,
    /// The OutOfMemoryError made at boot, thrown when the heap is full
    /// (HotSpot preallocates its own for the same reason).
    pub(crate) out_of_memory: crate::sync::Cell<Ref>,
    /// What the launcher passes to vmProperties (natives/props.rs).
    pub(crate) props: Props,
    /// The natives called so far, in the order of their first call.
    pub(crate) natives_called: AtomicUsize,
    /// The method handle intrinsics made so far, one per kind and
    /// descriptor, and where each is (invoke.rs).
    pub(crate) intrinsics: Mutex<Intrinsics>,
    /// How often each intrinsic ran, for `-Xtrace:indy`.
    pub(crate) intrinsic_calls: [AtomicU64; 6],
    /// ResolvedMethodName objects, one per method, by vmtarget.
    pub(crate) resolved_names: Mutex<HashMap<i64, Ref>>,
    /// Links that failed, by class and constant pool index or by method
    /// and pc, and how (JVMS 5.4.3).
    pub(crate) resolution_errors:
        Mutex<HashMap<(usize, usize), crate::invoke::LinkError>>,
    /// Linked invokedynamic call sites, by method and pc.
    pub(crate) call_sites:
        RwLock<HashMap<(usize, usize), crate::invoke::Linked>>,
    /// The files FileInputStream has open, by descriptor (natives/io.rs).
    pub(crate) files: Mutex<HashMap<i32, Arc<std::fs::File>>>,
    /// Chapter 20's natives' own state (natives/mod.rs).
    pub(crate) native: Mutex<crate::natives::State>,
    /// Chapter 20: the class loader objects of the program's own, by
    /// `Loader::Program` number (roots: cortado unloads no class, so it
    /// keeps every loader that defined one, as HotSpot keeps a loader
    /// while any of its classes lives).
    pub(crate) program_loaders: Mutex<Vec<Ref>>,
    /// Each class's ProtectionDomain, as defineClass1 and defineClass2
    /// pass it or getProtectionDomain0 made it (HotSpot keeps it in the
    /// mirror; roots).
    pub(crate) protection_domains: Mutex<HashMap<ClassId, Ref>>,
    /// Where cortado's own class path search found each class it
    /// defined for the application loader, as a URL: what its
    /// ProtectionDomain's CodeSource names.
    pub(crate) app_sources: Mutex<HashMap<ClassId, String>>,
    /// JNI's global handles and the libraries loaded (jni.rs).
    pub(crate) globals: Arc<Mutex<crate::jni::Globals>>,
    /// `-Xjni:jdk`: open the JDK's own native libraries for real and
    /// bind the java.base natives cortado has no Rust for to them.
    pub jdk_libraries: bool,
    /// The module graph (module.rs).
    pub(crate) modules: Mutex<crate::module::Modules>,
    /// The garbage collector's state (gc.rs), its settings, and whether
    /// it may run yet.
    pub(crate) gc: Mutex<crate::gc::Gc>,
    pub(crate) gc_config: crate::gc::Config,
    pub(crate) gc_enabled: AtomicBool,
    /// The threads, monitors and safepoints (chapter 15, thread.rs,
    /// monitor.rs, safepoint.rs).
    pub(crate) threads: crate::thread::Threads,
    pub(crate) monitors: crate::monitor::Monitors,
    pub(crate) safepoint: crate::safepoint::Safepoint,
    /// The loader lock (loader.rs): one thread at a time defines classes.
    pub(crate) loader_lock: crate::thread::ReentrantLock,
    /// JVMS 5.5's initialization lock, one for every class (init.rs), and
    /// where threads wait for another thread's initializer.
    pub(crate) init_lock: std::sync::Mutex<()>,
    pub(crate) init_cond: std::sync::Condvar,
    /// Chapter 16: the template JIT, its code cache and its compiler
    /// thread (jit.rs).
    pub(crate) jit: crate::jit::Jit,
    /// Chapter 17: the optimizing JIT's codes and class hierarchy
    /// dependencies (opt.rs).
    pub(crate) opt: crate::opt::Opt,
}

/// The method handle intrinsics made so far, one per kind and
/// descriptor (invoke.rs).
#[derive(Default)]
pub(crate) struct Intrinsics {
    pub methods: Vec<MethodRef>,
    pub index: HashMap<(crate::class::Intrinsic, String), usize>,
}

/// One thread's view of the VM: the shared state, and what belongs to
/// this thread alone. Every function of the VM takes `&mut Vm`, so
/// chapters 4 to 14's code reads the shared state through it unchanged
/// (`self.classes`, `self.heap`: Deref) and keeps its own per-thread
/// state here.
pub struct Vm {
    pub(crate) shared: Arc<Shared>,
    /// The classes being loaded right now by this thread, to catch a
    /// class that is its own superclass (HotSpot's placeholder table).
    pub(crate) loading: Vec<(Loader, String)>,
    /// How many Rust calls of the interpreter run inside each other on
    /// this thread (init.rs, call.rs).
    pub(crate) nesting: usize,
    /// This thread's java.lang.Thread (boot.rs, thread.rs), and its index
    /// in the thread table.
    pub(crate) thread_object: Ref,
    pub(crate) index: usize,
    /// Thread.scopedValueCache.
    pub(crate) scoped_cache: Ref,
    /// The state of the identity hash generator (natives/lang.rs), per
    /// thread as in HotSpot.
    pub(crate) hash_state: [u32; 4],
    /// The hidden class being verified, under the name its class file
    /// gives it (verify.rs).
    pub(crate) verifying_hidden: Option<(String, ClassId)>,
    /// JNI's local handles, buffers and pending exception (jni.rs).
    pub(crate) jni: crate::jni::Handles,
    /// GetPrimitiveArrayCritical regions this thread has not released.
    pub(crate) critical: usize,
    /// The next GC point lets its allocation through: it just collected.
    pub(crate) gc_skip: bool,
    /// This thread's piece of eden (chapter 15): the next free byte and
    /// the end.
    pub(crate) tlab: (usize, usize),
    /// The objects this thread holds thin locks on, innermost last
    /// (monitor.rs).
    pub(crate) lock_stack: Vec<Ref>,
    /// The verifier runs for the collector (gc.rs): it trusts the class
    /// and records which slots hold references at each instruction.
    pub(crate) trusting: bool,
    pub(crate) recording: Option<HashMap<usize, crate::gc::Slots>>,
    /// Chapter 16: this thread's side of the JIT (jit.rs).
    pub(crate) jit_thread: crate::jit::JitThread,
    /// Chapter 20: slot arrays for Java code that the VM runs where it
    /// has no thread's frames at hand (a program loader's loadClass,
    /// asked for during resolution: loader.rs), kept for reuse.
    pub(crate) spare_stacks: Vec<Thread>,
}

impl std::ops::Deref for Vm {
    type Target = Shared;
    fn deref(&self) -> &Shared {
        &self.shared
    }
}

/// The facts about this run that the JDK reads as system properties.
#[derive(Debug, Clone, Default)]
pub struct Props {
    pub java_home: String,
    pub class_path: String,
    /// The main class and its arguments, as `sun.java.command`.
    pub command: String,
    /// `-Dname=value` options, in order.
    pub defines: Vec<(String, String)>,
}

/// What a full heap throws, with HotSpot's message.
pub fn out_of_memory() -> Abort {
    Abort::exception("java.lang.OutOfMemoryError", "Java heap space")
}

impl Vm {
    pub fn new(
        boot: BootPath,
        class_path: ClassPath,
        trace: Trace,
        heap_size: usize,
    ) -> Vm {
        let initial = crate::gc::DEFAULT_INITIAL.min(heap_size);
        let shared = Shared {
            classes: crate::class::ClassTable::new(),
            by_name: Mutex::new(HashMap::new()),
            boot,
            class_path,
            inits: AtomicUsize::new(0),
            heap: Heap::new(initial, heap_size),
            trace,
            verify: Verify::default(),
            offsets: Mutex::new(HashMap::new()),
            interned: Mutex::new(HashMap::new()),
            primitives: Mutex::new(Vec::new()),
            memory: Mutex::new(Memory::default()),
            out_of_memory: crate::sync::Cell::new(0),
            props: Props::default(),
            natives_called: AtomicUsize::new(0),
            intrinsics: Mutex::new(Intrinsics::default()),
            intrinsic_calls: Default::default(),
            resolved_names: Mutex::new(HashMap::new()),
            call_sites: RwLock::new(HashMap::new()),
            resolution_errors: Mutex::new(HashMap::new()),
            modules: Mutex::new(Default::default()),
            gc: Mutex::new(crate::gc::Gc::default()),
            gc_config: crate::gc::Config {
                initial,
                ..Default::default()
            },
            gc_enabled: AtomicBool::new(false),
            files: Mutex::new(HashMap::new()),
            native: Mutex::new(Default::default()),
            program_loaders: Mutex::new(Vec::new()),
            protection_domains: Mutex::new(HashMap::new()),
            app_sources: Mutex::new(HashMap::new()),
            globals: Default::default(),
            jdk_libraries: false,
            threads: Default::default(),
            monitors: Default::default(),
            safepoint: Default::default(),
            loader_lock: Default::default(),
            init_lock: Default::default(),
            init_cond: Default::default(),
            jit: Default::default(),
            opt: Default::default(),
        };
        // The main thread, index 0, runs from the start (HotSpot's
        // create_initial_thread).
        shared.safepoint.register();
        Vm::for_thread(Arc::new(shared), 0)
    }

    /// A thread's view of the VM, for the thread with index `index` in
    /// the thread table.
    pub(crate) fn for_thread(shared: Arc<Shared>, index: usize) -> Vm {
        let globals = shared.globals.clone();
        Vm {
            shared,
            loading: Vec::new(),
            nesting: 0,
            thread_object: 0,
            index,
            scoped_cache: 0,
            // HotSpot seeds its thread-local generator the same way
            // (Thread::Thread, hashCode mode 5), mixed with the thread's
            // index; any non-zero seed works.
            hash_state: [
                0x1234_5678 ^ index as u32,
                842502087,
                0x8767,
                273326509,
            ],
            verifying_hidden: None,
            jni: crate::jni::Handles::new(globals),
            critical: 0,
            gc_skip: false,
            tlab: (0, 0),
            lock_stack: Vec::new(),
            trusting: false,
            recording: None,
            jit_thread: Default::default(),
            spare_stacks: Vec::new(),
        }
    }

    /// The shared state, to change before any other thread starts (the
    /// launcher's settings).
    pub(crate) fn shared_mut(&mut self) -> &mut Shared {
        Arc::get_mut(&mut self.shared).expect("no other thread yet")
    }

    /// `-Xverify:` and `-Xjni:jdk`, before the boot.
    pub fn set_verify(&mut self, v: Verify) {
        self.shared_mut().verify = v;
    }

    pub fn set_jdk_libraries(&mut self, on: bool) {
        self.shared_mut().jdk_libraries = on;
    }

    /// What the JDK will read as system properties (natives/props.rs).
    pub fn set_props(&mut self, p: Props) {
        self.shared_mut().props = p;
    }

    pub fn class(&self, id: ClassId) -> &ClassRef {
        &self.classes[id]
    }

    /// The boot loader's class `name`, which must be loaded already.
    pub(crate) fn known(&self, name: &str) -> ClassId {
        let key = (Loader::Boot, name.to_string());
        match self.by_name.lock().unwrap().get(&key) {
            Some(&id) => id,
            None => panic!("cortado: {name} is not loaded"),
        }
    }

    /// The offset of instance field `name` of the boot class `class` (or
    /// of a superclass), as HotSpot's compute_offsets finds it by name
    /// once. A missing field is a bug in cortado, not in the program.
    pub(crate) fn off(&self, class: &'static str, name: &'static str) -> usize {
        if let Some(&o) = self.offsets.lock().unwrap().get(&(class, name)) {
            return o;
        }
        let mut k = Some(self.known(class));
        while let Some(id) = k {
            let c = &self.classes[id];
            let f = c.fields.iter().find(|f| f.name == name && !f.is_static());
            if let Some(f) = f {
                self.offsets.lock().unwrap().insert((class, name), f.offset);
                return f.offset;
            }
            k = c.super_class;
        }
        panic!("cortado: no field {class}.{name}")
    }

    /// The static field `name` of class `id`: its block and offset.
    pub(crate) fn static_field(
        &self,
        id: ClassId,
        name: &str,
    ) -> Option<(Ref, usize, object::Kind)> {
        let c = &self.classes[id];
        let f = c.fields.iter().find(|f| f.name == name && f.is_static())?;
        Some((c.statics.get(), f.offset, f.kind))
    }

    /// JVMS 5.4.3.1, class resolution, for new, anewarray, multianewarray.
    pub(crate) fn resolve_class(
        &mut self,
        from: &Class,
        index: u16,
    ) -> Result<ClassId, Abort> {
        let Some(name) = from.pool().class_name(index) else {
            let e = format!("constant pool index {index} is not a Class");
            return Err(Abort::exception("java.lang.VerifyError", e));
        };
        // JVMS 5.4.3.1: with the defining loader of the class that
        // refers to it.
        let id = self.load_from(from, name)?;
        self.check_class_access(from, id)?;
        let _ = from.cache[usize::from(index)].set(Entry::Class(id));
        Ok(id)
    }

    /// The type checkcast and instanceof test against, and the catch type
    /// of an exception handler (JVMS 5.4.3.1), resolved once.
    pub(crate) fn resolve_type(
        &mut self,
        from: &Class,
        index: u16,
    ) -> Result<ClassId, Abort> {
        if let Some(Entry::Class(id)) = from.cache[usize::from(index)].get() {
            return Ok(*id);
        }
        self.resolve_class(from, index)
    }

    /// JVMS 5.4.3.2, field resolution: the field in the class the Fieldref
    /// names, else in its superinterfaces, else in its superclass, each
    /// searched the same way. The interpreter caches the result, for a
    /// static field only once its class is initialized.
    pub(crate) fn resolve_field(
        &mut self,
        from: &Class,
        index: u16,
        is_static: bool,
    ) -> Result<FieldRef, Abort> {
        let Some((class, name, desc)) = from.member_ref(index) else {
            let e = format!("constant pool index {index} is not a Fieldref");
            return Err(Abort::exception("java.lang.VerifyError", e));
        };
        let id = self.load_from(from, class)?;
        let (owner, f) = self.find_field(id, name, desc).ok_or_else(|| {
            let e = "java.lang.NoSuchFieldError";
            Abort::exception(e, name.to_string())
        })?;
        if f.is_static() != is_static {
            let which = if is_static { "static" } else { "non-static" };
            let msg = format!("Expected {which} field {class}.{name}");
            let e = "java.lang.IncompatibleClassChangeError";
            return Err(Abort::exception(e, msg));
        }
        Ok(FieldRef {
            class: owner,
            offset: f.offset,
            kind: f.kind,
            is_static,
            volatile: f.access & 0x0040 != 0,
        })
    }

    /// JVMS 5.4.3.2's search order: the class, its direct superinterfaces
    /// (each searched the same way), then its superclass.
    pub(crate) fn find_field(
        &self,
        id: ClassId,
        name: &str,
        desc: &str,
    ) -> Option<(ClassId, &Field)> {
        let c = &self.classes[id];
        if let Some(f) = c.field(name, desc) {
            return Some((id, f));
        }
        c.interfaces
            .iter()
            .find_map(|&i| self.find_field(i, name, desc))
            .or_else(|| self.find_field(c.super_class?, name, desc))
    }

    /// Method resolution for invokestatic (JVMS 5.4.3.3 for a class,
    /// 5.4.3.4 for a static interface method). The interpreter caches the
    /// result once the method's class is initialized.
    pub(crate) fn resolve_static(
        &mut self,
        from: &Class,
        index: u16,
    ) -> Result<MethodRef, Abort> {
        let (m, _) = self.resolve_method(from, index, op::INVOKESTATIC)?;
        if !m.is_static() {
            let msg = format!("Expected static method '{}'", m.java_name());
            let e = "java.lang.IncompatibleClassChangeError";
            return Err(Abort::exception(e, msg));
        }
        Ok(m)
    }

    /// The method `name desc` in class `id` or the nearest superclass
    /// that declares it (JVMS 5.4.3.3 step 2).
    pub(crate) fn find_method(
        &self,
        mut id: ClassId,
        name: &str,
        desc: &str,
    ) -> Option<MethodRef> {
        loop {
            let c = &self.classes[id];
            if let Some(m) = c.method(name, desc) {
                return Some(*m);
            }
            id = c.super_class?;
        }
    }

    /// Runs a static method of a class with these argument slots and
    /// returns its result slot (0 for void). The class is initialized
    /// first (JVMS 5.5: invoking a static method is a trigger).
    pub fn call(
        &mut self,
        class: &str,
        name: &str,
        desc: &str,
        args: &[u64],
    ) -> Result<u64, Abort> {
        let id = self.load(class)?;
        let m = self
            .find_method(id, name, desc)
            .filter(|m| m.is_static())
            .ok_or_else(|| {
                let sig = java_signature(class, name, desc);
                Abort::exception(
                    "java.lang.NoSuchMethodError",
                    format!("'{sig}'"),
                )
            })?;
        let mut t = Thread::new(STACK_SLOTS);
        self.initialize(&mut t, id)?;
        if self.trace.call {
            eprintln!("[call] {}", m.full_name());
        }
        t.stack[..args.len()].copy_from_slice(args);
        let class = self.classes[m.class];
        t.frames.push(Frame {
            lp: 0,
            sp: m.max_locals,
            pc: 0,
            method: m,
            class,
            monitor: 0,
        });
        self.interpret(&mut t)
    }

    /// -Xms: the heap's capacity at first, and the least it shrinks to
    /// (chapter 13), and the size of the young generation, a third of it
    /// (chapter 14); -Xgc:stress: collect at every GC point; -Xgc:verify:
    /// check the heap around every collection. Before anything is
    /// allocated.
    pub fn set_heap(&mut self, initial: usize, stress: bool, verify: bool) {
        let initial = initial.min(self.heap.size());
        let s = self.shared_mut();
        s.gc_config.initial = initial;
        s.heap = Heap::new(initial, s.heap.size());
        s.gc_config.stress = stress;
        s.gc_config.verify = verify;
        if self.trace.gc {
            let h = &self.heap;
            eprintln!(
                "[gc] heap: eden {}K, survivors 2 x {}K, old {}K of {}K",
                h.eden.capacity().div_ceil(1024),
                h.from().capacity() >> 10,
                h.old_capacity() >> 10,
                (h.size() - h.old_start()) >> 10
            );
        }
    }

    /// `-Xtrace:heap`'s line.
    pub fn heap_report(&self) -> String {
        let h = &self.heap;
        format!(
            "[heap] {} of {} bytes used, {} objects and arrays allocated",
            h.used(),
            h.capacity(),
            h.count()
        )
    }

    /// `-Xtrace:layout`: where each field of a class's instances and
    /// static block is, in the spirit of JOL's `internals` output.
    pub(crate) fn print_layout(&self, id: ClassId) {
        let c = &self.classes[id];
        let mut rows = vec![
            (object::MARK, 4, String::new(), "(header: mark)".to_string()),
            (
                object::CLASS,
                4,
                String::new(),
                "(header: class)".to_string(),
            ),
        ];
        let mut chain = Some(id);
        while let Some(k) = chain {
            let k = &self.classes[k];
            for f in k.fields.iter().filter(|f| !f.is_static()) {
                let t = descriptor::field(&f.descriptor)
                    .map_or(String::new(), |t| t.to_string());
                let name = format!("{}.{}", k.name, f.name);
                rows.push((f.offset, f.kind.size(), t, name));
            }
            chain = k.super_class;
        }
        rows.sort_by_key(|r| r.0);
        eprintln!("[layout] {} instance, {} bytes:", c.name, c.instance_size);
        eprintln!("[layout]  OFF  SZ  TYPE              DESCRIPTION");
        let mut end = 0;
        let line = |off: usize, sz: usize, t: &str, d: &str| {
            eprintln!("[layout] {off:4} {sz:3}  {t:17} {d}");
        };
        for (off, size, t, d) in &rows {
            if *off > end {
                line(end, off - end, "", "(gap)");
            }
            line(*off, *size, t, d);
            end = off + size;
        }
        if c.instance_size > end {
            line(end, c.instance_size - end, "", "(padding)");
        }
        if c.static_size > 0 {
            eprintln!("[layout] {} statics, {} bytes", c.name, c.static_size);
        }
    }
}
