//! The interpreter: frames, the operand stack and the dispatch loop.
//!
//! A thread's stack is one array of 64-bit slots. A frame is a window on
//! it: the method's locals, then its operand stack (JVMS 2.6). A call
//! does not copy its arguments: the caller has pushed them on its operand
//! stack, and those slots become the first locals of the callee.
use crate::abort::Abort;
use crate::arith;
use crate::class::{
    Class, ClassId, ClassRef, Entry, FieldRef, Loader, Method, MethodRef, State,
};
use crate::gc;
use crate::heap::Ref;
use crate::object::{self, Kind};
use crate::op;
use crate::runtime::Vm;
use classfile::Constant;
use classfile::bytecode::mnemonic;
use std::sync::atomic::Ordering::Relaxed;

/// Slots in a thread's stack: 2^20 slots, 8 MB.
pub const STACK_SLOTS: usize = 1 << 20;

/// Frames a thread may have. A method with no arguments, locals or stack
/// takes no slots, so the slots alone do not bound the recursion; HotSpot's
/// frames always take bytes of the thread's stack.
pub const MAX_FRAMES: usize = 1 << 20;

/// One activation of a method.
pub(crate) struct Frame {
    pub method: MethodRef,
    pub class: ClassRef,
    /// The instruction this frame is at: 0 when it starts, the invoke
    /// while it waits for a callee.
    pub pc: usize,
    /// Where its locals start in the thread's stack.
    pub lp: usize,
    /// The first free slot of its operand stack.
    pub sp: usize,
    /// The object a synchronized method locked when it was entered, which
    /// its return or its exception unlocks (chapter 15); 0 if none. The
    /// collector keeps it up to date.
    pub monitor: Ref,
}

/// A Java thread: its slots and the frames over them, innermost last.
pub struct Thread {
    pub(crate) stack: Vec<u64>,
    pub(crate) frames: Vec<Frame>,
    /// Slots Rust holds at a GC point (a native's arguments, copied out
    /// of the frame), and which hold references: roots the collector
    /// rewrites, whichever thread collects (chapter 15).
    pub(crate) extra: Vec<u64>,
    pub(crate) extra_refs: Vec<bool>,
}

impl Thread {
    pub(crate) fn new(slots: usize) -> Thread {
        Thread {
            stack: vec![0; slots],
            frames: Vec::new(),
            extra: Vec::new(),
            extra_refs: Vec::new(),
        }
    }
}

/// What an instruction needs done, with Java code, before it runs.
enum Pending {
    Init(ClassId),
    Link,
    /// A collection, at an allocating instruction that wants this many
    /// bytes (chapters 13 and 14).
    Gc(usize),
    /// monitorenter of an object another thread holds, or a synchronized
    /// method's lock (chapter 15): may block, so it waits outside the
    /// instruction, with the frames written back.
    Enter(Ref),
}

/// The running frame's registers: the stack, the operand stack pointer
/// and the locals pointer. One value of every type fits a slot; a long
/// or double takes two (JVMS 2.6.1, 2.6.2) and its value sits in the
/// first, so dup2 and pop2 can move slots without knowing types.
struct Regs<'a> {
    s: &'a mut [u64],
    sp: usize,
    lp: usize,
}

impl Regs<'_> {
    #[inline(always)]
    fn push(&mut self, v: u64) {
        self.s[self.sp] = v;
        self.sp += 1;
    }
    #[inline(always)]
    fn pop(&mut self) -> u64 {
        self.sp -= 1;
        self.s[self.sp]
    }
    #[inline(always)]
    fn push2(&mut self, v: u64) {
        self.s[self.sp] = v;
        self.sp += 2;
    }
    #[inline(always)]
    fn pop2(&mut self) -> u64 {
        self.sp -= 2;
        self.s[self.sp]
    }
    #[inline(always)]
    fn push_i(&mut self, v: i32) {
        self.push(u64::from(v as u32));
    }
    #[inline(always)]
    fn pop_i(&mut self) -> i32 {
        self.pop() as i32
    }
    #[inline(always)]
    fn push_l(&mut self, v: i64) {
        self.push2(v as u64);
    }
    #[inline(always)]
    fn pop_l(&mut self) -> i64 {
        self.pop2() as i64
    }
    #[inline(always)]
    fn push_f(&mut self, v: f32) {
        self.push(u64::from(v.to_bits()));
    }
    #[inline(always)]
    fn pop_f(&mut self) -> f32 {
        f32::from_bits(self.pop() as u32)
    }
    #[inline(always)]
    fn push_d(&mut self, v: f64) {
        self.push2(v.to_bits());
    }
    #[inline(always)]
    fn pop_d(&mut self) -> f64 {
        f64::from_bits(self.pop2())
    }
    #[inline(always)]
    fn local(&self, n: usize) -> u64 {
        self.s[self.lp + n]
    }
    #[inline(always)]
    fn set_local(&mut self, n: usize, v: u64) {
        self.s[self.lp + n] = v;
    }
}

#[inline(always)]
fn u2(code: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([code[at], code[at + 1]])
}

#[inline(always)]
fn i4(code: &[u8], at: usize) -> i32 {
    i32::from_be_bytes([code[at], code[at + 1], code[at + 2], code[at + 3]])
}

/// The pc after a conditional branch at `pc`: its target if `taken`
/// (a signed 16-bit offset from the branch itself), else the next one.
#[inline(always)]
fn branch(code: &[u8], pc: usize, taken: bool) -> usize {
    if taken {
        let off = u2(code, pc + 1) as i16;
        pc.wrapping_add_signed(isize::from(off))
    } else {
        pc + 3
    }
}

impl Vm {
    /// Runs the thread until its outermost frame returns, and returns that
    /// frame's result. If the program stops, the abort carries the stack.
    pub(crate) fn interpret(&mut self, t: &mut Thread) -> Result<u64, Abort> {
        self.run(t, 0).map_err(|e| with_stack(e, t))
    }

    /// Runs the frames above the first `base` until the frame at `base`
    /// returns, and returns its result. An initializer runs this way, in
    /// a Rust call of its own (init.rs); an exception that no frame above
    /// `base` catches comes back as an `Abort` of kind `Thrown`.
    pub(crate) fn run(
        &mut self,
        t: &mut Thread,
        base_frames: usize,
    ) -> Result<u64, Abort> {
        let base = base_frames;
        // What the last instruction needs done before it can run: a class
        // initialized (init! below), or a call site or constant linked
        // by Java code (link! below). Both run Java code on this thread,
        // so they happen here, outside the instruction.
        let mut pending: Option<Pending> = None;
        'frames: loop {
            if let Some(Pending::Enter(o)) = pending {
                pending = None;
                self.monitor_enter(t, o);
                continue 'frames;
            }
            // A safepoint poll (chapter 15): every frame is written back,
            // and no Rust variable here holds a reference.
            self.poll(t);
            if let Some(p) = pending.take() {
                // Initializers and linking run Java code from Rust, where
                // no GC point may collect (gc.rs): a GC point before
                // them, if a quarter of the heap is not free.
                if !matches!(p, Pending::Gc(_))
                    && self.gc_wanted(self.heap.eden.capacity() / 4)
                {
                    self.collect(t, &mut [], &[], gc::ALLOCATION, 0);
                }
                // JVMS 5.5. When it returns, the class is initialized (or
                // being initialized by this thread) and the instruction
                // runs again; if it fails, the instruction throws.
                let done = match p {
                    Pending::Init(id) => self.initialize(t, id),
                    Pending::Link => self.link_here(t),
                    Pending::Gc(bytes) => {
                        self.collect(t, &mut [], &[], gc::ALLOCATION, bytes);
                        Ok(())
                    }
                    Pending::Enter(_) => unreachable!("handled above"),
                };
                if let Err(e) = done {
                    self.throw(t, e, base)?;
                }
                continue 'frames;
            }
            let f = t.frames.last().expect("a frame to run");
            let m = f.method;
            let cls = f.class;
            let code: &[u8] = &m.code;
            let mut pc = f.pc;
            let mut r = Regs {
                s: &mut t.stack,
                sp: f.sp,
                lp: f.lp,
            };
            // Throw what went wrong from this instruction (exception.rs):
            // a handler continues at its frame's handler pc; anything
            // else ends the run.
            macro_rules! fail {
                ($e:expr) => {{
                    let e = $e;
                    let f = t.frames.last_mut().expect("frame");
                    // The exception's constructor runs above this frame.
                    f.pc = pc;
                    f.sp = r.sp;
                    match self.throw(t, e, base) {
                        Ok(()) => continue 'frames,
                        Err(e) => return Err(e),
                    }
                }};
            }
            macro_rules! check {
                ($e:expr) => {
                    match $e {
                        Ok(v) => v,
                        Err(e) => fail!(e),
                    }
                };
            }
            // Return `v` (`n` slots) to the caller: it goes where the
            // caller's arguments were, the callee's first local.
            macro_rules! ret {
                ($v:expr, $n:expr) => {{
                    let v = $v;
                    let done = t.frames.pop().expect("frame");
                    if done.monitor != 0 {
                        // JVMS 2.11.10: a synchronized method's return
                        // unlocks its monitor.
                        if let Err(e) = self.monitor_exit(done.monitor) {
                            t.frames.push(done);
                            fail!(e);
                        }
                    }
                    if t.frames.len() == base {
                        return Ok(v);
                    }
                    let caller = t.frames.last_mut().expect("frame");
                    r.s[done.lp] = v;
                    caller.sp = done.lp + $n;
                    caller.pc += invoke_len(caller.method.code[caller.pc]);
                    continue 'frames;
                }};
            }
            // Call `callee`, whose arguments (`this` first, if it has one)
            // are the top slots of the operand stack; the invoke
            // instruction is `$len` bytes long.
            macro_rules! invoke {
                ($callee:expr, $len:expr) => {{
                    let mut callee: MethodRef = $callee;
                    // A method handle intrinsic is not a method to run: it
                    // names, from its arguments, the method to run (and
                    // drops a trailing MemberName). invoke.rs.
                    while let Some(kind) = callee.intrinsic {
                        let base = r.sp - callee.arg_slots;
                        let args = &r.s[base..r.sp];
                        let (target, pop) =
                            check!(self.select_intrinsic(kind, args));
                        if pop {
                            r.sp -= 1;
                        }
                        callee = target;
                    }
                    if self.trace.call {
                        let indent = 2 * t.frames.len();
                        eprintln!(
                            "[call] {:indent$}{}",
                            "",
                            callee.full_name()
                        );
                    }
                    let base = r.sp - callee.arg_slots;
                    if callee.is_native() {
                        // The arguments are copied out, so the native can
                        // run Java code above this frame (call.rs).
                        let mut buf = [0u64; 8];
                        let n = callee.arg_slots;
                        let mut heap_args;
                        let args: &mut [u64] = if n <= buf.len() {
                            buf[..n].copy_from_slice(&r.s[base..r.sp]);
                            &mut buf[..n]
                        } else {
                            heap_args = r.s[base..r.sp].to_vec();
                            &mut heap_args
                        };
                        let f = t.frames.last_mut().expect("frame");
                        f.pc = pc;
                        f.sp = base;
                        // A GC point: the arguments are copied out, so
                        // they are roots of their own, which a moving
                        // collector rewrites (the descriptor says which
                        // hold references).
                        if self.gc_wanted(0) {
                            self.native_gc_point(t, &callee, args);
                        }
                        let args: &[u64] = args;
                        match self.call_native(&callee, t, args) {
                            Ok(v) => {
                                let f = t.frames.last_mut().expect("frame");
                                match callee.ret_slots {
                                    0 => {}
                                    k => {
                                        t.stack[base] = v;
                                        f.sp = base + k;
                                    }
                                }
                                f.pc = pc + $len;
                                continue 'frames;
                            }
                            Err(e) => match self.throw_from_native(
                                t,
                                &callee,
                                e,
                                base_frames,
                            ) {
                                Ok(()) => continue 'frames,
                                Err(e) => return Err(e),
                            },
                        }
                    }
                    let top = base + callee.max_locals + callee.max_stack;
                    if top > r.s.len() || t.frames.len() >= MAX_FRAMES {
                        let e = "java.lang.StackOverflowError";
                        fail!(Abort::exception(e, ""));
                    }
                    t.frames.last_mut().expect("frame").pc = pc;
                    let class = self.classes[callee.class].clone();
                    let sync = callee.is_synchronized();
                    t.frames.push(Frame {
                        pc: 0,
                        lp: base,
                        sp: base + callee.max_locals,
                        method: callee,
                        class,
                        monitor: 0,
                    });
                    // JVMS 2.11.10: a synchronized method locks its
                    // receiver, or its class's Class object, first.
                    if sync {
                        let f = t.frames.last().expect("frame");
                        let o = if f.method.is_static() {
                            let c = f.method.class;
                            check!(self.mirror(c))
                        } else {
                            r.s[base] as Ref
                        };
                        t.frames.last_mut().expect("frame").monitor = o;
                        if !self.try_enter(o) {
                            pending = Some(Pending::Enter(o));
                        }
                    }
                    // Chapter 16: a callee with machine code runs it
                    // (jit.rs), on the frame just pushed, unless it must
                    // wait for its lock first.
                    if self.jit.on
                        && pending.is_none()
                        && let Err(e) = self.jit_call(t)
                        && let Err(e) = self.throw(t, e, base_frames)
                    {
                        return Err(e);
                    }
                    continue 'frames;
                }};
            }
            // JVMS 5.5: before new, getstatic, putstatic or invokestatic
            // uses class `id`, initialize it: leave this frame at the
            // instruction, which runs again once the class is initialized
            // or this thread is initializing it (step 3).
            macro_rules! init {
                ($id:expr) => {
                    if !self.class_usable($id) {
                        let f = t.frames.last_mut().expect("frame");
                        f.pc = pc;
                        f.sp = r.sp;
                        pending = Some(Pending::Init($id));
                        continue 'frames;
                    }
                };
            }
            // JVMS 5.4.3.5, 5.4.3.6: this instruction needs a call site or
            // a constant linked first (link_here), then runs again.
            macro_rules! link {
                () => {{
                    let f = t.frames.last_mut().expect("frame");
                    f.pc = pc;
                    f.sp = r.sp;
                    pending = Some(Pending::Link);
                    continue 'frames;
                }};
            }
            // A GC point (chapter 13): before an instruction allocates
            // `bytes`, collect if the heap is nearly full. The frame is
            // left at the instruction with its operands on the stack,
            // where the collector's maps expect them, and the
            // instruction runs again afterwards.
            macro_rules! gc {
                ($bytes:expr) => {
                    let bytes = $bytes;
                    if self.gc_wanted(bytes) {
                        let f = t.frames.last_mut().expect("frame");
                        f.pc = pc;
                        f.sp = r.sp;
                        pending = Some(Pending::Gc(bytes));
                        continue 'frames;
                    }
                };
            }
            // Whether a resolved static member may be cached: only once its
            // class is initialized, so that the next use checks again until
            // then (HotSpot does the same).
            macro_rules! settled {
                ($id:expr) => {
                    self.classes[$id].state.get() == State::Initialized
                };
            }
            // A branch to `to`; a backward one is a safepoint poll
            // (chapter 15), with the frame written back at the target.
            macro_rules! jump {
                ($to:expr) => {{
                    let to = $to;
                    if to < pc {
                        // Chapter 16: a loop's backward branches count
                        // toward compiling its method. Chapter 17: a hot
                        // loop goes on in optimized code compiled for its
                        // header (OSR), if there is some by now.
                        if self.jit.on {
                            m.jit.backedge();
                            if self.osr_wanted(m) {
                                let f = t.frames.last_mut().expect("frame");
                                f.pc = to;
                                f.sp = r.sp;
                                match self.jit_osr(t, base, to) {
                                    Ok(Some(v)) => return Ok(v),
                                    Ok(None) => continue 'frames,
                                    Err(e) => match self.throw(t, e, base) {
                                        Ok(()) => continue 'frames,
                                        Err(e) => return Err(e),
                                    },
                                }
                            }
                        }
                        if self.safepoint.requested.load(Relaxed) {
                            let f = t.frames.last_mut().expect("frame");
                            f.pc = to;
                            f.sp = r.sp;
                            continue 'frames;
                        }
                    }
                    pc = to;
                }};
            }
            loop {
                let opcode = code[pc];
                match opcode {
                    op::NOP => pc += 1,
                    op::ACONST_NULL => {
                        r.push(0);
                        pc += 1;
                    }
                    op::ICONST_M1..=op::ICONST_5 => {
                        r.push_i(i32::from(opcode) - i32::from(op::ICONST_0));
                        pc += 1;
                    }
                    op::LCONST_0 | op::LCONST_1 => {
                        r.push_l(i64::from(opcode - op::LCONST_0));
                        pc += 1;
                    }
                    op::FCONST_0..=op::FCONST_2 => {
                        r.push_f(f32::from(opcode - op::FCONST_0));
                        pc += 1;
                    }
                    op::DCONST_0 | op::DCONST_1 => {
                        r.push_d(f64::from(opcode - op::DCONST_0));
                        pc += 1;
                    }
                    op::BIPUSH => {
                        r.push_i(i32::from(code[pc + 1] as i8));
                        pc += 2;
                    }
                    op::SIPUSH => {
                        r.push_i(i32::from(u2(code, pc + 1) as i16));
                        pc += 3;
                    }
                    op::LDC | op::LDC_W | op::LDC2_W => {
                        let (index, len) = if opcode == op::LDC {
                            (u16::from(code[pc + 1]), 2)
                        } else {
                            (u2(code, pc + 1), 3)
                        };
                        match cls.pool().get(index) {
                            Some(Constant::Integer(v)) => r.push_i(*v),
                            Some(Constant::Float(v)) => r.push_f(*v),
                            Some(Constant::Long(v)) => r.push_l(*v),
                            Some(Constant::Double(v)) => r.push_d(*v),
                            // JVMS 5.1: a string literal is a reference to
                            // the one interned String with its characters.
                            Some(Constant::String { utf8 }) => {
                                let v = match cls.cache[usize::from(index)]
                                    .get()
                                {
                                    Some(Entry::Ref(v)) => v.get(),
                                    _ => {
                                        let u = cls.pool().utf8_entry(*utf8);
                                        let u = u.map(|u| u.units());
                                        let u = u.as_deref().unwrap_or(&[]);
                                        let v = check!(self.intern_units(u));
                                        let _ = cls.cache[usize::from(index)]
                                            .set(Entry::Ref(v.into()));
                                        v
                                    }
                                };
                                r.push(u64::from(v));
                            }
                            // A class literal: the Class object of the
                            // class, resolved (JVMS 5.4.3.1), not
                            // initialized.
                            Some(Constant::Class { .. }) => {
                                let v =
                                    match cls.cache[usize::from(index)].get() {
                                        Some(Entry::Ref(v)) => v.get(),
                                        Some(Entry::Class(id)) => {
                                            check!(self.mirror(*id))
                                        }
                                        _ => {
                                            let id = check!(
                                                self.resolve_class(cls, index)
                                            );
                                            check!(self.mirror(id))
                                        }
                                    };
                                r.push(u64::from(v));
                            }
                            // JVMS 5.4.3.5 and 5.4.3.6: a MethodType, a
                            // MethodHandle, or a dynamically-computed
                            // constant, linked by Java code the first time.
                            Some(Constant::MethodType { .. })
                            | Some(Constant::MethodHandle { .. }) => {
                                match cls.cache[usize::from(index)].get() {
                                    Some(Entry::Ref(v)) => {
                                        r.push(u64::from(v.get()))
                                    }
                                    _ => link!(),
                                }
                            }
                            Some(Constant::Dynamic {
                                name_and_type, ..
                            }) => {
                                let Some(Entry::Ref(v)) =
                                    cls.cache[usize::from(index)].get()
                                else {
                                    link!()
                                };
                                let desc = cls
                                    .pool()
                                    .name_and_type(*name_and_type)
                                    .map_or("", |(_, d)| d);
                                match self.constant_value(desc, v.get()) {
                                    (x, 2) => r.push2(x),
                                    (x, _) => r.push(x),
                                }
                            }
                            _ => fail!(Abort::exception(
                                "java.lang.VerifyError",
                                format!("ldc of constant pool index {index}")
                            )),
                        }
                        pc += len;
                    }

                    // Loads and stores: locals to the operand stack and
                    // back. A long or double moves its first slot.
                    op::ILOAD | op::FLOAD | op::ALOAD => {
                        r.push(r.local(usize::from(code[pc + 1])));
                        pc += 2;
                    }
                    op::LLOAD | op::DLOAD => {
                        r.push2(r.local(usize::from(code[pc + 1])));
                        pc += 2;
                    }
                    op::ILOAD_0..=op::ILOAD_3 => {
                        r.push(r.local(usize::from(opcode - op::ILOAD_0)));
                        pc += 1;
                    }
                    op::LLOAD_0..=op::LLOAD_3 => {
                        r.push2(r.local(usize::from(opcode - op::LLOAD_0)));
                        pc += 1;
                    }
                    op::FLOAD_0..=op::FLOAD_3 => {
                        r.push(r.local(usize::from(opcode - op::FLOAD_0)));
                        pc += 1;
                    }
                    op::DLOAD_0..=op::DLOAD_3 => {
                        r.push2(r.local(usize::from(opcode - op::DLOAD_0)));
                        pc += 1;
                    }
                    op::ALOAD_0..=op::ALOAD_3 => {
                        r.push(r.local(usize::from(opcode - op::ALOAD_0)));
                        pc += 1;
                    }
                    op::ISTORE | op::FSTORE | op::ASTORE => {
                        let v = r.pop();
                        r.set_local(usize::from(code[pc + 1]), v);
                        pc += 2;
                    }
                    op::LSTORE | op::DSTORE => {
                        let v = r.pop2();
                        r.set_local(usize::from(code[pc + 1]), v);
                        pc += 2;
                    }
                    op::ISTORE_0..=op::ISTORE_3 => {
                        let v = r.pop();
                        r.set_local(usize::from(opcode - op::ISTORE_0), v);
                        pc += 1;
                    }
                    op::LSTORE_0..=op::LSTORE_3 => {
                        let v = r.pop2();
                        r.set_local(usize::from(opcode - op::LSTORE_0), v);
                        pc += 1;
                    }
                    op::FSTORE_0..=op::FSTORE_3 => {
                        let v = r.pop();
                        r.set_local(usize::from(opcode - op::FSTORE_0), v);
                        pc += 1;
                    }
                    op::DSTORE_0..=op::DSTORE_3 => {
                        let v = r.pop2();
                        r.set_local(usize::from(opcode - op::DSTORE_0), v);
                        pc += 1;
                    }
                    op::ASTORE_0..=op::ASTORE_3 => {
                        let v = r.pop();
                        r.set_local(usize::from(opcode - op::ASTORE_0), v);
                        pc += 1;
                    }

                    // The stack instructions move slots, whatever they
                    // hold (JVMS 6.5 dup2: "one or two values").
                    op::POP => {
                        r.sp -= 1;
                        pc += 1;
                    }
                    op::POP2 => {
                        r.sp -= 2;
                        pc += 1;
                    }
                    op::DUP => {
                        let v = r.s[r.sp - 1];
                        r.push(v);
                        pc += 1;
                    }
                    op::DUP_X1 => {
                        let (b, a) = (r.pop(), r.pop());
                        r.push(b);
                        r.push(a);
                        r.push(b);
                        pc += 1;
                    }
                    op::DUP_X2 => {
                        let (c, b, a) = (r.pop(), r.pop(), r.pop());
                        r.push(c);
                        r.push(a);
                        r.push(b);
                        r.push(c);
                        pc += 1;
                    }
                    op::DUP2 => {
                        let (b, a) = (r.s[r.sp - 1], r.s[r.sp - 2]);
                        r.push(a);
                        r.push(b);
                        pc += 1;
                    }
                    op::DUP2_X1 => {
                        let (c, b, a) = (r.pop(), r.pop(), r.pop());
                        r.push(b);
                        r.push(c);
                        r.push(a);
                        r.push(b);
                        r.push(c);
                        pc += 1;
                    }
                    op::DUP2_X2 => {
                        let (d, c, b, a) = (r.pop(), r.pop(), r.pop(), r.pop());
                        r.push(c);
                        r.push(d);
                        r.push(a);
                        r.push(b);
                        r.push(c);
                        r.push(d);
                        pc += 1;
                    }
                    op::SWAP => {
                        let (b, a) = (r.pop(), r.pop());
                        r.push(b);
                        r.push(a);
                        pc += 1;
                    }

                    // int arithmetic wraps around (JVMS 2.11.3: "do not
                    // indicate overflow"); division has its own rules.
                    op::IADD => {
                        let (b, a) = (r.pop_i(), r.pop_i());
                        r.push_i(a.wrapping_add(b));
                        pc += 1;
                    }
                    op::ISUB => {
                        let (b, a) = (r.pop_i(), r.pop_i());
                        r.push_i(a.wrapping_sub(b));
                        pc += 1;
                    }
                    op::IMUL => {
                        let (b, a) = (r.pop_i(), r.pop_i());
                        r.push_i(a.wrapping_mul(b));
                        pc += 1;
                    }
                    op::IDIV => {
                        let (b, a) = (r.pop_i(), r.pop_i());
                        r.push_i(check!(arith::idiv(a, b)));
                        pc += 1;
                    }
                    op::IREM => {
                        let (b, a) = (r.pop_i(), r.pop_i());
                        r.push_i(check!(arith::irem(a, b)));
                        pc += 1;
                    }
                    op::INEG => {
                        let a = r.pop_i();
                        r.push_i(a.wrapping_neg());
                        pc += 1;
                    }
                    op::ISHL | op::ISHR | op::IUSHR => {
                        let (n, a) = (r.pop_i(), r.pop_i());
                        r.push_i(match opcode {
                            op::ISHL => arith::ishl(a, n),
                            op::ISHR => arith::ishr(a, n),
                            _ => arith::iushr(a, n),
                        });
                        pc += 1;
                    }
                    op::IAND | op::IOR | op::IXOR => {
                        let (b, a) = (r.pop_i(), r.pop_i());
                        r.push_i(match opcode {
                            op::IAND => a & b,
                            op::IOR => a | b,
                            _ => a ^ b,
                        });
                        pc += 1;
                    }
                    op::IINC => {
                        let n = usize::from(code[pc + 1]);
                        let c = i32::from(code[pc + 2] as i8);
                        let v = (r.local(n) as i32).wrapping_add(c);
                        r.set_local(n, u64::from(v as u32));
                        pc += 3;
                    }

                    op::LADD
                    | op::LSUB
                    | op::LMUL
                    | op::LAND
                    | op::LOR
                    | op::LXOR => {
                        let (b, a) = (r.pop_l(), r.pop_l());
                        r.push_l(match opcode {
                            op::LADD => a.wrapping_add(b),
                            op::LSUB => a.wrapping_sub(b),
                            op::LMUL => a.wrapping_mul(b),
                            op::LAND => a & b,
                            op::LOR => a | b,
                            _ => a ^ b,
                        });
                        pc += 1;
                    }
                    op::LDIV | op::LREM => {
                        let (b, a) = (r.pop_l(), r.pop_l());
                        let v = if opcode == op::LDIV {
                            arith::ldiv(a, b)
                        } else {
                            arith::lrem(a, b)
                        };
                        r.push_l(check!(v));
                        pc += 1;
                    }
                    op::LNEG => {
                        let a = r.pop_l();
                        r.push_l(a.wrapping_neg());
                        pc += 1;
                    }
                    // The shift count is an int, the value a long.
                    op::LSHL | op::LSHR | op::LUSHR => {
                        let (n, a) = (r.pop_i(), r.pop_l());
                        r.push_l(match opcode {
                            op::LSHL => arith::lshl(a, n),
                            op::LSHR => arith::lshr(a, n),
                            _ => arith::lushr(a, n),
                        });
                        pc += 1;
                    }

                    // Floating point: IEEE 754 with round to nearest, as
                    // Rust's operators do; since Java 17 always strict
                    // (JVMS 2.8). frem and drem truncate, like C's fmod
                    // and Rust's %, unlike IEEE's remainder.
                    op::FADD | op::FSUB | op::FMUL | op::FDIV | op::FREM => {
                        let (b, a) = (r.pop_f(), r.pop_f());
                        r.push_f(match opcode {
                            op::FADD => a + b,
                            op::FSUB => a - b,
                            op::FMUL => a * b,
                            op::FDIV => a / b,
                            _ => a % b,
                        });
                        pc += 1;
                    }
                    op::DADD | op::DSUB | op::DMUL | op::DDIV | op::DREM => {
                        let (b, a) = (r.pop_d(), r.pop_d());
                        r.push_d(match opcode {
                            op::DADD => a + b,
                            op::DSUB => a - b,
                            op::DMUL => a * b,
                            op::DDIV => a / b,
                            _ => a % b,
                        });
                        pc += 1;
                    }
                    op::FNEG => {
                        let a = r.pop_f();
                        r.push_f(-a);
                        pc += 1;
                    }
                    op::DNEG => {
                        let a = r.pop_d();
                        r.push_d(-a);
                        pc += 1;
                    }

                    // Conversions (JVMS 6.5 i2l ... i2s).
                    op::I2L => {
                        let a = r.pop_i();
                        r.push_l(i64::from(a));
                        pc += 1;
                    }
                    op::I2F => {
                        let a = r.pop_i();
                        r.push_f(a as f32);
                        pc += 1;
                    }
                    op::I2D => {
                        let a = r.pop_i();
                        r.push_d(f64::from(a));
                        pc += 1;
                    }
                    op::L2I => {
                        let a = r.pop_l();
                        r.push_i(a as i32);
                        pc += 1;
                    }
                    op::L2F => {
                        let a = r.pop_l();
                        r.push_f(a as f32);
                        pc += 1;
                    }
                    op::L2D => {
                        let a = r.pop_l();
                        r.push_d(a as f64);
                        pc += 1;
                    }
                    op::F2I => {
                        let a = r.pop_f();
                        r.push_i(arith::f2i(a));
                        pc += 1;
                    }
                    op::F2L => {
                        let a = r.pop_f();
                        r.push_l(arith::f2l(a));
                        pc += 1;
                    }
                    op::F2D => {
                        let a = r.pop_f();
                        r.push_d(f64::from(a));
                        pc += 1;
                    }
                    op::D2I => {
                        let a = r.pop_d();
                        r.push_i(arith::d2i(a));
                        pc += 1;
                    }
                    op::D2L => {
                        let a = r.pop_d();
                        r.push_l(arith::d2l(a));
                        pc += 1;
                    }
                    op::D2F => {
                        let a = r.pop_d();
                        r.push_f(a as f32);
                        pc += 1;
                    }
                    op::I2B | op::I2C | op::I2S => {
                        let a = r.pop_i();
                        r.push_i(match opcode {
                            op::I2B => arith::i2b(a),
                            op::I2C => arith::i2c(a),
                            _ => arith::i2s(a),
                        });
                        pc += 1;
                    }

                    // Comparisons push -1, 0 or 1 for an if<cond> to test.
                    op::LCMP => {
                        let (b, a) = (r.pop_l(), r.pop_l());
                        r.push_i(arith::lcmp(a, b));
                        pc += 1;
                    }
                    op::FCMPL | op::FCMPG => {
                        let (b, a) = (r.pop_f(), r.pop_f());
                        let nan = if opcode == op::FCMPL { -1 } else { 1 };
                        r.push_i(arith::fcmp(a, b, nan));
                        pc += 1;
                    }
                    op::DCMPL | op::DCMPG => {
                        let (b, a) = (r.pop_d(), r.pop_d());
                        let nan = if opcode == op::DCMPL { -1 } else { 1 };
                        r.push_i(arith::dcmp(a, b, nan));
                        pc += 1;
                    }

                    // Branches.
                    op::IFEQ => jump!(branch(code, pc, r.pop_i() == 0)),
                    op::IFNE => jump!(branch(code, pc, r.pop_i() != 0)),
                    op::IFLT => jump!(branch(code, pc, r.pop_i() < 0)),
                    op::IFGE => jump!(branch(code, pc, r.pop_i() >= 0)),
                    op::IFGT => jump!(branch(code, pc, r.pop_i() > 0)),
                    op::IFLE => jump!(branch(code, pc, r.pop_i() <= 0)),
                    op::IF_ICMPEQ..=op::IF_ICMPLE => {
                        let (b, a) = (r.pop_i(), r.pop_i());
                        let taken = match opcode {
                            op::IF_ICMPEQ => a == b,
                            op::IF_ICMPNE => a != b,
                            op::IF_ICMPLT => a < b,
                            op::IF_ICMPGE => a >= b,
                            op::IF_ICMPGT => a > b,
                            _ => a <= b,
                        };
                        jump!(branch(code, pc, taken));
                    }
                    op::IF_ACMPEQ | op::IF_ACMPNE => {
                        let (b, a) = (r.pop(), r.pop());
                        jump!(branch(
                            code,
                            pc,
                            (a == b) == (opcode == op::IF_ACMPEQ),
                        ));
                    }
                    op::IFNULL => jump!(branch(code, pc, r.pop() == 0)),
                    op::IFNONNULL => jump!(branch(code, pc, r.pop() != 0)),
                    op::GOTO => jump!(branch(code, pc, true)),
                    op::GOTO_W => {
                        let off = i4(code, pc + 1) as isize;
                        jump!(pc.wrapping_add_signed(off));
                    }
                    // The switches' operands start at the next multiple of
                    // 4 from the start of the code (JVMS 6.5).
                    op::TABLESWITCH => {
                        let at = (pc + 4) & !3;
                        let (low, high) = (i4(code, at + 4), i4(code, at + 8));
                        let key = r.pop_i();
                        let off = if key < low || key > high {
                            i4(code, at)
                        } else {
                            let i = key.wrapping_sub(low) as u32 as usize;
                            i4(code, at + 12 + 4 * i)
                        };
                        jump!(pc.wrapping_add_signed(off as isize));
                    }
                    // JVMS 6.5: the pairs are sorted by key, so we can
                    // search them by halves.
                    op::LOOKUPSWITCH => {
                        let at = (pc + 4) & !3;
                        let key = r.pop_i();
                        let (mut lo, mut hi) = (0, i4(code, at + 4) as usize);
                        let mut off = i4(code, at);
                        while lo < hi {
                            let mid = (lo + hi) / 2;
                            let k = i4(code, at + 8 + 8 * mid);
                            if k == key {
                                off = i4(code, at + 12 + 8 * mid);
                                break;
                            } else if k < key {
                                lo = mid + 1;
                            } else {
                                hi = mid;
                            }
                        }
                        jump!(pc.wrapping_add_signed(off as isize));
                    }

                    op::IRETURN | op::FRETURN | op::ARETURN => ret!(r.pop(), 1),
                    op::LRETURN | op::DRETURN => ret!(r.pop2(), 2),
                    op::RETURN => ret!(0, 0),

                    op::INVOKESTATIC => {
                        let index = u2(code, pc + 1);
                        let slot = &cls.cache[usize::from(index)];
                        let callee = match slot.get() {
                            Some(Entry::Method(m)) => *m,
                            // Cached only once its class is initialized.
                            _ => {
                                let m = check!(self.resolve_static(cls, index));
                                init!(m.class);
                                if settled!(m.class) {
                                    let _ = slot.set(Entry::Method(m));
                                }
                                m
                            }
                        };
                        invoke!(callee, 3)
                    }
                    // JVMS 6.5 invokevirtual, invokeinterface: select the
                    // method for the class of `this` (JVMS 5.4.6), through
                    // the vtable or the itable loading built.
                    op::INVOKEVIRTUAL | op::INVOKEINTERFACE => {
                        let index = u2(code, pc + 1);
                        let slot = &cls.cache[usize::from(index)];
                        if slot.get().is_none() {
                            // MethodHandle.invokeExact and its kind: the
                            // JDK links the call (JVMS 6.5 invokevirtual,
                            // signature polymorphic methods).
                            let generic = opcode == op::INVOKEVIRTUAL
                                && check!(self.is_generic_invoker(cls, index));
                            if generic {
                                link!();
                            }
                            check!(self.resolve_virtual(cls, index, opcode));
                        }
                        let entry = slot.get().expect("resolved");
                        if let Entry::Linked(l) = entry {
                            // The invoker takes the call's arguments and
                            // then the appendix (a MethodType here).
                            let l = l.clone();
                            r.push(u64::from(l.appendix.get()));
                            invoke!(l.invoker, 3)
                        }
                        let (Entry::Method(mr)
                        | Entry::Virtual(mr, _)
                        | Entry::Interface(mr, ..)) = entry
                        else {
                            unreachable!("an invoke resolves to a method")
                        };
                        let this = r.s[r.sp - mr.arg_slots] as Ref;
                        if this == 0 {
                            fail!(null_pointer(cls, m, pc));
                        }
                        let rc = self.heap.get::<u32>(this, object::CLASS);
                        let rc = &self.classes[rc as ClassId];
                        let callee = match entry {
                            Entry::Virtual(_, i) => &rc.vtable()[*i],
                            // JVMS 6.5: the class of `this` must implement
                            // the interface the instruction names; the
                            // method is in its own interface's itable part.
                            Entry::Interface(_, named, at) => {
                                let ok = *named == mr.class
                                    || rc.all_interfaces.contains(named);
                                let mut parts = rc.itable().iter();
                                let part =
                                    parts.find(|p| p.interface == mr.class);
                                match (part, at) {
                                    (Some(p), Some(i)) if ok => &p.methods[*i],
                                    (Some(_), None) if ok => mr,
                                    _ => fail!(not_implemented(
                                        rc,
                                        self.classes[*named]
                                    )),
                                }
                            }
                            _ => mr,
                        };
                        if let Some(e) = self.not_callable(callee, mr, rc.id) {
                            fail!(e);
                        }
                        let callee = *callee;
                        let len = invoke_len(opcode);
                        invoke!(callee, len)
                    }
                    // JVMS 6.5 invokespecial: constructors, private
                    // methods, super.m() and I.super.m().
                    op::INVOKESPECIAL => {
                        let index = u2(code, pc + 1);
                        let callee = match cls.special[usize::from(index)].get()
                        {
                            Some(&m) => Entry::Method(m),
                            None => check!(self.resolve_special(cls, index)),
                        };
                        let Entry::Method(callee) = callee else {
                            unreachable!("invokespecial resolves to a method")
                        };
                        let this = r.s[r.sp - callee.arg_slots] as Ref;
                        if this == 0 {
                            fail!(null_pointer(cls, m, pc));
                        }
                        let rc = self.heap.get::<u32>(this, object::CLASS);
                        let e = self.not_callable(callee, callee, rc as usize);
                        if let Some(e) = e {
                            fail!(e);
                        }
                        invoke!(callee, 3)
                    }

                    // JVMS 6.5 invokedynamic: each instruction is a call
                    // site of its own, linked once by its bootstrap
                    // method; then a call of the invoker the JDK chose,
                    // with the appendix after the arguments.
                    op::INVOKEDYNAMIC => {
                        let key =
                            (std::ptr::from_ref::<Method>(m) as usize, pc);
                        let found =
                            self.call_sites.read().unwrap().get(&key).cloned();
                        let Some(l) = found else { link!() };
                        r.push(u64::from(l.appendix.get()));
                        invoke!(l.invoker, 5)
                    }

                    // Objects.
                    op::NEW => {
                        let index = u2(code, pc + 1);
                        let id = match cls.cache[usize::from(index)].get() {
                            Some(Entry::Class(id)) => *id,
                            _ => check!(self.resolve_class(cls, index)),
                        };
                        init!(id);
                        gc!(self.classes[id].instance_size);
                        let obj = check!(self.new_object(id));
                        r.push(u64::from(obj));
                        pc += 3;
                    }
                    op::GETFIELD | op::GETSTATIC => {
                        let is_static = opcode == op::GETSTATIC;
                        let index = u2(code, pc + 1);
                        let f = match cls.cache[usize::from(index)].get() {
                            Some(Entry::Field(f))
                                if f.is_static == is_static =>
                            {
                                *f
                            }
                            _ => {
                                let f = check!(
                                    self.resolve_field(cls, index, is_static)
                                );
                                if is_static {
                                    init!(f.class);
                                }
                                if !is_static || settled!(f.class) {
                                    let _ = cls.cache[usize::from(index)]
                                        .set(Entry::Field(f));
                                }
                                f
                            }
                        };
                        let base = if is_static {
                            self.classes[f.class].statics.get()
                        } else {
                            r.pop() as Ref
                        };
                        if base == 0 {
                            fail!(null_pointer(cls, m, pc));
                        }
                        let v = if f.volatile {
                            object::load_volatile(
                                &self.heap, base, f.offset, f.kind,
                            )
                        } else {
                            object::load(&self.heap, base, f.offset, f.kind)
                        };
                        if f.kind.slots() == 2 {
                            r.push2(v);
                        } else {
                            r.push(v);
                        }
                        pc += 3;
                    }
                    op::PUTFIELD | op::PUTSTATIC => {
                        let is_static = opcode == op::PUTSTATIC;
                        let index = u2(code, pc + 1);
                        let f: FieldRef = match cls.cache[usize::from(index)]
                            .get()
                        {
                            Some(Entry::Field(f))
                                if f.is_static == is_static =>
                            {
                                *f
                            }
                            _ => {
                                let f = check!(
                                    self.resolve_field(cls, index, is_static)
                                );
                                if is_static {
                                    init!(f.class);
                                }
                                if !is_static || settled!(f.class) {
                                    let _ = cls.cache[usize::from(index)]
                                        .set(Entry::Field(f));
                                }
                                f
                            }
                        };
                        let v = if f.kind.slots() == 2 {
                            r.pop2()
                        } else {
                            r.pop()
                        };
                        let base = if is_static {
                            self.classes[f.class].statics.get()
                        } else {
                            r.pop() as Ref
                        };
                        if base == 0 {
                            fail!(null_pointer(cls, m, pc));
                        }
                        if f.volatile {
                            object::store_volatile(
                                &self.heap, base, f.offset, f.kind, v,
                            );
                        } else {
                            object::store(
                                &self.heap, base, f.offset, f.kind, v,
                            );
                        }
                        pc += 3;
                    }

                    // JVMS 6.5 athrow: throw the object on top of the stack
                    // (exception.rs finds the handler).
                    op::ATHROW => {
                        let ex = r.pop() as Ref;
                        if ex == 0 {
                            fail!(null_pointer(cls, m, pc));
                        }
                        fail!(Abort::thrown(ex));
                    }
                    // JVMS 6.5 monitorenter and monitorexit (monitor.rs): a
                    // thin lock in the fast path; an object another
                    // thread holds waits outside the instruction, at
                    // the next pc, with the object off the stack.
                    op::MONITORENTER => {
                        let o = r.pop() as Ref;
                        if o == 0 {
                            fail!(null_pointer(cls, m, pc));
                        }
                        pc += 1;
                        if !self.try_enter(o) {
                            let f = t.frames.last_mut().expect("frame");
                            f.pc = pc;
                            f.sp = r.sp;
                            pending = Some(Pending::Enter(o));
                            continue 'frames;
                        }
                    }
                    op::MONITOREXIT => {
                        let o = r.pop() as Ref;
                        if o == 0 {
                            fail!(null_pointer(cls, m, pc));
                        }
                        check!(self.monitor_exit(o));
                        pc += 1;
                    }
                    // JVMS 6.5 checkcast and instanceof: null passes the
                    // first and fails the second.
                    op::CHECKCAST | op::INSTANCEOF => {
                        let index = u2(code, pc + 1);
                        // Like HotSpot, a null does not resolve the class:
                        // `(Void) null` loads no Void.
                        if r.s[r.sp - 1] == 0 {
                            if opcode == op::INSTANCEOF {
                                r.s[r.sp - 1] = 0;
                            }
                            pc += 3;
                            continue;
                        }
                        let t = check!(self.resolve_type(cls, index));
                        let v = r.pop() as Ref;
                        let ok = v != 0 && {
                            let s = self.heap.get::<u32>(v, object::CLASS);
                            self.is_subtype(s as ClassId, t)
                        };
                        if opcode == op::INSTANCEOF {
                            r.push_i(i32::from(ok));
                        } else if v == 0 || ok {
                            r.push(u64::from(v));
                        } else {
                            let s = self.heap.get::<u32>(v, object::CLASS);
                            fail!(self.class_cast(s as ClassId, t));
                        }
                        pc += 3;
                    }

                    // Arrays.
                    op::NEWARRAY => {
                        let Some(kind) = Kind::from_atype(code[pc + 1]) else {
                            let e = format!("newarray type {}", code[pc + 1]);
                            fail!(Abort::exception("java.lang.VerifyError", e))
                        };
                        let name = format!("[{}", kind.letter());
                        let class =
                            check!(self.array_class(Loader::Boot, &name));
                        gc!(array_bytes(r.s[r.sp - 1], kind));
                        let len = r.pop_i();
                        let a = check!(self.new_array(class, len));
                        r.push(u64::from(a));
                        pc += 2;
                    }
                    // JVMS 5.3.3: the array class, by the name of its
                    // component, with this class's loader.
                    op::ANEWARRAY => {
                        let index = u2(code, pc + 1);
                        let c = cls.pool().class_name(index).unwrap_or("");
                        let name = if c.starts_with('[') {
                            format!("[{c}")
                        } else {
                            format!("[L{c};")
                        };
                        let class = check!(self.array_class(cls.loader, &name));
                        gc!(array_bytes(r.s[r.sp - 1], Kind::Ref));
                        let len = r.pop_i();
                        let a = check!(self.new_array(class, len));
                        r.push(u64::from(a));
                        pc += 3;
                    }
                    op::MULTIANEWARRAY => {
                        let index = u2(code, pc + 1);
                        let dims = usize::from(code[pc + 3]);
                        let id = match cls.cache[usize::from(index)].get() {
                            Some(Entry::Class(id)) => *id,
                            _ => check!(self.resolve_class(cls, index)),
                        };
                        gc!(0);
                        let mut counts = vec![0; dims];
                        for c in counts.iter_mut().rev() {
                            *c = r.pop_i();
                        }
                        let a = check!(self.multi_array(id, &counts));
                        r.push(u64::from(a));
                        pc += 4;
                    }
                    op::ARRAYLENGTH => {
                        let a = r.pop() as Ref;
                        if a == 0 {
                            fail!(null_pointer(cls, m, pc));
                        }
                        let n = self.heap.get::<i32>(a, object::LENGTH);
                        r.push_i(n);
                        pc += 1;
                    }
                    op::IALOAD..=op::SALOAD => {
                        let i = r.pop_i();
                        let a = r.pop() as Ref;
                        if a == 0 {
                            fail!(null_pointer(cls, m, pc));
                        }
                        let kind = self.element_kind(a, opcode, true);
                        let off = check!(self.element(a, i, kind));
                        let v = object::load(&self.heap, a, off, kind);
                        if kind.slots() == 2 {
                            r.push2(v);
                        } else {
                            r.push(v);
                        }
                        pc += 1;
                    }
                    op::IASTORE..=op::SASTORE => {
                        let v = match opcode {
                            op::LASTORE | op::DASTORE => r.pop2(),
                            _ => r.pop(),
                        };
                        let i = r.pop_i();
                        let a = r.pop() as Ref;
                        if a == 0 {
                            fail!(null_pointer(cls, m, pc));
                        }
                        let kind = self.element_kind(a, opcode, false);
                        let off = check!(self.element(a, i, kind));
                        if opcode == op::AASTORE {
                            check!(self.store_check(a, v as Ref));
                        }
                        object::store(&self.heap, a, off, kind, v);
                        pc += 1;
                    }

                    op::WIDE => {
                        let n = usize::from(u2(code, pc + 2));
                        match code[pc + 1] {
                            op::ILOAD | op::FLOAD | op::ALOAD => {
                                r.push(r.local(n))
                            }
                            op::LLOAD | op::DLOAD => r.push2(r.local(n)),
                            op::ISTORE | op::FSTORE | op::ASTORE => {
                                let v = r.pop();
                                r.set_local(n, v);
                            }
                            op::LSTORE | op::DSTORE => {
                                let v = r.pop2();
                                r.set_local(n, v);
                            }
                            op::IINC => {
                                let c = i32::from(u2(code, pc + 4) as i16);
                                let v = (r.local(n) as i32).wrapping_add(c);
                                r.set_local(n, u64::from(v as u32));
                                pc += 2;
                            }
                            _ => fail!(Abort::unsupported("wide ret", 9)),
                        }
                        pc += 4;
                    }

                    _ => {
                        let name =
                            mnemonic(opcode).unwrap_or("an unknown opcode");
                        // jsr and ret, the only ones left: not allowed in
                        // class files since version 51 (JVMS 4.9.1); chapter
                        // 9's verifier refuses them.
                        fail!(Abort::unsupported(name, 9))
                    }
                }
            }
        }
    }

    /// `new`: an instance of `id`, its fields zero, its header written.
    pub(crate) fn new_object(&mut self, id: ClassId) -> Result<Ref, Abort> {
        let c = &self.classes[id];
        if c.array.is_some() || c.access() & ABSTRACT_OR_INTERFACE != 0 {
            let e = "java.lang.InstantiationError";
            return Err(Abort::exception(e, c.name.replace('/', ".")));
        }
        let size = c.instance_size;
        let r = self.allocate(size)?;
        self.heap.put::<u32>(r, object::CLASS, id as u32);
        Ok(r)
    }

    /// An array of class `class` with `len` elements, all zero.
    pub(crate) fn new_array(
        &mut self,
        class: ClassId,
        len: i32,
    ) -> Result<Ref, Abort> {
        if len < 0 {
            let e = "java.lang.NegativeArraySizeException";
            return Err(Abort::exception(e, len.to_string()));
        }
        let elem = self.classes[class].array.expect("an array class").elem;
        let bytes = object::array_base(elem) + len as usize * elem.size();
        let r = self.allocate(bytes)?;
        self.heap.put::<u32>(r, object::CLASS, class as u32);
        self.heap.put::<i32>(r, object::LENGTH, len);
        Ok(r)
    }

    /// multianewarray: an array of arrays, `counts[0]` by `counts[1]` by
    /// ...; any negative count throws before anything is allocated.
    fn multi_array(
        &mut self,
        class: ClassId,
        counts: &[i32],
    ) -> Result<Ref, Abort> {
        if let Some(n) = counts.iter().find(|&&n| n < 0) {
            let e = "java.lang.NegativeArraySizeException";
            return Err(Abort::exception(e, n.to_string()));
        }
        let a = self.new_array(class, counts[0])?;
        if counts.len() > 1 {
            let inner = self.classes[class].array.and_then(|a| a.component);
            let inner = inner.expect("an array of arrays");
            let base = object::array_base(Kind::Ref);
            for i in 0..counts[0] as usize {
                let sub = self.multi_array(inner, &counts[1..])?;
                self.heap.put_ref(a, base + 4 * i, sub);
            }
        }
        Ok(a)
    }

    /// The element kind an array load or store moves. baload and bastore
    /// serve byte and boolean arrays both, so they ask the array.
    fn element_kind(&self, a: Ref, opcode: u8, load: bool) -> Kind {
        let i = if load {
            opcode - op::IALOAD
        } else {
            opcode - op::IASTORE
        };
        let kind = [
            Kind::Int,
            Kind::Long,
            Kind::Float,
            Kind::Double,
            Kind::Ref,
            Kind::Byte,
            Kind::Char,
            Kind::Short,
        ][usize::from(i)];
        if kind == Kind::Byte {
            let class = self.heap.get::<u32>(a, object::CLASS) as usize;
            return self.classes[class].array.map_or(kind, |a| a.elem);
        }
        kind
    }

    /// The offset of element `i` of array `a`, after the bounds check.
    fn element(&self, a: Ref, i: i32, kind: Kind) -> Result<usize, Abort> {
        let len = self.heap.get::<i32>(a, object::LENGTH);
        if i < 0 || i >= len {
            let e = "java.lang.ArrayIndexOutOfBoundsException";
            let msg = format!("Index {i} out of bounds for length {len}");
            return Err(Abort::exception(e, msg));
        }
        Ok(object::array_base(kind) + i as usize * kind.size())
    }

    /// JVMS 6.5 aastore: the value must fit the array's component type.
    fn store_check(&self, a: Ref, v: Ref) -> Result<(), Abort> {
        if v == 0 {
            return Ok(());
        }
        let array = self.heap.get::<u32>(a, object::CLASS) as usize;
        let to = self.classes[array].array.and_then(|a| a.component);
        let to = to.expect("aastore stores into an array of references");
        let from = self.heap.get::<u32>(v, object::CLASS) as usize;
        if self.is_subtype(from, to) {
            return Ok(());
        }
        let e = "java.lang.ArrayStoreException";
        Err(Abort::exception(
            e,
            self.classes[from].name.replace('/', "."),
        ))
    }

    /// Links what the instruction at the top frame's pc needs: its call
    /// site (invokedynamic), its invoker (invokevirtual of a signature
    /// polymorphic method), or its constant (ldc). The result is cached
    /// where the instruction looks for it, and it runs again.
    fn link_here(&mut self, t: &mut Thread) -> Result<(), Abort> {
        let f = t.frames.last().expect("a frame");
        let (m, cls, pc) = (f.method, f.class, f.pc);
        // JVMS 5.4.3: once linking failed, every later attempt fails with
        // the same error; HotSpot keeps its class, message and cause
        // (SystemDictionary::add_resolution_error) and throws a new one.
        let key = match m.code[pc] {
            op::INVOKEDYNAMIC => (std::ptr::from_ref::<Method>(m) as usize, pc),
            op::LDC => (cls.id, usize::from(m.code[pc + 1])),
            _ => (cls.id, usize::from(u2(&m.code, pc + 1))),
        };
        let known = self.resolution_errors.lock().unwrap().get(&key).cloned();
        if let Some(e) = known {
            return Err(self.resolution_error(t, &e));
        }
        let r = self.link_instruction(t, &m, &cls, pc);
        if let Err(Abort {
            kind: crate::abort::Kind::Thrown(ex),
            ..
        }) = &r
            && let Some(e) = self.linkage_error(*ex)
        {
            self.resolution_errors.lock().unwrap().insert(key, e);
        }
        r
    }

    fn link_instruction(
        &mut self,
        t: &mut Thread,
        m: &MethodRef,
        cls: &ClassRef,
        pc: usize,
    ) -> Result<(), Abort> {
        let code = &m.code;
        let (m, cls) = (*m, *cls);
        match code[pc] {
            op::INVOKEDYNAMIC => {
                let l = self.link_call_site(t, &cls, u2(code, pc + 1))?;
                // JVMS 5.4.3.6: if threads race to link one call site,
                // the first result is the one every thread uses.
                let key = (std::ptr::from_ref::<Method>(m) as usize, pc);
                self.call_sites.write().unwrap().entry(key).or_insert(l);
            }
            op::INVOKEVIRTUAL => {
                let index = u2(code, pc + 1);
                let l = self.link_handle_call(t, &cls, index)?;
                let _ = cls.cache[usize::from(index)].set(Entry::Linked(l));
            }
            op::LDC => {
                self.resolve_constant(t, &cls, u16::from(code[pc + 1]))?;
            }
            _ => {
                self.resolve_constant(t, &cls, u2(code, pc + 1))?;
            }
        }
        Ok(())
    }

    /// Whether the Methodref at `index` names a signature polymorphic
    /// method that the JDK links (invokeExact, invoke, VarHandle's), as
    /// opposed to an intrinsic or an ordinary method.
    fn is_generic_invoker(
        &mut self,
        cls: &Class,
        index: u16,
    ) -> Result<bool, Abort> {
        let Some((class, name, _)) = cls.member_ref(index) else {
            return Ok(false);
        };
        if class != crate::invoke::MH && class != crate::invoke::VH {
            return Ok(false);
        }
        if crate::class::Intrinsic::of(name).is_some() {
            return Ok(false);
        }
        let name = name.to_string();
        let id = self.load_from(cls, class)?;
        Ok(self.is_signature_polymorphic(id, &name))
    }

    /// Runs native method `m`. JVMS 5.6: a native method with no
    /// implementation to bind to throws UnsatisfiedLinkError when it is
    /// called. For java.base's natives that would be cortado's fault, not
    /// the program's: cortado stops and names the chapter.
    pub(crate) fn call_native(
        &mut self,
        m: &Method,
        t: &mut Thread,
        args: &[u64],
    ) -> Result<u64, Abort> {
        let Some(f) = m.native else {
            // Chapter 12: a C function in a library the class's loader
            // loaded (JNI). java.base's natives are Rust, unless -Xjni:jdk
            // lets the JDK's own libraries in.
            if m.loader != Loader::Boot || self.jdk_libraries {
                let addr = self.jni_bind(t, m)?;
                if addr != 0 {
                    return self.call_jni(t, m, addr, args);
                }
            }
            if m.loader == Loader::Boot {
                let e = format!("the native method {}", m.java_name());
                let ch = crate::natives::chapter_of(&m.class_name, &m.name);
                return Err(Abort::unsupported(e, ch));
            }
            let e = "java.lang.UnsatisfiedLinkError";
            return Err(Abort::exception(e, format!("'{}'", m.java_name())));
        };
        if !m.native_used.replace(true) {
            let n = 1 + self
                .natives_called
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if self.trace.natives {
                let c = m.class_name.replace('/', ".");
                eprintln!(
                    "[natives] {} {c}.{}{} (Rust)",
                    n, m.name, m.descriptor
                );
            }
        }
        f(self, t, args)
    }

    /// An exception out of a native method: HotSpot's stack trace shows
    /// the native as a frame of its own ("Native Method"), so cortado
    /// gives it one, long enough for the trace to record it; unwinding
    /// pops it, since it has no handlers.
    pub(crate) fn throw_from_native(
        &mut self,
        t: &mut Thread,
        m: &MethodRef,
        e: Abort,
        base: usize,
    ) -> Result<(), Abort> {
        if matches!(e.kind, crate::abort::Kind::Exception(..)) {
            let sp = t.frames.last().map_or(0, |f| f.sp);
            let class = self.classes[m.class];
            t.frames.push(Frame {
                pc: 0,
                lp: sp,
                sp,
                method: m,
                class,
                monitor: 0,
            });
        }
        let n = t.frames.len();
        let r = self.throw(t, e, base);
        // An exception cortado cannot make stops it: no native frame in
        // the trace of that stop.
        if let Err(Abort {
            kind: crate::abort::Kind::Exception(..),
            ..
        }) = &r
            && t.frames.len() == n
        {
            t.frames.pop();
        }
        r
    }

    /// checkcast's ClassCastException, with HotSpot's message
    /// (SharedRuntime::generate_class_cast_message).
    fn class_cast(&self, s: ClassId, t: ClassId) -> Abort {
        let (sc, tc) = (&self.classes[s], &self.classes[t]);
        let msg = format!(
            "class {} cannot be cast to class {} ({})",
            sc.name.replace('/', "."),
            tc.name.replace('/', "."),
            self.in_modules(sc, tc)
        );
        Abort::exception("java.lang.ClassCastException", msg)
    }
}

const ABSTRACT_OR_INTERFACE: u16 = 0x0400 | 0x0200;

/// The bytes newarray or anewarray will ask for, `len` the count on the
/// operand stack (a negative one throws, and asks for nothing).
fn array_bytes(len: u64, kind: Kind) -> usize {
    let n = (len as i32).max(0) as usize;
    object::array_base(kind) + n * kind.size()
}

/// An abort that stops cortado, with the frames it stopped in (at most
/// 1024, HotSpot's MaxJavaStackTraceDepth).
pub(crate) fn with_stack(mut e: Abort, t: &Thread) -> Abort {
    if !e.stack.is_empty() {
        return e;
    }
    e.depth = t.frames.len();
    e.stack = t
        .frames
        .iter()
        .rev()
        .take(1024)
        .map(|f| {
            let m = &f.method;
            let class = m.class_name.replace('/', ".");
            format!("{class}.{}(pc {})", m.name, f.pc)
        })
        .collect();
    e
}

/// The length of the invoke instruction `opcode`: invokeinterface has
/// two more bytes (JVMS 6.5: a count and a zero).
#[inline(always)]
fn invoke_len(opcode: u8) -> usize {
    match opcode {
        op::INVOKEINTERFACE | op::INVOKEDYNAMIC => 5,
        _ => 3,
    }
}

/// JVMS 6.5 invokeinterface: the class of `this` must implement the
/// interface. HotSpot's message.
fn not_implemented(c: &Class, iface: &Class) -> Abort {
    let msg = format!(
        "Class {} does not implement the requested interface {}",
        c.name.replace('/', "."),
        iface.name.replace('/', ".")
    );
    Abort::exception("java.lang.IncompatibleClassChangeError", msg)
}

/// The NullPointerException the instruction at `pc` throws. It has no
/// message of its own: JEP 358's is computed from the bytecode the first
/// time getMessage() asks (exception.rs, npe.rs), as HotSpot does.
fn null_pointer(_cls: &Class, _m: &Method, _pc: usize) -> Abort {
    Abort::exception("java.lang.NullPointerException", "")
}
