//! Calling Java from Rust, as HotSpot's JavaCalls does from C++: the
//! boot runs System.initPhase1 this way, the VM constructs the
//! exceptions it throws, and the launcher hands an uncaught exception to
//! Thread.dispatchUncaughtException. The callee's frame goes on top of
//! the thread's frames and a nested run of the interpreter runs it,
//! as chapter 8 runs an initializer.
use crate::abort::Abort;
use crate::class::{ClassId, Loader, MethodRef};
use crate::heap::Ref;
use crate::interp::{Frame, MAX_FRAMES, Thread};
use crate::runtime::Vm;

/// Rust calls running inside each other (initializers, constructors of
/// exceptions, natives that call back): each is a Rust call of the
/// interpreter, so their depth is bounded before Rust's own stack is,
/// and deeper is a StackOverflowError, as when HotSpot's native stack
/// runs out.
pub(crate) const MAX_NESTING: usize = 512;

impl Vm {
    /// Runs method `m` with these argument slots (`this` first) on top
    /// of thread `t`, and returns its result slot (0 for void).
    pub(crate) fn call_java(
        &mut self,
        t: &mut Thread,
        m: MethodRef,
        args: &[u64],
    ) -> Result<u64, Abort> {
        if self.trace.call {
            eprintln!(
                "[call] {:1$}{2} (from the VM)",
                "",
                2 * t.frames.len(),
                m.full_name()
            );
        }
        if m.is_native() {
            return self.call_native(m, t, args);
        }
        let lp = t.frames.last().map_or(0, |f| f.sp);
        let top = lp + m.max_locals + m.max_stack;
        if top > t.stack.len()
            || t.frames.len() >= MAX_FRAMES
            || self.nesting >= MAX_NESTING
        {
            let e = "java.lang.StackOverflowError";
            return Err(Abort::exception(e, ""));
        }
        t.stack[lp..lp + args.len()].copy_from_slice(args);
        let base = t.frames.len();
        let class = self.classes[m.class];
        let sync = m.is_synchronized();
        let is_static = m.is_static();
        t.frames.push(Frame {
            pc: 0,
            lp,
            sp: lp + m.max_locals,
            method: m,
            class,
            monitor: 0,
        });
        if sync {
            let o = if is_static {
                self.mirror(m.class)?
            } else {
                args[0] as Ref
            };
            t.frames.last_mut().expect("frame").monitor = o;
            self.monitor_enter(t, o);
        }
        self.nesting += 1;
        let r = self.run(t, base);
        self.nesting -= 1;
        r
    }

    /// A static method of a boot class, by name: the VM's own calls into
    /// java.base (System.initPhase1, Shutdown.shutdown).
    pub(crate) fn call_static(
        &mut self,
        t: &mut Thread,
        class: &str,
        name: &str,
        desc: &str,
        args: &[u64],
    ) -> Result<u64, Abort> {
        let id = self.load_with(Loader::Boot, class)?;
        self.initialize(t, id)?;
        let m = self.method_named(id, name, desc)?;
        self.call_java(t, m, args)
    }

    /// An instance method, selected for the class of `this` as
    /// invokevirtual would (JVMS 5.4.6): in the class or the nearest
    /// superclass that declares it.
    pub(crate) fn call_virtual(
        &mut self,
        t: &mut Thread,
        this: Ref,
        name: &str,
        desc: &str,
        args: &[u64],
    ) -> Result<u64, Abort> {
        let id = self.class_id_of(this);
        let m = self.method_named(id, name, desc)?;
        let mut all = vec![u64::from(this)];
        all.extend_from_slice(args);
        self.call_java(t, m, &all)
    }

    /// `new C(args)`: a new object of class `id` (initialized first)
    /// with the constructor of descriptor `desc` run on it.
    pub(crate) fn construct(
        &mut self,
        t: &mut Thread,
        id: ClassId,
        desc: &str,
        args: &[u64],
    ) -> Result<Ref, Abort> {
        self.initialize(t, id)?;
        let o = self.new_object(id)?;
        let m = self.method_named(id, "<init>", desc)?;
        let mut all = vec![u64::from(o)];
        all.extend_from_slice(args);
        self.call_java(t, m, &all)?;
        Ok(o)
    }

    fn method_named(
        &self,
        id: ClassId,
        name: &str,
        desc: &str,
    ) -> Result<MethodRef, Abort> {
        let found = if name == "<init>" {
            self.classes[id].method(name, desc).cloned()
        } else {
            self.find_method(id, name, desc)
        };
        found.ok_or_else(|| {
            let c = &self.classes[id].name;
            let sig = crate::class::java_signature(c, name, desc);
            Abort::exception("java.lang.NoSuchMethodError", format!("'{sig}'"))
        })
    }
}
