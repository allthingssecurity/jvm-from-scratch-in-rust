//! The interpreter: frames, the operand stack and the dispatch loop.
//!
//! A thread's stack is one array of 64-bit slots. A frame is a window on
//! it: the method's locals, then its operand stack (JVMS 2.6). A call
//! does not copy its arguments: the caller has pushed them on its operand
//! stack, and those slots become the first locals of the callee.
use crate::abort::Abort;
use crate::arith;
use crate::class::{Class, Entry, Method};
use crate::op;
use crate::runtime::Vm;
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
                ($e:expr) => {
                    check!(Err::<(), Abort>($e))
                };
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
                    r.s[done.lp] = v;
                    caller.sp = done.lp + $n;
                    caller.pc += 3; // past its invokestatic
                    continue 'frames;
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
                        match cls.file.pool.get(index) {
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
                        let callee = match cls.cache[usize::from(index)].get() {
                            Some(Entry::Method(m)) => m.clone(),
                            None => check!(self.resolve_static(&cls, index)),
                        };
                        if self.trace.call {
                            let indent = 2 * t.frames.len();
                            eprintln!(
                                "[call] {:indent$}{}",
                                "",
                                callee.full_name()
                            );
                        }
                        // The arguments are the top arg_slots slots.
                        let base = r.sp - callee.arg_slots;
                        if callee.is_native() {
                            let v = check!(
                                self.call_native(&callee, &r.s[base..r.sp])
                            );
                            r.sp = base;
                            match callee.ret_slots {
                                0 => {}
                                1 => r.push(v),
                                _ => r.push2(v),
                            }
                            pc += 3;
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
                        });
                        continue 'frames;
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

/// The chapter that implements an instruction chapter 4 leaves out.
fn chapter_of(opcode: u8) -> u32 {
    match opcode {
        op::IALOAD..=op::SALOAD | op::IASTORE..=op::SASTORE => 5,
        op::GETSTATIC..=op::PUTFIELD | op::NEW..=op::ARRAYLENGTH => 5,
        op::MULTIANEWARRAY => 5,
        op::INVOKEVIRTUAL | op::INVOKESPECIAL | op::INVOKEINTERFACE => 6,
        op::CHECKCAST | op::INSTANCEOF => 6,
        op::ATHROW => 7,
        op::INVOKEDYNAMIC => 11,
        op::MONITORENTER | op::MONITOREXIT => 15,
        // jsr and ret: not allowed in class files since version 51
        // (JVMS 4.9.1); the verifier rejects them.
        _ => 9,
    }
}
