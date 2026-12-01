//! Exceptions (chapter 7): objects of a Throwable class, thrown by athrow
//! or by the VM, and caught by the first matching entry of an exception
//! table, in the method that threw or in one of its callers (JVMS 2.10).
//!
//! Since chapter 10 they are the JDK's own: the VM makes an exception
//! the way HotSpot's Exceptions::new_exception does, by running the
//! class's constructor, which calls fillInStackTrace; the stack trace
//! becomes StackTraceElements when Java code asks for it, and
//! printStackTrace is the JDK's Java code. The VM keeps the frames in
//! Throwable.backtrace, a field only it reads, as an int[] of (class,
//! method, pc) triples.
use crate::abort::{Abort, Kind};
use crate::class::{ClassId, Loader, same_method};
use crate::heap::Ref;
use crate::interp::{Frame, Thread};
use crate::object;
use crate::runtime::Vm;

/// HotSpot's MaxJavaStackTraceDepth: frames kept per exception.
const MAX_DEPTH: usize = 1024;

const THROWABLE: &str = "java/lang/Throwable";
const STE: &str = "java/lang/StackTraceElement";

impl Vm {
    /// Throws what `e` describes from the top frame: an exception the VM
    /// found (made into an object here) or one athrow threw. Ok when a
    /// handler caught it; the top frame is then at the handler.
    /// Frames below `base` belong to a caller outside this run of the
    /// interpreter (an initializer's, init.rs): the search stops there.
    pub(crate) fn throw(
        &mut self,
        t: &mut Thread,
        e: Abort,
        base: usize,
    ) -> Result<(), Abort> {
        // The VM is about to make an exception object by running its
        // constructor, from Rust: a GC point first (gc.rs), so that a
        // program that throws in a loop does not fill the heap.
        if matches!(e.kind, Kind::Exception(..)) && self.gc_wanted(0) {
            self.collect(t, &mut [], &[], crate::gc::ALLOCATION, 0);
        }
        let mut e = e;
        loop {
            let ex = match &e.kind {
                Kind::Exception(class, msg) => {
                    match self.new_throwable(t, class, msg) {
                        Ok(r) => {
                            self.attach_cause(t, r, e.cause.as_deref());
                            r
                        }
                        // The constructor threw: that is thrown instead.
                        Err(x) if matches!(x.kind, Kind::Thrown(_)) => {
                            e = x;
                            continue;
                        }
                        // No class to make it from (or no room): stop,
                        // as before chapter 7.
                        Err(_) => return Err(e),
                    }
                }
                Kind::Thrown(r) => *r,
                Kind::Unsupported(..) => return Err(e),
            };
            match self.unwind(t, ex, base) {
                Ok(()) => return Ok(()),
                // A catch type that failed to load: that error is thrown
                // instead, from the same place.
                Err(next) if matches!(next.kind, Kind::Exception(..)) => {
                    e = next
                }
                Err(other) => return Err(other),
            }
        }
    }

    /// A new exception of class `name` (`java.lang.ArithmeticException`)
    /// with message `msg` (none if empty), made where thread `t` is:
    /// `new E(msg)` or `new E()`, as HotSpot's Exceptions::new_exception
    /// runs the constructor. Two are made without running Java code, as
    /// in HotSpot: a StackOverflowError, for which there is no stack
    /// left, and an OutOfMemoryError, for which there is no heap.
    pub(crate) fn new_throwable(
        &mut self,
        t: &mut Thread,
        name: &str,
        msg: &str,
    ) -> Result<Ref, Abort> {
        let oom = self.out_of_memory.get();
        if name == "java.lang.OutOfMemoryError" && oom != 0 {
            let r = oom;
            self.fill_in_stack_trace(&t.frames, r);
            return Ok(r);
        }
        let id = self.load_with(Loader::Boot, &name.replace('.', "/"))?;
        self.link(id)?;
        let with_msg = "(Ljava/lang/String;)V";
        let desc = if msg.is_empty() { "()V" } else { with_msg };
        let has_ctor = self.classes[id].method("<init>", desc).is_some();
        if name == "java.lang.StackOverflowError" || !has_ctor {
            return self.preinitialized(t, id, msg);
        }
        let args = if msg.is_empty() {
            vec![]
        } else {
            vec![u64::from(self.new_string(msg)?)]
        };
        self.construct(t, id, desc, &args)
    }

    /// An exception object whose constructor does not run (HotSpot's
    /// get_preinitialized_exception): its fields stay null, which
    /// Throwable's methods accept, and the VM fills in its stack trace.
    fn preinitialized(
        &mut self,
        t: &mut Thread,
        id: ClassId,
        msg: &str,
    ) -> Result<Ref, Abort> {
        let r = self.new_object(id)?;
        if !msg.is_empty() {
            let s = self.new_string(msg)?;
            let at = self.off(THROWABLE, "detailMessage");
            self.heap.put_ref(r, at, s);
        }
        self.fill_in_stack_trace(&t.frames, r);
        Ok(r)
    }

    /// Throwable.fillInStackTrace(int): records the frames, innermost
    /// first, as an int[] of (class, method, pc) triples in `backtrace`,
    /// and their number in `depth`. Like HotSpot (javaClasses.cpp:
    /// 2603-2627) it leaves out the fillInStackTrace frames and the
    /// constructors of the exception's own class and its superclasses,
    /// so a trace starts where the exception was made.
    pub(crate) fn fill_in_stack_trace(&mut self, frames: &[Frame], ex: Ref) {
        // Chapter 17: an optimized frame stands for the methods inlined
        // into it, each with its own pc (HotSpot's vframes).
        let expanded;
        let frames = if Vm::has_opt_frames(frames) {
            expanded = self.expand(frames);
            &expanded[..]
        } else {
            frames
        };
        let class = self.class_id_of(ex);
        let own = |fr: &&Frame| self.is_subtype(class, fr.method.class);
        let picked: Vec<[u32; 3]> = frames
            .iter()
            .rev()
            .skip_while(|fr| fr.method.name == "fillInStackTrace" && own(fr))
            .skip_while(|fr| fr.method.name == "<init>" && own(fr))
            // HotSpot leaves out hidden frames (ShowHiddenFrames is off):
            // LambdaForms and the methods of hidden classes.
            .filter(|fr| !fr.method.hidden)
            .take(MAX_DEPTH)
            .map(|fr| {
                let m = &fr.method;
                let all = &self.classes[m.class].methods;
                let index = all.iter().position(|x| same_method(x, m));
                let index = index.expect("a frame's method is in its class");
                [m.class as u32, index as u32, fr.pc as u32]
            })
            .collect();
        let Ok(ints) = self.array_class(Loader::Boot, "[I") else {
            return;
        };
        let Ok(a) = self.new_array(ints, 3 * picked.len() as i32) else {
            return; // no room: the exception has no stack trace
        };
        let base = object::array_base(object::Kind::Int);
        for (i, v) in picked.iter().flatten().enumerate() {
            self.heap.put::<u32>(a, base + 4 * i, *v);
        }
        self.heap.put_ref(ex, self.off(THROWABLE, "backtrace"), a);
        let depth = picked.len() as i32;
        self.heap
            .put::<i32>(ex, self.off(THROWABLE, "depth"), depth);
    }

    /// The (class, method, pc) triples of a backtrace.
    fn backtrace(&self, bt: Ref) -> Vec<(ClassId, usize, usize)> {
        if bt == 0 {
            return Vec::new();
        }
        let n = self.heap.get::<i32>(bt, object::LENGTH) as usize / 3;
        let base = object::array_base(object::Kind::Int);
        let word = |i: usize| self.heap.get::<u32>(bt, base + 4 * i) as usize;
        (0..n)
            .map(|i| (word(3 * i), word(3 * i + 1), word(3 * i + 2)))
            .collect()
    }

    /// StackTraceElement.initStackTraceElements: fills `depth` empty
    /// elements from a backtrace (java_lang_StackTraceElement::fill_in).
    /// The JDK's Java code then decides how to print each one.
    pub(crate) fn init_stack_trace_elements(
        &mut self,
        elements: Ref,
        bt: Ref,
        depth: i32,
    ) -> Result<(), Abort> {
        let frames = self.backtrace(bt);
        let base = object::array_base(object::Kind::Ref);
        for (i, &(c, m, pc)) in frames.iter().take(depth as usize).enumerate() {
            let e = self.heap.get::<u32>(elements, base + 4 * i);
            let class = self.classes[c];
            let method = &class.methods[m];
            let mirror = self.mirror(c)?;
            let declaring = self.intern(&class.name.replace('/', "."))?;
            let name = self.intern(&method.name)?;
            let file = match class.source_file() {
                Some(f) => self.intern(f)?,
                None => 0,
            };
            // -2 marks a native method, -1 an unknown line.
            let line = if method.is_native() {
                -2
            } else {
                method.line(pc).map_or(-1, i32::from)
            };
            let module = match class.module() {
                Some(m) => self.intern(m)?,
                None => 0,
            };
            let put = |vm: &mut Vm, f: &'static str, v: Ref| {
                let at = vm.off(STE, f);
                vm.heap.put_ref(e, at, v);
            };
            put(self, "declaringClassObject", mirror);
            put(self, "declaringClass", declaring);
            put(self, "methodName", name);
            put(self, "fileName", file);
            put(self, "moduleName", module);
            let at = self.off(STE, "lineNumber");
            self.heap.put::<i32>(e, at, line);
        }
        Ok(())
    }

    /// NullPointerException.getExtendedNPEMessage: JEP 358's message for
    /// the instruction at the top of the exception's backtrace, computed
    /// the first time someone asks for it, as HotSpot does
    /// (JVM_GetExtendedNPEMessage). None for an exception thrown in a
    /// native method or made by `new` (npe.rs says which).
    pub(crate) fn extended_npe_message(&self, ex: Ref) -> Option<String> {
        let bt = self.heap.get::<u32>(ex, self.off(THROWABLE, "backtrace"));
        let &(c, m, pc) = self.backtrace(bt).first()?;
        let class = &self.classes[c];
        let method = &class.methods[m];
        if method.is_native() {
            return None;
        }
        crate::npe::message(class, method, pc)
    }

    /// `Class.method(File.java:12)` for each frame of a backtrace, in
    /// StackTraceElement's format (module first for java.base).
    fn frames_of(&self, ex: Ref) -> Vec<String> {
        let bt = self.heap.get::<u32>(ex, self.off(THROWABLE, "backtrace"));
        self.backtrace(bt)
            .into_iter()
            .map(|(c, m, pc)| {
                let class = &self.classes[c];
                let m = &class.methods[m];
                let place = match (class.source_file(), m.line(pc)) {
                    _ if m.is_native() => "Native Method".to_string(),
                    (Some(file), Some(line)) => format!("{file}:{line}"),
                    (Some(file), None) => file.to_string(),
                    (None, _) => "Unknown Source".to_string(),
                };
                let module =
                    class.module().map_or(String::new(), |m| format!("{m}/"));
                let c = class.name.replace('/', ".");
                format!("{module}{c}.{}({place})", m.name)
            })
            .collect()
    }

    /// Throwable.toString as the VM can tell it without running Java:
    /// the class name, and the detail message if there is one.
    pub(crate) fn describe(&self, ex: Ref) -> String {
        let name = self.classes[self.class_id_of(ex)].name.replace('/', ".");
        let m = self
            .heap
            .get::<u32>(ex, self.off(THROWABLE, "detailMessage"));
        let npe = name == "java.lang.NullPointerException";
        match m {
            0 if npe => match self.extended_npe_message(ex) {
                Some(m) => format!("{name}: {m}"),
                None => name,
            },
            0 => name,
            m => format!("{name}: {}", self.string(m)),
        }
    }

    fn cause(&self, ex: Ref) -> Option<Ref> {
        let c = self.heap.get::<u32>(ex, self.off(THROWABLE, "cause"));
        (c != 0 && c != ex).then_some(c)
    }

    /// A stack trace printed by the VM itself, for when Java code cannot
    /// print it: an exception during the boot (HotSpot's "Error occurred
    /// during initialization of VM"), and the unit tests, which run
    /// without java.base. The exception and its frames, then its causes
    /// without the frames they share ("... 1 more").
    pub fn stack_trace(&self, ex: Ref) -> String {
        let mut out = format!("{}\n", self.describe(ex));
        let mut trace = self.frames_of(ex);
        for e in &trace {
            out += &format!("\tat {e}\n");
        }
        let mut seen = vec![ex];
        let mut c = self.cause(ex);
        while let Some(x) = c.filter(|x| !seen.contains(x)) {
            seen.push(x);
            let mine = self.frames_of(x);
            let common = mine
                .iter()
                .rev()
                .zip(trace.iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            out += &format!("Caused by: {}\n", self.describe(x));
            for e in &mine[..mine.len() - common] {
                out += &format!("\tat {e}\n");
            }
            if common != 0 {
                out += &format!("\t... {common} more\n");
            }
            trace = mine;
            c = self.cause(x);
        }
        out
    }

    /// JVMS 2.10: look for a handler in the top frame's exception table,
    /// at its pc: the first entry whose range holds the pc and whose
    /// catch type is the exception's class or a superclass (0 catches
    /// anything). Found: the frame continues at the handler with only the
    /// exception on its operand stack. Not found: the frame ends, and the
    /// search goes on in its caller, at the pc of its invoke. No frame
    /// left: the exception comes back as `Kind::Thrown`.
    pub(crate) fn unwind(
        &mut self,
        t: &mut Thread,
        ex: Ref,
        base: usize,
    ) -> Result<(), Abort> {
        let class = self.class_id_of(ex);
        while t.frames.len() > base {
            let f = t.frames.last().expect("a frame above base");
            let (m, cls, pc) = (f.method, f.class, f.pc);
            self.trace_exception(ex, &m.class_name, &m.name, &m.descriptor, pc);
            for h in m.handlers.iter() {
                let range = usize::from(h.start_pc)..usize::from(h.end_pc);
                if !range.contains(&pc) {
                    continue;
                }
                if h.catch_type != 0 {
                    let c = self.resolve_type(cls, h.catch_type)?;
                    if !self.is_subtype(class, c) {
                        continue;
                    }
                }
                if self.trace.exceptions {
                    let n = self.classes[class].name.replace('/', ".");
                    eprintln!(
                        "[exceptions] Found matching handler for exception \
                         of type \"{n}\" in method \"{}\" at BCI: {}",
                        m.name, h.handler_pc
                    );
                }
                let f = t.frames.last_mut().expect("frame");
                f.pc = usize::from(h.handler_pc);
                f.sp = f.lp + m.max_locals;
                t.stack[f.sp] = u64::from(ex);
                f.sp += 1;
                return Ok(());
            }
            if let Some(f) = t.frames.pop()
                && f.monitor != 0
            {
                // JVMS 2.11.10: a synchronized method that completes
                // abruptly unlocks its monitor too.
                let _ = self.monitor_exit(f.monitor);
            }
        }
        Err(Abort::thrown(ex))
    }

    /// Whether `ex` is a java.lang.Error, which JVMS 5.5 step 11 does not
    /// wrap.
    pub(crate) fn is_error(&mut self, ex: Ref) -> bool {
        let class = self.class_id_of(ex);
        match self.load_with(Loader::Boot, "java/lang/Error") {
            Ok(error) => self.is_subtype(class, error),
            Err(_) => false,
        }
    }

    /// JVMS 5.5 step 11: `new ExceptionInInitializerError(ex)`, made where
    /// the thread is now, at the instruction that needed the class.
    pub(crate) fn wrap_in_initializer_error(
        &mut self,
        t: &mut Thread,
        ex: Ref,
    ) -> Result<Ref, Abort> {
        let e = "java/lang/ExceptionInInitializerError";
        let id = self.load_with(Loader::Boot, e)?;
        let desc = "(Ljava/lang/Throwable;)V";
        if self.classes[id].method("<init>", desc).is_none() {
            // The unit tests' stand-in has no such constructor.
            let r = self.preinitialized(t, id, "")?;
            self.heap.put_ref(r, self.off(THROWABLE, "cause"), ex);
            return Ok(r);
        }
        self.construct(t, id, desc, &[u64::from(ex)])
    }

    /// What HotSpot keeps when an initializer fails
    /// (java_lang_Throwable::create_initialization_error): a new
    /// ExceptionInInitializerError whose message names the exception and
    /// the thread, and whose stack trace is the exception's, asked of it
    /// with getStackTrace().
    pub(crate) fn initialization_error(
        &mut self,
        t: &mut Thread,
        ex: Ref,
    ) -> Option<Ref> {
        let name = self.classes[self.class_id_of(ex)].name.replace('/', ".");
        let m = self
            .heap
            .get::<u32>(ex, self.off(THROWABLE, "detailMessage"));
        let msg = match m {
            0 => format!("Exception {name} [in thread \"main\"]"),
            m => format!(
                "Exception {name}: {} [in thread \"main\"]",
                self.string(m)
            ),
        };
        let e = "java.lang.ExceptionInInitializerError";
        let r = self.new_throwable(t, e, &msg).ok()?;
        let desc = "()[Ljava/lang/StackTraceElement;";
        match self.call_virtual(t, ex, "getStackTrace", desc, &[]) {
            Ok(st) => {
                self.heap.put_ref(
                    r,
                    self.off(THROWABLE, "stackTrace"),
                    st as Ref,
                );
                self.heap.put_ref(r, self.off(THROWABLE, "backtrace"), 0);
            }
            // No getStackTrace (the unit tests' Throwable): the frames.
            Err(_) => {
                let bt =
                    self.heap.get::<u32>(ex, self.off(THROWABLE, "backtrace"));
                self.heap.put_ref(r, self.off(THROWABLE, "backtrace"), bt);
            }
        }
        Some(r)
    }

    /// Sets an exception's cause, as Throwable.initCause would on a new
    /// one.
    /// The cause an Abort carries, made and set on `ex`; if it cannot be
    /// made, `ex` goes without one. Made without running its constructor,
    /// so that no Java code runs, and no collection moves `ex`, while
    /// only this Rust function holds it.
    fn attach_cause(&mut self, t: &mut Thread, ex: Ref, cause: Option<&Abort>) {
        let Some(Abort {
            kind: Kind::Exception(class, msg),
            ..
        }) = cause
        else {
            return;
        };
        let Ok(id) = self.load_with(Loader::Boot, &class.replace('.', "/"))
        else {
            return;
        };
        if self.link(id).is_ok()
            && let Ok(c) = self.preinitialized(t, id, msg)
        {
            self.set_cause(ex, c);
        }
    }

    pub(crate) fn set_cause(&mut self, ex: Ref, cause: Ref) {
        self.heap.put_ref(ex, self.off(THROWABLE, "cause"), cause);
    }

    /// `-Xtrace:exceptions`, in the words of HotSpot's -Xlog:exceptions.
    fn trace_exception(&self, ex: Ref, c: &str, m: &str, d: &str, pc: usize) {
        if self.trace.exceptions {
            let name = &self.classes[self.class_id_of(ex)].name;
            // The detail message only: HotSpot's log does not ask for
            // a NullPointerException's computed one.
            let at = self.off(THROWABLE, "detailMessage");
            let msg = match self.heap.get::<u32>(ex, at) {
                0 => String::new(),
                m => format!(": {}", self.string(m)),
            };
            eprintln!(
                "[exceptions] Exception <a '{name}'{msg}> thrown in method \
                 '{m}' '{d}' in '{c}' at bci {pc}"
            );
        }
    }
}
