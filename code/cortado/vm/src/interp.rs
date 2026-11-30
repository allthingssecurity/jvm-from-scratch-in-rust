//! The interpreter: frames, the operand stack and the dispatch loop.
//!
//! A thread's stack is one array of 64-bit slots. A frame is a window on
//! it: the method's locals, then its operand stack (JVMS 2.6). A call
//! does not copy its arguments: the caller has pushed them on its operand
//! stack, and those slots become the first locals of the callee.
use crate::abort::Abort;
use crate::arith;
use crate::class::{Class, ClassId, Entry, FieldRef, Method};
use crate::heap::Ref;
use crate::object::{self, Kind};
use crate::op;
use crate::runtime::{Vm, out_of_memory};
use classfile::Constant;
use classfile::bytecode::mnemonic;
use std::rc::Rc;

/// Slots in a thread's stack: 2^20 slots, 8 MB.
pub const STACK_SLOTS: usize = 1 << 20;

/// One activation of a method.
pub(crate) struct Frame {
    pub method: Rc<Method>,
    pub class: Rc<Class>,
    /// The instruction this frame is at: 0 when it starts, the invoke
    /// while it waits for a callee.
    pub pc: usize,
    /// Where its locals start in the thread's stack.
    pub lp: usize,
    /// The first free slot of its operand stack.
    pub sp: usize,
    /// A `<clinit>` the VM pushed in front of the instruction that needed
    /// its class initialized; when it returns, that instruction runs again.
    pub initializer: bool,
}

/// A Java thread: its slots and the frames over them, innermost last.
pub(crate) struct Thread {
    pub stack: Vec<u64>,
    pub frames: Vec<Frame>,
}

impl Thread {
    pub fn new(slots: usize) -> Thread {
        Thread {
            stack: vec![0; slots],
            frames: Vec::new(),
        }
    }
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
        self.run(t).map_err(|mut e| {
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
        })
    }

    fn run(&mut self, t: &mut Thread) -> Result<u64, Abort> {
        'frames: loop {
            let f = t.frames.last().expect("a frame to run");
            let m = f.method.clone();
            let cls = f.class.clone();
            let code: &[u8] = &m.code;
            let mut pc = f.pc;
            let mut r = Regs {
                s: &mut t.stack,
                sp: f.sp,
                lp: f.lp,
            };
            // On an abort, record where this frame was, for the stack.
            macro_rules! check {
                ($e:expr) => {
                    match $e {
                        Ok(v) => v,
                        Err(e) => {
                            t.frames.last_mut().expect("frame").pc = pc;
                            return Err(e);
                        }
                    }
                };
            }
            macro_rules! fail {
                ($e:expr) => {{
                    t.frames.last_mut().expect("frame").pc = pc;
                    return Err($e);
                }};
            }
            // Return `v` (`n` slots) to the caller: it goes where the
            // caller's arguments were, the callee's first local.
            macro_rules! ret {
                ($v:expr, $n:expr) => {{
                    let v = $v;
                    let done = t.frames.pop().expect("frame");
                    let Some(caller) = t.frames.last_mut() else {
                        return Ok(v);
                    };
                    if done.initializer {
                        continue 'frames;
                    }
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
                    let callee: Rc<Method> = $callee;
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
                        let v =
                            check!(self.call_native(&callee, &r.s[base..r.sp]));
                        r.sp = base;
                        match callee.ret_slots {
                            0 => {}
                            1 => r.push(v),
                            _ => r.push2(v),
                        }
                        pc += $len;
                        continue;
                    }
                    let top = base + callee.max_locals + callee.max_stack;
                    if top > r.s.len() {
                        let e = "java.lang.StackOverflowError";
                        fail!(Abort::exception(e, ""));
                    }
                    t.frames.last_mut().expect("frame").pc = pc;
                    let class = self.classes[callee.class].clone();
                    t.frames.push(Frame {
                        pc: 0,
                        lp: base,
                        sp: base + callee.max_locals,
                        method: callee,
                        class,
                        initializer: false,
                    });
                    continue 'frames;
                }};
            }
            // JVMS 5.5: before new, getstatic, putstatic or invokestatic
            // uses class `id`, initialize it. If that pushes <clinit>
            // frames, run them first; the instruction runs again after.
            macro_rules! init {
                ($id:expr) => {
                    if !self.classes[$id].initialized.get() {
                        let f = t.frames.last_mut().expect("frame");
                        f.pc = pc;
                        f.sp = r.sp;
                        if check!(self.initialize(&mut t.frames, $id, r.sp)) {
                            continue 'frames;
                        }
                    }
                };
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
                            Some(Constant::String { .. }) => {
                                fail!(Abort::unsupported("ldc of a String", 10))
                            }
                            Some(Constant::Class { .. }) => {
                                fail!(Abort::unsupported("ldc of a Class", 10))
                            }
                            _ => fail!(Abort::unsupported(
                                "ldc of a method handle or dynamic constant",
                                11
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
                    op::IFEQ => pc = branch(code, pc, r.pop_i() == 0),
                    op::IFNE => pc = branch(code, pc, r.pop_i() != 0),
                    op::IFLT => pc = branch(code, pc, r.pop_i() < 0),
                    op::IFGE => pc = branch(code, pc, r.pop_i() >= 0),
                    op::IFGT => pc = branch(code, pc, r.pop_i() > 0),
                    op::IFLE => pc = branch(code, pc, r.pop_i() <= 0),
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
                        pc = branch(code, pc, taken);
                    }
                    op::IF_ACMPEQ | op::IF_ACMPNE => {
                        let (b, a) = (r.pop(), r.pop());
                        pc = branch(
                            code,
                            pc,
                            (a == b) == (opcode == op::IF_ACMPEQ),
                        );
                    }
                    op::IFNULL => pc = branch(code, pc, r.pop() == 0),
                    op::IFNONNULL => pc = branch(code, pc, r.pop() != 0),
                    op::GOTO => pc = branch(code, pc, true),
                    op::GOTO_W => {
                        let off = i4(code, pc + 1) as isize;
                        pc = pc.wrapping_add_signed(off);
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
                        pc = pc.wrapping_add_signed(off as isize);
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
                        pc = pc.wrapping_add_signed(off as isize);
                    }

                    op::IRETURN | op::FRETURN | op::ARETURN => ret!(r.pop(), 1),
                    op::LRETURN | op::DRETURN => ret!(r.pop2(), 2),
                    op::RETURN => ret!(0, 0),

                    op::INVOKESTATIC => {
                        let index = u2(code, pc + 1);
                        let slot = &cls.cache[usize::from(index)];
                        let callee = match slot.get() {
                            Some(Entry::Method(m)) => m.clone(),
                            // Cached only once its class is initialized.
                            _ => {
                                let m =
                                    check!(self.resolve_static(&cls, index));
                                init!(m.class);
                                let _ = slot.set(Entry::Method(m.clone()));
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
                            check!(self.resolve_virtual(&cls, index, opcode));
                        }
                        let entry = slot.get().expect("resolved");
                        let (Entry::Method(mr)
                        | Entry::Virtual(mr, _)
                        | Entry::Interface(mr, ..)) = entry
                        else {
                            unreachable!("an invoke resolves to a method")
                        };
                        let this = r.s[r.sp - mr.arg_slots] as Ref;
                        if this == 0 {
                            fail!(npe(&invoke_message(&cls, index)));
                        }
                        let rc = self.heap.get::<u32>(this, object::CLASS);
                        let rc = &self.classes[rc as ClassId];
                        let callee = match entry {
                            Entry::Virtual(_, i) => &rc.vtable[*i],
                            // JVMS 6.5: the class of `this` must implement
                            // the interface the instruction names; the
                            // method is in its own interface's itable part.
                            Entry::Interface(_, named, at) => {
                                let ok = *named == mr.class
                                    || rc.all_interfaces.contains(named);
                                let mut parts = rc.itable.iter();
                                let part =
                                    parts.find(|p| p.interface == mr.class);
                                match (part, at) {
                                    (Some(p), Some(i)) if ok => &p.methods[*i],
                                    (Some(_), None) if ok => mr,
                                    _ => fail!(not_implemented(
                                        rc,
                                        &self.classes[*named]
                                    )),
                                }
                            }
                            _ => mr,
                        };
                        if let Some(e) = self.not_callable(callee, mr, rc.id) {
                            fail!(e);
                        }
                        let callee = callee.clone();
                        let len = invoke_len(opcode);
                        invoke!(callee, len)
                    }
                    // JVMS 6.5 invokespecial: constructors, private
                    // methods, super.m() and I.super.m().
                    op::INVOKESPECIAL => {
                        let index = u2(code, pc + 1);
                        let callee = match cls.cache[usize::from(index)].get() {
                            Some(e) => e.clone(),
                            None => check!(self.resolve_special(&cls, index)),
                        };
                        let Entry::Method(callee) = callee else {
                            // Object.<init>: pop `this`, nothing to do.
                            if r.pop() == 0 {
                                fail!(npe("Cannot invoke \"Object.<init>()\""));
                            }
                            pc += 3;
                            continue;
                        };
                        let this = r.s[r.sp - callee.arg_slots] as Ref;
                        if this == 0 {
                            fail!(npe(&invoke_message(&cls, index)));
                        }
                        let rc = self.heap.get::<u32>(this, object::CLASS);
                        let e =
                            self.not_callable(&callee, &callee, rc as usize);
                        if let Some(e) = e {
                            fail!(e);
                        }
                        invoke!(callee, 3)
                    }

                    // Objects.
                    op::NEW => {
                        let index = u2(code, pc + 1);
                        let id = match cls.cache[usize::from(index)].get() {
                            Some(Entry::Class(id)) => *id,
                            _ => check!(self.resolve_class(&cls, index)),
                        };
                        init!(id);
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
                                    self.resolve_field(&cls, index, is_static)
                                );
                                if is_static {
                                    init!(f.class);
                                }
                                let _ = cls.cache[usize::from(index)]
                                    .set(Entry::Field(f));
                                f
                            }
                        };
                        let base = if is_static {
                            self.classes[f.class].statics
                        } else {
                            r.pop() as Ref
                        };
                        if base == 0 {
                            fail!(npe(&field_message("read", &cls, index)));
                        }
                        let v =
                            object::load(&self.heap, base, f.offset, f.kind);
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
                                    self.resolve_field(&cls, index, is_static)
                                );
                                if is_static {
                                    init!(f.class);
                                }
                                let _ = cls.cache[usize::from(index)]
                                    .set(Entry::Field(f));
                                f
                            }
                        };
                        let v = if f.kind.slots() == 2 {
                            r.pop2()
                        } else {
                            r.pop()
                        };
                        let base = if is_static {
                            self.classes[f.class].statics
                        } else {
                            r.pop() as Ref
                        };
                        if base == 0 {
                            fail!(npe(&field_message("assign", &cls, index)));
                        }
                        object::store(
                            &mut self.heap,
                            base,
                            f.offset,
                            f.kind,
                            v,
                        );
                        pc += 3;
                    }

                    // JVMS 6.5 checkcast and instanceof: null passes the
                    // first and fails the second.
                    op::CHECKCAST | op::INSTANCEOF => {
                        let index = u2(code, pc + 1);
                        let t = check!(self.resolve_type(&cls, index));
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
                            let s = &self.classes[s as ClassId].name;
                            let t = cls.pool().class_name(index).unwrap_or("");
                            fail!(Abort::exception(
                                "java.lang.ClassCastException",
                                format!(
                                    "class {} cannot be cast to class {}",
                                    s.replace('/', "."),
                                    t.replace('/', ".")
                                )
                            ));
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
                        let class = check!(self.array_class(&name));
                        let len = r.pop_i();
                        let a = check!(self.new_array(class, len));
                        r.push(u64::from(a));
                        pc += 2;
                    }
                    // The component may be java.lang.Object, which cortado
                    // cannot load yet: go by name, not by resolved class.
                    op::ANEWARRAY => {
                        let index = u2(code, pc + 1);
                        let c = cls.pool().class_name(index).unwrap_or("");
                        let name = if c.starts_with('[') {
                            format!("[{c}")
                        } else {
                            format!("[L{c};")
                        };
                        let class = check!(self.array_class(&name));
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
                            _ => check!(self.resolve_class(&cls, index)),
                        };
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
                            fail!(npe("Cannot read the array length"));
                        }
                        let n = self.heap.get::<i32>(a, object::LENGTH);
                        r.push_i(n);
                        pc += 1;
                    }
                    op::IALOAD..=op::SALOAD => {
                        let i = r.pop_i();
                        let a = r.pop() as Ref;
                        let kind = check!(self.element_kind(a, opcode, true));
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
                        let kind = check!(self.element_kind(a, opcode, false));
                        let off = check!(self.element(a, i, kind));
                        if opcode == op::AASTORE {
                            check!(self.store_check(a, v as Ref));
                        }
                        object::store(&mut self.heap, a, off, kind, v);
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
                        fail!(Abort::unsupported(name, chapter_of(opcode)))
                    }
                }
            }
        }
    }

    /// JVMS 5.5, simplified: the class, and the superclasses and
    /// superinterfaces it brings in (step 7), that are not initialized
    /// yet are marked initialized, their ConstantValue statics set (step
    /// 6), and their `<clinit>` methods pushed as frames, the first to run
    /// on top. Marking first means an initializer that uses its own class
    /// goes ahead, as step 3 says for the thread that is initializing it.
    /// Chapter 8 implements the whole procedure: the lock, the erroneous
    /// state, other threads.
    pub(crate) fn initialize(
        &mut self,
        frames: &mut Vec<Frame>,
        id: ClassId,
        sp: usize,
    ) -> Result<bool, Abort> {
        let mut order = Vec::new();
        self.init_order(id, &mut order);
        for &k in &order {
            self.classes[k].initialized.set(true);
        }
        let mut lp = sp;
        let mut count = 0;
        for &k in order.iter().rev() {
            let class = self.classes[k].clone();
            self.set_constants(&class)?;
            let Some(m) = class.method("<clinit>", "()V").cloned() else {
                continue;
            };
            let top = lp + m.max_locals + m.max_stack;
            if top > STACK_SLOTS {
                let e = "java.lang.StackOverflowError";
                return Err(Abort::exception(e, ""));
            }
            frames.push(Frame {
                pc: 0,
                lp,
                sp: lp + m.max_locals,
                method: m,
                class,
                initializer: true,
            });
            lp = top;
            count += 1;
        }
        if self.trace.call {
            // In the order they will run.
            for f in frames.iter().rev().take(count) {
                eprintln!("[call] {} (initializer)", f.method.full_name());
            }
        }
        Ok(count > 0)
    }

    /// JVMS 5.5 step 7: the order initializers run in: the superclass's
    /// (and what it brings in), then the superinterfaces that declare a
    /// non-abstract, non-static method, each after its own such
    /// superinterfaces, then the class's own. Initializing an interface
    /// brings in nothing.
    fn init_order(&self, id: ClassId, order: &mut Vec<ClassId>) {
        let c = &self.classes[id];
        if c.initialized.get() || order.contains(&id) {
            return;
        }
        if !c.is_interface() {
            if let Some(s) = c.super_class {
                self.init_order(s, order);
            }
            for &i in &c.interfaces {
                self.with_defaults(i, order);
            }
        }
        order.push(id);
    }

    fn with_defaults(&self, i: ClassId, order: &mut Vec<ClassId>) {
        let c = &self.classes[i];
        for &j in &c.interfaces {
            self.with_defaults(j, order);
        }
        let defaults =
            c.methods.iter().any(|m| !m.is_abstract() && !m.is_static());
        if defaults && !c.initialized.get() && !order.contains(&i) {
            order.push(i);
        }
    }

    /// JVMS 5.5 step 6: static final fields with a ConstantValue
    /// attribute get their values before the initializer runs.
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
            object::store(&mut self.heap, class.statics, f.offset, f.kind, v);
        }
        Ok(())
    }

    /// `new`: an instance of `id`, its fields zero, its header written.
    fn new_object(&mut self, id: ClassId) -> Result<Ref, Abort> {
        let c = &self.classes[id];
        if c.array.is_some() || c.access() & ABSTRACT_OR_INTERFACE != 0 {
            let e = "java.lang.InstantiationError";
            return Err(Abort::exception(e, c.name.replace('/', ".")));
        }
        let r = self.heap.alloc(c.instance_size).ok_or_else(out_of_memory)?;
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
        let r = self.heap.alloc(bytes).ok_or_else(out_of_memory)?;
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
                self.heap.put::<u32>(a, base + 4 * i, sub);
            }
        }
        Ok(a)
    }

    /// The element kind an array load or store moves. baload and bastore
    /// serve byte and boolean arrays both, so they ask the array.
    fn element_kind(
        &self,
        a: Ref,
        opcode: u8,
        load: bool,
    ) -> Result<Kind, Abort> {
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
        if a == 0 {
            let what = match kind {
                Kind::Ref => "object",
                Kind::Byte => "byte/boolean",
                k => type_name(k),
            };
            let verb = if load { "load from" } else { "store to" };
            return Err(npe(&format!("Cannot {verb} {what} array")));
        }
        if kind == Kind::Byte {
            let class = self.heap.get::<u32>(a, object::CLASS) as usize;
            return Ok(self.classes[class].array.map_or(kind, |a| a.elem));
        }
        Ok(kind)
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

    fn call_native(&mut self, m: &Method, args: &[u64]) -> Result<u64, Abort> {
        // JVMS 5.6: a native method with no implementation to bind to
        // throws UnsatisfiedLinkError when it is called.
        let f = m.native.ok_or_else(|| {
            let e = "java.lang.UnsatisfiedLinkError";
            Abort::exception(e, format!("'{}'", m.java_name()))
        })?;
        f(self, args)
    }
}

const ABSTRACT_OR_INTERFACE: u16 = 0x0400 | 0x0200;

/// The length of the invoke instruction `opcode`: invokeinterface has
/// two more bytes (JVMS 6.5: a count and a zero).
#[inline(always)]
fn invoke_len(opcode: u8) -> usize {
    if opcode == op::INVOKEINTERFACE { 5 } else { 3 }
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

/// `Cannot invoke "Animal.sound()"`: JEP 358's description of an invoke
/// on null, with HotSpot's way of naming the method (bytecodeUtils.cpp:
/// the class named in the constant pool, java.lang. dropped from Object
/// and String, the parameter types in Java syntax).
fn invoke_message(cls: &Class, index: u16) -> String {
    let (c, n, d) = cls.member_ref(index).unwrap_or(("?", "?", "()V"));
    let short = |s: String| match s.as_str() {
        "java.lang.Object" => "Object".to_string(),
        "java.lang.String" => "String".to_string(),
        _ => s,
    };
    let params: Vec<String> = classfile::descriptor::method(d)
        .map(|d| d.params.iter().map(|t| short(t.to_string())).collect())
        .unwrap_or_default();
    let c = short(c.replace('/', "."));
    format!("Cannot invoke \"{c}.{n}({})\"", params.join(", "))
}

/// A NullPointerException with the first half of the message JEP 358
/// gives it; chapter 7 adds the second ("because ... is null").
fn npe(msg: &str) -> Abort {
    Abort::exception("java.lang.NullPointerException", msg)
}

/// `Cannot read field "x"`, for getfield on null.
fn field_message(verb: &str, cls: &Class, index: u16) -> String {
    let name = cls.member_ref(index).map_or("?", |(_, n, _)| n);
    format!("Cannot {verb} field \"{name}\"")
}

/// Java's name for a primitive type, for messages.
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

/// The chapter that implements an instruction cortado leaves out.
fn chapter_of(opcode: u8) -> u32 {
    match opcode {
        op::ATHROW => 7,
        op::INVOKEDYNAMIC => 11,
        op::MONITORENTER | op::MONITOREXIT => 15,
        // jsr and ret: not allowed in class files since version 51
        // (JVMS 4.9.1); the verifier rejects them.
        _ => 9,
    }
}
