//! Exceptions (chapter 7): objects of a Throwable class, thrown by athrow
//! or by the VM, and caught by the first matching entry of an exception
//! table, in the method that threw or in one of its callers (JVMS 2.10).
//!
//! Until chapter 10 loads the JDK's java.lang.Throwable, the classes come
//! from cortado's stand-ins (code/ch07-exceptions/java/lang-standin): the
//! JDK's names and hierarchy, a `backtrace` field that holds an int[] the
//! VM fills in, as the JDK's holds an array HotSpot fills in, and a
//! `message` number whose text the VM keeps, since there are no String
//! objects yet.
use crate::abort::{Abort, Kind};
use crate::class::{ClassId, Loader};
use crate::heap::Ref;
use crate::interp::{Frame, Thread};
use crate::object;
use crate::runtime::Vm;
use std::rc::Rc;

/// HotSpot's MaxJavaStackTraceDepth: frames kept per exception.
const MAX_DEPTH: usize = 1024;

/// Where the stand-in Throwable keeps what the VM reads and writes,
/// looked up by name when the class is loaded, as HotSpot's
/// java_lang_Throwable::compute_offsets does for the real one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fields {
    message: usize,
    backtrace: usize,
    cause: usize,
    suppressed: usize,
}

impl Vm {
    /// Called when java/lang/Throwable is loaded.
    pub(crate) fn find_throwable_fields(&mut self, id: ClassId) {
        let c = &self.classes[id];
        let at = |n: &str, d: &str| c.field(n, d).map(|f| f.offset);
        self.throwable = (|| {
            Some(Fields {
                message: at("message", "I")?,
                backtrace: at("backtrace", "Ljava/lang/Object;")?,
                cause: at("cause", "Ljava/lang/Throwable;")?,
                suppressed: at("suppressed", "[Ljava/lang/Throwable;")?,
            })
        })();
    }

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
        let mut e = e;
        loop {
            let ex = match &e.kind {
                Kind::Exception(class, msg) => {
                    match self.new_throwable(&t.frames, class, msg) {
                        Some(r) => r,
                        // No stand-in class to throw: stop, as before
                        // chapter 7.
                        None => return Err(e),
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
    /// with message `msg` and the stack trace of `frames`. HotSpot calls
    /// the class's constructor; the stand-ins' constructors do nothing the
    /// VM cannot do directly. None if there is no such class to load, or
    /// no room for it.
    pub(crate) fn new_throwable(
        &mut self,
        frames: &[Frame],
        name: &str,
        msg: &str,
    ) -> Option<Ref> {
        let id = self.load_with(Loader::Boot, &name.replace('.', "/")).ok()?;
        self.link(id).ok()?;
        let f = self.throwable?;
        let r = self.new_object(id).ok()?;
        self.heap.put::<u32>(r, f.cause, r); // the JDK's "no cause yet"
        if !msg.is_empty() {
            self.messages.push(msg.to_string());
            let n = self.messages.len() as i32;
            self.heap.put::<i32>(r, f.message, n);
        }
        self.fill_in_stack_trace(frames, r);
        Some(r)
    }

    /// Throwable.fillInStackTrace: records the frames, innermost first,
    /// as an int[] of (class, method, pc) triples in the `backtrace`
    /// field. Like HotSpot (javaClasses.cpp:2603-2627) it leaves out the
    /// fillInStackTrace frames and the constructors of the exception's
    /// own class and its superclasses, so a trace starts where the
    /// exception was made.
    pub(crate) fn fill_in_stack_trace(&mut self, frames: &[Frame], ex: Ref) {
        let Some(f) = self.throwable else { return };
        let class = self.heap.get::<u32>(ex, object::CLASS) as ClassId;
        let own = |fr: &&Frame| self.is_subtype(class, fr.method.class);
        let picked: Vec<[u32; 3]> = frames
            .iter()
            .rev()
            .skip_while(|fr| fr.method.name == "fillInStackTrace" && own(fr))
            .skip_while(|fr| fr.method.name == "<init>" && own(fr))
            .take(MAX_DEPTH)
            .map(|fr| {
                let m = &fr.method;
                let all = &self.classes[m.class].methods;
                let index = all.iter().position(|x| Rc::ptr_eq(x, m));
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
        self.heap.put::<u32>(ex, f.backtrace, a);
    }

    /// The frames of `ex`'s backtrace as StackTraceElement prints them:
    /// `Class.method(File.java:12)`.
    fn frames_of(&self, ex: Ref) -> Vec<String> {
        let Some(f) = self.throwable else {
            return Vec::new();
        };
        let a = self.heap.get::<u32>(ex, f.backtrace);
        if a == 0 {
            return Vec::new();
        }
        let n = self.heap.get::<i32>(a, object::LENGTH) as usize / 3;
        let base = object::array_base(object::Kind::Int);
        let word = |i: usize| self.heap.get::<u32>(a, base + 4 * i) as usize;
        (0..n)
            .map(|i| {
                let class = &self.classes[word(3 * i)];
                let m = &class.methods[word(3 * i + 1)];
                let pc = word(3 * i + 2);
                let place = match (class.source_file(), m.line(pc)) {
                    _ if m.is_native() => "Native Method".to_string(),
                    (Some(file), Some(line)) => format!("{file}:{line}"),
                    (Some(file), None) => file.to_string(),
                    (None, _) => "Unknown Source".to_string(),
                };
                // StackTraceElement.toString: the module first, for the
                // JDK's classes (but not the version), as
                // `java.base/java.util.Objects.requireNonNull`.
                let module =
                    class.module().map_or(String::new(), |m| format!("{m}/"));
                let c = class.name.replace('/', ".");
                format!("{module}{c}.{}({place})", m.name)
            })
            .collect()
    }

    /// Throwable.toString: the class name, and the message if there is
    /// one. A message of -1 is the stand-in's way of saying "the cause's
    /// toString()", which is what the JDK's Throwable(Throwable cause)
    /// sets.
    fn describe(&self, ex: Ref) -> String {
        let class = self.heap.get::<u32>(ex, object::CLASS) as ClassId;
        let name = self.classes[class].name.replace('/', ".");
        let Some(f) = self.throwable else { return name };
        match self.heap.get::<i32>(ex, f.message) {
            0 => name,
            -1 => match self.cause(ex) {
                Some(c) => format!("{name}: {}", self.describe(c)),
                None => name,
            },
            n => format!("{name}: {}", self.messages[n as usize - 1]),
        }
    }

    fn cause(&self, ex: Ref) -> Option<Ref> {
        let c = self.heap.get::<u32>(ex, self.throwable?.cause);
        (c != 0 && c != ex).then_some(c)
    }

    fn suppressed(&self, ex: Ref) -> Vec<Ref> {
        let Some(f) = self.throwable else {
            return Vec::new();
        };
        let a = self.heap.get::<u32>(ex, f.suppressed);
        if a == 0 {
            return Vec::new();
        }
        let n = self.heap.get::<i32>(a, object::LENGTH) as usize;
        let base = object::array_base(object::Kind::Ref);
        (0..n)
            .map(|i| self.heap.get::<u32>(a, base + 4 * i))
            .collect()
    }

    /// What Throwable.printStackTrace prints, with the JDK's algorithm:
    /// the exception and its frames, then its suppressed exceptions and
    /// its cause, each without the frames it has in common with the
    /// trace around it ("... 1 more").
    pub fn stack_trace(&self, ex: Ref) -> String {
        let mut out = format!("{}\n", self.describe(ex));
        let trace = self.frames_of(ex);
        for e in &trace {
            out += &format!("\tat {e}\n");
        }
        let mut seen = vec![ex];
        for s in self.suppressed(ex) {
            self.enclosed(&mut out, s, &trace, "Suppressed: ", "\t", &mut seen);
        }
        if let Some(c) = self.cause(ex) {
            self.enclosed(&mut out, c, &trace, "Caused by: ", "", &mut seen);
        }
        out
    }

    /// Throwable.printEnclosedStackTrace.
    fn enclosed(
        &self,
        out: &mut String,
        ex: Ref,
        around: &[String],
        caption: &str,
        prefix: &str,
        seen: &mut Vec<Ref>,
    ) {
        if seen.contains(&ex) {
            let d = self.describe(ex);
            *out += &format!("{prefix}{caption}[CIRCULAR REFERENCE: {d}]\n");
            return;
        }
        seen.push(ex);
        let trace = self.frames_of(ex);
        let common = trace
            .iter()
            .rev()
            .zip(around.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        *out += &format!("{prefix}{caption}{}\n", self.describe(ex));
        for e in &trace[..trace.len() - common] {
            *out += &format!("{prefix}\tat {e}\n");
        }
        if common != 0 {
            *out += &format!("{prefix}\t... {common} more\n");
        }
        let inner = format!("{prefix}\t");
        for s in self.suppressed(ex) {
            self.enclosed(out, s, &trace, "Suppressed: ", &inner, seen);
        }
        if let Some(c) = self.cause(ex) {
            self.enclosed(out, c, &trace, "Caused by: ", prefix, seen);
        }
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
        let class = self.heap.get::<u32>(ex, object::CLASS) as ClassId;
        while t.frames.len() > base {
            let f = t.frames.last().expect("a frame above base");
            let (m, cls, pc) = (f.method.clone(), f.class.clone(), f.pc);
            self.trace_exception(ex, &m.class_name, &m.name, &m.descriptor, pc);
            for h in m.handlers.iter() {
                let range = usize::from(h.start_pc)..usize::from(h.end_pc);
                if !range.contains(&pc) {
                    continue;
                }
                if h.catch_type != 0 {
                    let c = self.resolve_type(&cls, h.catch_type)?;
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
            t.frames.pop();
        }
        Err(Abort {
            kind: Kind::Thrown(ex),
            stack: Vec::new(),
            depth: 0,
        })
    }

    /// Whether `ex` is a java.lang.Error, which JVMS 5.5 step 11 does not
    /// wrap.
    pub(crate) fn is_error(&mut self, ex: Ref) -> bool {
        let class = self.heap.get::<u32>(ex, object::CLASS) as ClassId;
        match self.load_with(Loader::Boot, "java/lang/Error") {
            Ok(error) => self.is_subtype(class, error),
            Err(_) => false,
        }
    }

    pub(crate) fn set_cause(&mut self, ex: Ref, cause: Ref) {
        if let Some(f) = self.throwable {
            self.heap.put::<u32>(ex, f.cause, cause);
        }
    }

    /// JVMS 5.5 step 11: `new ExceptionInInitializerError(ex)`, made where
    /// the thread is now, at the instruction that needed the class.
    pub(crate) fn wrap_in_initializer_error(
        &mut self,
        frames: &[Frame],
        ex: Ref,
    ) -> Option<Ref> {
        let e = "java.lang.ExceptionInInitializerError";
        let r = self.new_throwable(frames, e, "")?;
        self.set_cause(r, ex);
        Some(r)
    }

    /// What HotSpot keeps when an initializer fails
    /// (java_lang_Throwable::create_initialization_error): a new
    /// ExceptionInInitializerError whose message names the exception and
    /// the thread, with the exception's own stack trace.
    pub(crate) fn initialization_error(&mut self, ex: Ref) -> Option<Ref> {
        let f = self.throwable?;
        let d = self.describe(ex);
        let msg = format!("Exception {d} [in thread \"main\"]");
        let e = "java.lang.ExceptionInInitializerError";
        let r = self.new_throwable(&[], e, &msg)?;
        let backtrace = self.heap.get::<u32>(ex, f.backtrace);
        self.heap.put::<u32>(r, f.backtrace, backtrace);
        Some(r)
    }

    /// `-Xtrace:exceptions`, in the words of HotSpot's -Xlog:exceptions.
    fn trace_exception(&self, ex: Ref, c: &str, m: &str, d: &str, pc: usize) {
        if self.trace.exceptions {
            let class = self.heap.get::<u32>(ex, object::CLASS) as ClassId;
            let name = &self.classes[class].name;
            let what = self.describe(ex);
            let msg = what.split_once(": ").map_or("", |(_, m)| m);
            let msg = if msg.is_empty() {
                String::new()
            } else {
                format!(": {msg}")
            };
            eprintln!(
                "[exceptions] Exception <a '{name}'{msg}> thrown in method \
                 '{m}' '{d}' in '{c}' at bci {pc}"
            );
        }
    }
}
