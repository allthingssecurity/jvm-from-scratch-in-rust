//! The boot of java.base, in the order HotSpot's Threads::create_vm
//! gives it: the well-known classes, then initialize_java_lang_classes
//! (String, System, Class, the thread groups and the main Thread,
//! Module, UnsafeConstants, Method, Finalizer, System.initPhase1, eight
//! exception classes), then the method handle classes (chapter 11).
//! HotSpot goes on with initPhase2 and initPhase3, the module system and
//! the system class loader (chapter 12); cortado runs `main`.
use crate::abort::{Abort, Kind};
use crate::class::Loader;
use crate::heap::Ref;
use crate::interp::{STACK_SLOTS, Thread};
use crate::runtime::Vm;
use std::time::Instant;

/// HotSpot's VM_CLASSES_DO list (vmClassMacros.hpp at jdk-21.0.13-ga),
/// the classes it loads before any Java code runs, in its order.
pub const VM_CLASSES: [&str; 116] = [
    "java/lang/Object",
    "java/lang/String",
    "java/lang/Class",
    "java/lang/Cloneable",
    "java/lang/ClassLoader",
    "java/io/Serializable",
    "java/lang/System",
    "java/lang/Throwable",
    "java/lang/Error",
    "java/lang/Exception",
    "java/lang/RuntimeException",
    "java/lang/SecurityManager",
    "java/security/ProtectionDomain",
    "java/security/AccessControlContext",
    "java/security/AccessController",
    "java/security/SecureClassLoader",
    "java/lang/ClassNotFoundException",
    "java/lang/Record",
    "java/lang/NoClassDefFoundError",
    "java/lang/LinkageError",
    "java/lang/ClassCastException",
    "java/lang/ArrayStoreException",
    "java/lang/VirtualMachineError",
    "java/lang/InternalError",
    "java/lang/OutOfMemoryError",
    "java/lang/StackOverflowError",
    "java/lang/IllegalMonitorStateException",
    "java/lang/ref/Reference",
    "java/lang/ref/SoftReference",
    "java/lang/ref/WeakReference",
    "java/lang/ref/FinalReference",
    "java/lang/ref/PhantomReference",
    "java/lang/ref/Finalizer",
    "java/lang/Thread",
    "java/lang/Thread$FieldHolder",
    "java/lang/Thread$Constants",
    "java/lang/ThreadGroup",
    "java/lang/BaseVirtualThread",
    "java/lang/VirtualThread",
    "java/lang/ThreadBuilders$BoundVirtualThread",
    "java/util/Properties",
    "java/lang/Module",
    "java/lang/reflect/AccessibleObject",
    "java/lang/reflect/Field",
    "java/lang/reflect/Parameter",
    "java/lang/reflect/Method",
    "java/lang/reflect/Constructor",
    "java/lang/Runnable",
    "jdk/internal/vm/ContinuationScope",
    "jdk/internal/vm/Continuation",
    "jdk/internal/vm/StackChunk",
    "jdk/internal/reflect/MagicAccessorImpl",
    "jdk/internal/reflect/MethodAccessorImpl",
    "jdk/internal/reflect/ConstructorAccessorImpl",
    "jdk/internal/reflect/DelegatingClassLoader",
    "jdk/internal/reflect/ConstantPool",
    "jdk/internal/reflect/UnsafeStaticFieldAccessorImpl",
    "jdk/internal/reflect/CallerSensitive",
    "jdk/internal/reflect/NativeConstructorAccessorImpl",
    "java/lang/invoke/DirectMethodHandle",
    "java/lang/invoke/MethodHandle",
    "java/lang/invoke/VarHandle",
    "java/lang/invoke/MemberName",
    "java/lang/invoke/ResolvedMethodName",
    "java/lang/invoke/MethodHandleNatives",
    "java/lang/invoke/LambdaForm",
    "java/lang/invoke/MethodType",
    "java/lang/BootstrapMethodError",
    "java/lang/invoke/CallSite",
    "jdk/internal/foreign/abi/NativeEntryPoint",
    "jdk/internal/foreign/abi/ABIDescriptor",
    "jdk/internal/foreign/abi/VMStorage",
    "jdk/internal/foreign/abi/UpcallLinker$CallRegs",
    "java/lang/invoke/ConstantCallSite",
    "java/lang/invoke/MutableCallSite",
    "java/lang/invoke/VolatileCallSite",
    "java/lang/AssertionStatusDirectives",
    "java/lang/StringBuffer",
    "java/lang/StringBuilder",
    "jdk/internal/misc/UnsafeConstants",
    "jdk/internal/misc/Unsafe",
    "jdk/internal/module/Modules",
    "java/io/ByteArrayInputStream",
    "java/net/URL",
    "java/lang/Enum",
    "java/util/jar/Manifest",
    "jdk/internal/loader/BuiltinClassLoader",
    "jdk/internal/loader/ClassLoaders",
    "jdk/internal/loader/ClassLoaders$AppClassLoader",
    "jdk/internal/loader/ClassLoaders$PlatformClassLoader",
    "java/security/CodeSource",
    "java/util/concurrent/ConcurrentHashMap",
    "java/util/ArrayList",
    "java/lang/StackTraceElement",
    "java/nio/Buffer",
    "java/lang/StackWalker",
    "java/lang/StackStreamFactory$AbstractStackWalker",
    "java/lang/StackFrameInfo",
    "java/lang/LiveStackFrameInfo",
    "java/util/concurrent/locks/AbstractOwnableSynchronizer",
    "java/lang/Boolean",
    "java/lang/Character",
    "java/lang/Float",
    "java/lang/Double",
    "java/lang/Byte",
    "java/lang/Short",
    "java/lang/Integer",
    "java/lang/Long",
    "java/util/Iterator",
    "java/lang/reflect/RecordComponent",
    "jdk/internal/vm/vector/VectorSupport",
    "jdk/internal/vm/vector/VectorSupport$VectorPayload",
    "jdk/internal/vm/vector/VectorSupport$Vector",
    "jdk/internal/vm/vector/VectorSupport$VectorMask",
    "jdk/internal/vm/vector/VectorSupport$VectorShuffle",
    "jdk/internal/vm/FillerObject",
];

/// The eight exception classes HotSpot initializes after initPhase1.
const EXCEPTIONS: [&str; 8] = [
    "java/lang/OutOfMemoryError",
    "java/lang/NullPointerException",
    "java/lang/ClassCastException",
    "java/lang/ArrayStoreException",
    "java/lang/ArithmeticException",
    "java/lang/StackOverflowError",
    "java/lang/IllegalMonitorStateException",
    "java/lang/IllegalArgumentException",
];

/// The method handle classes HotSpot initializes after the java.lang
/// phase (Threads::initialize_jsr292_core_classes).
const JSR292: [&str; 4] = [
    "java/lang/invoke/MethodHandle",
    "java/lang/invoke/ResolvedMethodName",
    "java/lang/invoke/MemberName",
    "java/lang/invoke/MethodHandleNatives",
];

/// java.lang.Thread's state for a running thread: JVMTI's ALIVE (1) and
/// RUNNABLE (4) bits (JavaThreadStatus::RUNNABLE).
const RUNNABLE: i32 = 5;

const THREAD: &str = "java/lang/Thread";
const SYSTEM: &str = "java/lang/System";
const GROUP: &str = "java/lang/ThreadGroup";

impl Vm {
    /// A thread with an empty stack: the main thread.
    pub fn new_thread(&self) -> Thread {
        Thread::new(STACK_SLOTS)
    }

    /// Boots java.base on thread `t`, HotSpot's way, up to the end of
    /// System.initPhase1.
    pub fn boot(&mut self, t: &mut Thread) -> Result<(), Abort> {
        self.boot_phases(t)
            .map_err(|e| crate::interp::with_stack(e, t))
    }

    fn boot_phases(&mut self, t: &mut Thread) -> Result<(), Abort> {
        let start = Instant::now();
        for name in VM_CLASSES {
            self.load_with(Loader::Boot, name)?;
        }
        self.phase("Load the well-known classes", start);
        let start = Instant::now();
        self.init(t, "java/lang/String")?;
        // HotSpot writes its CompactStrings flag over the value String's
        // initializer chose (java_lang_String::set_compact_strings).
        self.set_static("java/lang/String", "COMPACT_STRINGS", 1);
        self.init(t, "java/lang/System")?;
        self.init(t, "java/lang/Class")?;
        self.init(t, GROUP)?;
        let main_group = self.thread_groups(t)?;
        self.init(t, THREAD)?;
        self.main_thread(t, main_group)?;
        self.init(t, "java/lang/Module")?;
        // The constants Unsafe needs about the machine, written over the
        // defaults of the class's initializer (set_unsafe_constants).
        self.init(t, "jdk/internal/misc/UnsafeConstants")?;
        let uc = "jdk/internal/misc/UnsafeConstants";
        self.set_static(uc, "ADDRESS_SIZE0", 8);
        self.set_static(uc, "PAGE_SIZE", 4096);
        self.set_static(uc, "BIG_ENDIAN", 0);
        self.set_static(uc, "UNALIGNED_ACCESS", 1);
        self.set_static(uc, "DATA_CACHE_LINE_FLUSH_SIZE", 0);
        self.init(t, "java/lang/reflect/Method")?;
        self.init(t, "java/lang/ref/Finalizer")?;
        // SoftReference's clock starts now, so that a soft reference made
        // during the boot has a timestamp to compare (chapter 14;
        // HotSpot's ReferenceProcessor::init_statics).
        self.init(t, "java/lang/ref/SoftReference")?;
        let now = crate::gc::now_ms() as u64;
        self.set_static("java/lang/ref/SoftReference", "clock", now);
        // The OutOfMemoryError to throw when there is no heap left to
        // make one in (Universe::create_preallocated_out_of_memory_errors).
        let oom = self.known("java/lang/OutOfMemoryError");
        let r = self.new_object(oom)?;
        let msg = self.new_string("Java heap space")?;
        let at = self.off("java/lang/Throwable", "detailMessage");
        self.heap.put_ref(r, at, msg);
        self.out_of_memory.set(r);
        self.call_static(t, "java/lang/System", "initPhase1", "()V", &[])?;
        for e in EXCEPTIONS {
            self.init(t, e)?;
        }
        self.phase("Initialize java.lang classes", start);
        // Chapter 15: the Signal Dispatcher, in the system thread group
        // (os::initialize_jdk_signal_support, threads.cpp:667).
        let system =
            self.heap.get::<u32>(main_group, self.off(GROUP, "parent"));
        self.start_signal_dispatcher(t, system)?;
        // initialize_jsr292_core_classes, after the compilers in HotSpot.
        let start = Instant::now();
        for c in JSR292 {
            self.init(t, c)?;
        }
        self.phase("Initialize java.lang.invoke classes", start);
        // Chapter 12: the module graph (ModuleBootstrap.boot), then the
        // system class loader and the thread's context loader
        // (call_initPhase2, call_initPhase3).
        let start = Instant::now();
        let ok = self.call_static(t, SYSTEM, "initPhase2", "(ZZ)I", &[1, 1])?;
        if ok as i32 != 0 {
            let e = "initPhase2 failed: no module graph";
            return Err(Abort::exception("java.lang.InternalError", e));
        }
        self.phase("Initialize module system", start);
        let start = Instant::now();
        self.call_static(t, SYSTEM, "initPhase3", "()V", &[])?;
        self.phase("Initialize the system class loader", start);
        Ok(())
    }

    fn init(&mut self, t: &mut Thread, name: &str) -> Result<(), Abort> {
        let id = self.load_with(Loader::Boot, name)?;
        self.initialize(t, id)
    }

    /// `-Xtrace:startuptime`, in -Xlog:startuptime's words.
    fn phase(&self, what: &str, start: Instant) {
        if self.trace.startup {
            let s = start.elapsed().as_secs_f64();
            eprintln!("[startuptime] {what}, {s:.7} secs");
        }
    }

    /// Writes an int-sized (or smaller) static field of a boot class.
    fn set_static(&mut self, class: &str, name: &str, v: u64) {
        let id = self.known(class);
        let (block, off, kind) =
            self.static_field(id, name).expect("a static field");
        crate::object::store(&self.heap, block, off, kind, v);
    }

    /// create_initial_thread_group: the "system" group, made with
    /// ThreadGroup's private no-argument constructor, and the "main"
    /// group inside it. Returns the main group.
    fn thread_groups(&mut self, t: &mut Thread) -> Result<Ref, Abort> {
        let g = self.known(GROUP);
        let system = self.construct(t, g, "()V", &[])?;
        let name = self.new_string("main")?;
        let desc = "(Ljava/lang/ThreadGroup;Ljava/lang/String;)V";
        let args = [u64::from(system), u64::from(name)];
        self.construct(t, g, desc, &args)
    }

    /// create_initial_thread: the main thread's java.lang.Thread. It is
    /// allocated and made current before its constructor runs, because
    /// the constructor calls Thread.currentThread() to find its parent.
    fn main_thread(&mut self, t: &mut Thread, group: Ref) -> Result<(), Abort> {
        let id = self.known(THREAD);
        let me = self.new_object(id)?;
        // eetop is the VM's pointer to its thread; isAlive() tests it.
        // Since chapter 15 it is the thread's index in the thread table
        // plus one (thread.rs).
        self.register_main(me);
        self.thread_object = me;
        let name = self.new_string("main")?;
        let desc = "(Ljava/lang/ThreadGroup;Ljava/lang/String;)V";
        let m = self.class(id).method("<init>", desc).cloned();
        let m = m.expect("Thread(ThreadGroup, String)");
        let args = [u64::from(me), u64::from(group), u64::from(name)];
        self.call_java(t, m, &args)?;
        let holder = self.heap.get::<u32>(me, self.off(THREAD, "holder"));
        let at = self.off("java/lang/Thread$FieldHolder", "threadStatus");
        self.heap.put::<i32>(holder, at, RUNNABLE);
        Ok(())
    }

    /// JVMS 5.2: run `public static void main(String[] args)` of class
    /// `class` on thread `t`, the way HotSpot's launcher and
    /// JavaThread::exit do: an exception main does not catch goes to
    /// Thread.dispatchUncaughtException, which prints it; then
    /// Thread.exit, and Shutdown.shutdown for the shutdown hooks.
    /// Returns the exit status: 1 if main threw.
    pub fn run_main(
        &mut self,
        t: &mut Thread,
        class: &str,
        args: &[String],
    ) -> Result<i32, Abort> {
        self.launch(t, Main::Class(class), args)
    }

    /// `java -jar`: the main class is the one the jar's manifest names
    /// (Main-Class), which LauncherHelper reads in Java (chapter 20).
    pub fn run_jar(
        &mut self,
        t: &mut Thread,
        jar: &str,
        args: &[String],
    ) -> Result<i32, Abort> {
        self.launch(t, Main::Jar(jar), args)
    }

    fn launch(
        &mut self,
        t: &mut Thread,
        main: Main,
        args: &[String],
    ) -> Result<i32, Abort> {
        let thrown = match self.call_main(t, main, args) {
            Ok(()) => None,
            Err(e) => match e.kind {
                Kind::Thrown(ex) => Some(ex),
                _ => return Err(crate::interp::with_stack(e, t)),
            },
        };
        if let Some(ex) = thrown {
            let me = self.thread_object;
            let desc = "(Ljava/lang/Throwable;)V";
            let r = self.call_virtual(
                t,
                me,
                "dispatchUncaughtException",
                desc,
                &[u64::from(ex)],
            );
            if let Err(e) = r {
                let Kind::Thrown(x) = e.kind else {
                    return Err(e);
                };
                let n = self.class(self.class_id_of(x)).name.replace('/', ".");
                eprintln!(
                    "\nException: {n} thrown from the UncaughtExceptionHandler \
                     in thread \"main\""
                );
            }
        }
        let me = self.thread_object;
        let _ = self.call_virtual(t, me, "exit", "()V", &[]);
        // Chapter 15: main is no longer alive, and the JVM waits for the
        // other non-daemon threads before it shuts down (DestroyJavaVM).
        self.end_main(t);
        let _ =
            self.call_static(t, "java/lang/Shutdown", "shutdown", "()V", &[]);
        Ok(if thrown.is_some() { 1 } else { 0 })
    }

    /// The java launcher's LoadMainClass (libjli's java.c): the JDK's
    /// LauncherHelper loads the main class through the system class
    /// loader, checks its main method by reflection, and prints the
    /// launcher's errors itself; then main runs with the arguments as
    /// Strings.
    fn call_main(
        &mut self,
        t: &mut Thread,
        main: Main,
        args: &[String],
    ) -> Result<(), Abort> {
        // printToStderr: true; mode 1, LM_CLASS, a class name, or mode
        // 2, LM_JAR, a jar file (LauncherHelper.java).
        let (mode, what) = match main {
            Main::Class(c) => (1, c.replace('/', ".")),
            Main::Jar(j) => (2, j.to_string()),
        };
        let what = self.new_string(&what)?;
        let d = "(ZILjava/lang/String;)Ljava/lang/Class;";
        let a = [1, mode, u64::from(what)];
        let mirror = self.call_static(t, HELPER, "checkAndLoadMain", d, &a)?;
        let id = self
            .class_of_mirror(mirror as Ref)
            .expect("LauncherHelper returns a class");
        let class = self.classes[id].name.clone();
        let class = class.as_str();
        let mut strings = Vec::new();
        for a in args {
            strings.push(self.new_string(a)?);
        }
        let array = self.new_ref_array("java/lang/String", &strings)?;
        self.initialize(t, id)?;
        let desc = "([Ljava/lang/String;)V";
        let m = self.find_method(id, "main", desc).filter(|m| m.is_static());
        let m = m.ok_or_else(|| {
            let sig = crate::class::java_signature(class, "main", desc);
            Abort::exception("java.lang.NoSuchMethodError", format!("'{sig}'"))
        })?;
        // Chapter 13: GC points collect in main's Java code and what it
        // calls, not before (the boot and the launcher's Rust hold
        // references the collector cannot see). Chapter 15: and after,
        // since other threads may still run; what Rust holds from here on
        // it passes to Java, or reads again.
        self.gc_enabled
            .store(true, std::sync::atomic::Ordering::Release);
        self.call_java(t, m, &[u64::from(array)]).map(|_| ())
    }
}

const HELPER: &str = "sun/launcher/LauncherHelper";

/// What the launcher was told to run.
#[derive(Clone, Copy)]
enum Main<'a> {
    Class(&'a str),
    Jar(&'a str),
}
