//! Initialization (JVMS 5.5): the twelve steps, for a VM with one thread.
//!
//! An initializer runs inside the instruction that needed it, as a nested
//! call of the interpreter on the same thread's frames, the way HotSpot's
//! InstanceKlass::initialize_impl calls `<clinit>` through JavaCalls. So
//! the procedure is one Rust function, and an exception thrown out of an
//! initializer comes back to it as a value.
use crate::abort::{Abort, Kind};
use crate::class::{Class, ClassId, State};
use crate::heap::Ref;
use crate::interp::{Frame, MAX_FRAMES, STACK_SLOTS, Thread};
use crate::object;
use crate::runtime::Vm;
use classfile::Constant;

/// Initializers running inside each other. Each is a Rust call, so the
/// depth is bounded before Rust's own stack is: deeper is a
/// StackOverflowError, as it is when HotSpot's native stack runs out.
const MAX_NESTING: usize = 512;

impl Vm {
    /// JVMS 5.5 for class `id` on thread `t`.
    pub(crate) fn initialize(
        &mut self,
        t: &mut Thread,
        id: ClassId,
    ) -> Result<(), Abort> {
        // "Prior to initialization, a class or interface must be linked."
        self.link(id)?;
        let c = self.classes[id].clone();
        // Steps 1 and 2 take C's initialization lock and wait while
        // another thread initializes C. With one thread there is no one
        // to wait for; chapter 15 adds both.
        match c.state.get() {
            // Step 3: this thread is initializing C already, so this is a
            // recursive request. Step 4: C is initialized.
            State::BeingInitialized | State::Initialized => return Ok(()),
            // Step 5.
            State::Erroneous => {
                return Err(self.could_not_initialize(&t.frames, &c));
            }
            State::Loaded | State::Linked => {}
        }
        // Step 6.
        c.state.set(State::BeingInitialized);
        self.set_constants(&c)?;
        // Step 7: the superclass, then the superinterfaces that declare
        // a non-abstract, non-static method.
        if !c.is_interface() {
            let mut supers: Vec<ClassId> = c.super_class.into_iter().collect();
            for &i in &c.interfaces {
                self.with_defaults(i, &mut supers);
            }
            for s in supers {
                if let Err(e) = self.initialize(t, s) {
                    self.failed(&c, &e);
                    return Err(e);
                }
            }
        }
        // Step 8, whether assertions are enabled, is left to the class:
        // javac's `<clinit>` sets $assertionsDisabled by calling
        // Class.desiredAssertionStatus(), which needs chapter 10.
        // Step 9.
        let e = match self.run_initializer(t, &c) {
            // Step 10.
            Ok(()) => {
                c.state.set(State::Initialized);
                return Ok(());
            }
            Err(e) => e,
        };
        // Steps 11 and 12. What is kept for later is the exception itself,
        // as in HotSpot (InstanceKlass::initialize_impl).
        self.failed(&c, &e);
        let e = match e.kind {
            Kind::Thrown(ex) if !self.is_error(ex) => {
                match self.wrap_in_initializer_error(&t.frames, ex) {
                    Some(eiie) => Abort::thrown(eiie),
                    None => e,
                }
            }
            _ => e,
        };
        Err(e)
    }

    /// JVMS 5.5 step 7's list, in its order: for each superinterface, its
    /// own such superinterfaces, then itself if it declares a default.
    fn with_defaults(&self, i: ClassId, out: &mut Vec<ClassId>) {
        let c = &self.classes[i];
        for &j in &c.interfaces {
            self.with_defaults(j, out);
        }
        let defaults =
            c.methods.iter().any(|m| !m.is_abstract() && !m.is_static());
        if defaults && !out.contains(&i) {
            out.push(i);
        }
    }

    /// Step 9: run `<clinit>`, if C has one, on top of the thread's
    /// frames, until it returns or throws.
    fn run_initializer(
        &mut self,
        t: &mut Thread,
        c: &std::rc::Rc<Class>,
    ) -> Result<(), Abort> {
        let m = c.method("<clinit>", "()V").cloned();
        self.inits += 1;
        if self.trace.init {
            let none = if m.is_none() { "(no method)" } else { "" };
            eprintln!(
                "[class,init] {} Initializing '{}'{none} by thread \"main\"",
                self.inits - 1,
                c.name
            );
        }
        let Some(m) = m else { return Ok(()) };
        if self.trace.call {
            eprintln!("[call] {} (initializer)", m.full_name());
        }
        let lp = t.frames.last().map_or(0, |f| f.sp);
        let top = lp + m.max_locals + m.max_stack;
        if top > STACK_SLOTS
            || t.frames.len() >= MAX_FRAMES
            || self.nesting >= MAX_NESTING
        {
            let e = "java.lang.StackOverflowError";
            return Err(Abort::exception(e, ""));
        }
        let base = t.frames.len();
        t.frames.push(Frame {
            pc: 0,
            lp,
            sp: lp + m.max_locals,
            method: m,
            class: c.clone(),
        });
        self.nesting += 1;
        let r = self.run(t, base);
        self.nesting -= 1;
        r.map(|_| ())
    }

    /// Step 12 (and step 7's failure): C is erroneous for good. Like
    /// HotSpot, cortado keeps an ExceptionInInitializerError that
    /// describes why, for the NoClassDefFoundError of every later use.
    fn failed(&mut self, c: &Class, e: &Abort) {
        c.state.set(State::Erroneous);
        if let Kind::Thrown(ex) = e.kind {
            c.init_error.set(self.initialization_error(ex).unwrap_or(0));
        }
    }

    /// Step 5's NoClassDefFoundError, with HotSpot's message and cause.
    fn could_not_initialize(&mut self, frames: &[Frame], c: &Class) -> Abort {
        let n = c.name.replace('/', ".");
        let msg = format!("Could not initialize class {n}");
        let cause: Ref = c.init_error.get();
        let ncdfe = "java.lang.NoClassDefFoundError";
        if cause == 0 {
            return Abort::exception(ncdfe, msg);
        }
        let Some(r) = self.new_throwable(frames, ncdfe, &msg) else {
            return Abort::exception(ncdfe, msg);
        };
        self.set_cause(r, cause);
        Abort::thrown(r)
    }

    /// Step 6: static final fields with a ConstantValue attribute get
    /// their values before anything else runs.
    fn set_constants(&mut self, class: &Class) -> Result<(), Abort> {
        for f in class.fields.iter().filter(|f| f.is_static()) {
            let Some(index) = f.constant else { continue };
            let v = match class.pool().get(index) {
                Some(Constant::Integer(v)) => u64::from(*v as u32),
                Some(Constant::Float(v)) => u64::from(v.to_bits()),
                Some(Constant::Long(v)) => *v as u64,
                Some(Constant::Double(v)) => v.to_bits(),
                _ => {
                    let e = "a static final String constant";
                    return Err(Abort::unsupported(e, 10));
                }
            };
            let statics = class.statics.get();
            object::store(&mut self.heap, statics, f.offset, f.kind, v);
        }
        Ok(())
    }
}
