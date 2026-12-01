//! Initialization (JVMS 5.5): the twelve steps, with the waiting of
//! steps 1 and 2 since chapter 15.
//!
//! An initializer runs inside the instruction that needed it, as a nested
//! call of the interpreter on the same thread's frames, the way HotSpot's
//! InstanceKlass::initialize_impl calls `<clinit>` through JavaCalls. So
//! the procedure is one Rust function, and an exception thrown out of an
//! initializer comes back to it as a value.
use crate::abort::{Abort, Kind};
use crate::class::{Class, ClassId, ClassRef, State};
use crate::heap::Ref;
use crate::interp::Thread;
use crate::object;
use crate::runtime::Vm;
use classfile::Constant;

impl Vm {
    /// JVMS 5.5 for class `id` on thread `t`.
    pub(crate) fn initialize(
        &mut self,
        t: &mut Thread,
        id: ClassId,
    ) -> Result<(), Abort> {
        // "Prior to initialization, a class or interface must be linked."
        self.link(id)?;
        // Chapter 17: if linking threw optimized code away, every thread
        // leaves it before an object of a new class can exist (opt.rs).
        self.opt_handshake(t);
        let c = self.classes[id];
        let me = self.index + 1;
        let shared = self.shared.clone();
        // Step 1: C's initialization lock (one lock for all classes in
        // cortado; HotSpot has one per class, its init_monitor).
        let mut lock = shared.init_lock.lock().expect("init lock");
        loop {
            match c.state.get() {
                // Step 2: another thread is initializing C: wait until it
                // is done (a safe thread, safepoint.rs), then look again.
                State::BeingInitialized if c.init_thread.get() != me => {
                    lock = self.blocking(t, || {
                        shared.init_cond.wait(lock).expect("init lock")
                    });
                }
                // Step 3: this thread is initializing C already, so this
                // is a recursive request. Step 4: C is initialized.
                State::BeingInitialized | State::Initialized => {
                    return Ok(());
                }
                // Step 5.
                State::Erroneous => {
                    drop(lock);
                    return Err(self.could_not_initialize(t, c));
                }
                State::Loaded | State::Linked => break,
            }
        }
        // Step 6.
        c.init_thread.set(me);
        c.state.set(State::BeingInitialized);
        drop(lock);
        self.set_constants(c)?;
        // Step 7: the superclass, then the superinterfaces that declare
        // a non-abstract, non-static method.
        if !c.is_interface() {
            let mut supers: Vec<ClassId> = c.super_class.into_iter().collect();
            for &i in &c.interfaces {
                self.with_defaults(i, &mut supers);
            }
            for s in supers {
                if let Err(e) = self.initialize(t, s) {
                    self.failed(t, c, &e);
                    return Err(e);
                }
            }
        }
        // Step 8, whether assertions are enabled, is left to the class:
        // javac's `<clinit>` sets $assertionsDisabled by calling
        // Class.desiredAssertionStatus().
        // Step 9.
        let e = match self.run_initializer(t, c) {
            // Step 10.
            Ok(()) => {
                let _lock = shared.init_lock.lock().expect("init lock");
                c.state.set(State::Initialized);
                c.init_thread.set(0);
                shared.init_cond.notify_all();
                return Ok(());
            }
            Err(e) => e,
        };
        // Steps 11 and 12. What is kept for later is the exception itself,
        // as in HotSpot (InstanceKlass::initialize_impl).
        self.failed(t, c, &e);
        let e = match e.kind {
            Kind::Thrown(ex) if !self.is_error(ex) => {
                match self.wrap_in_initializer_error(t, ex) {
                    Ok(eiie) => Abort::thrown(eiie),
                    Err(other) => other,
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

    /// Whether an instruction that needs class `id` initialized may go
    /// ahead: it is, or this thread is initializing it (JVMS 5.5 step 3).
    #[inline]
    pub(crate) fn class_usable(&self, id: ClassId) -> bool {
        let c = &self.classes[id];
        match c.state.get() {
            State::Initialized => true,
            State::BeingInitialized => c.init_thread.get() == self.index + 1,
            _ => false,
        }
    }

    /// Step 9: run `<clinit>`, if C has one, on top of the thread's
    /// frames, until it returns or throws.
    fn run_initializer(
        &mut self,
        t: &mut Thread,
        c: ClassRef,
    ) -> Result<(), Abort> {
        let m = c.method("<clinit>", "()V").cloned();
        let n = self
            .inits
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if self.trace.init {
            let none = if m.is_none() { "(no method)" } else { "" };
            let who = match self.thread_object {
                0 => "main".to_string(),
                t => self.thread_name(t),
            };
            eprintln!(
                "[class,init] {n} Initializing '{}'{none} by thread \"{who}\"",
                c.name
            );
        }
        let Some(m) = m else { return Ok(()) };
        self.call_java(t, m, &[]).map(|_| ())
    }

    /// Step 12 (and step 7's failure): C is erroneous for good. Like
    /// HotSpot, cortado keeps an ExceptionInInitializerError that
    /// describes why, for the NoClassDefFoundError of every later use.
    fn failed(&mut self, t: &mut Thread, c: &Class, e: &Abort) {
        {
            let shared = self.shared.clone();
            let _lock = shared.init_lock.lock().expect("init lock");
            c.state.set(State::Erroneous);
            c.init_thread.set(0);
            shared.init_cond.notify_all();
        }
        if let Kind::Thrown(ex) = e.kind {
            let r = self.initialization_error(t, ex).unwrap_or(0);
            c.init_error.set(r);
        }
    }

    /// Step 5's NoClassDefFoundError, with HotSpot's message and cause.
    fn could_not_initialize(&mut self, t: &mut Thread, c: &Class) -> Abort {
        let n = c.name.replace('/', ".");
        let msg = format!("Could not initialize class {n}");
        let cause: Ref = c.init_error.get();
        let ncdfe = "java.lang.NoClassDefFoundError";
        if cause == 0 {
            return Abort::exception(ncdfe, msg);
        }
        match self.new_throwable(t, ncdfe, &msg) {
            Ok(r) => {
                self.set_cause(r, cause);
                Abort::thrown(r)
            }
            Err(e) => e,
        }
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
                // A String constant is the interned literal (JVMS 5.1).
                Some(Constant::String { utf8 }) => {
                    let units = class.pool().utf8_entry(*utf8);
                    let units = units.map(|u| u.units());
                    let units = units.as_deref().unwrap_or(&[]);
                    u64::from(self.intern_units(units)?)
                }
                _ => {
                    let e = format!("a bad ConstantValue for {}", f.name);
                    return Err(Abort::exception(
                        "java.lang.ClassFormatError",
                        e,
                    ));
                }
            };
            let statics = class.statics.get();
            object::store(&self.heap, statics, f.offset, f.kind, v);
        }
        Ok(())
    }
}
