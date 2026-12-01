//! The template compiler: each bytecode instruction becomes a fixed
//! sequence of machine instructions, chosen by its opcode and the stack
//! depth at its pc, with no optimization across instructions.
//!
//! Registers, for the whole method (all callee-saved in the System V
//! ABI, so a call to a helper leaves them alone):
//!
//! - rbx: the address of local 0 in the thread's slot array. Local n is
//!   at `[rbx + 8n]`, and stack slot d (from the bottom) at
//!   `[rbx + 8(max_locals + d)]`, the interpreter's layout exactly.
//! - r12: the `Ctx`.
//! - r13: the heap's base; an object's field is at `[r13 + ref + off]`.
//! - r14: the address of the safepoint flag (chapter 15), which every
//!   backward branch and every return tests.
//!
//! Every value lives in its slot between instructions; rax, rcx, rdx and
//! xmm0-1 hold it only inside one template. That is slower than keeping
//! the top of the stack in a register, as HotSpot's template interpreter
//! does, but it means that whenever control leaves the code (a helper
//! call, a bail-out) the frame is complete in memory: the collector, the
//! exception unwinder and the interpreter all see what they expect.
//!
//! Slots hold what the interpreter would write: an int, a float's bits
//! and a reference zero-extended to 64 bits, a long or double whole in
//! the first of its two slots. A 32-bit result is computed in a 32-bit
//! register, which clears the upper half, and stored as 64 bits.
use crate::asm::{
    Alu, Asm, Cond, Fp, Label, Mem, Reg, Shift, Sse, W, Xmm, mem, mem_index,
};
use crate::flow::{self, Step};
use crate::{BAIL, Const, Ctx, DONE, Env, Kind, op, rt};
use classfile::bytecode::{Instruction, Operand};
use std::collections::BTreeMap;
use std::mem::offset_of;

use Reg::*;
use W::{D, Q};

const LP: Reg = Rbx;
const CTX: Reg = R12;
const HEAP: Reg = R13;
const POLL: Reg = R14;
const X0: Xmm = Xmm(0);
const X1: Xmm = Xmm(1);

/// A method as the compiler sees it.
pub struct Method<'a> {
    pub code: &'a [u8],
    pub max_locals: usize,
    pub max_stack: usize,
}

/// The machine code for one method, and what went into it.
#[derive(Debug, Default)]
pub struct Compiled {
    pub code: Vec<u8>,
    /// Instructions compiled to a helper call.
    pub helpers: usize,
    /// Instructions left to the interpreter: reaching one bails out.
    pub left: BTreeMap<u8, usize>,
    /// Safepoint polls: one before each backward branch and each return.
    pub polls: usize,
}

/// The pc and depth of an instruction (a poll's place).
#[derive(Clone, Copy)]
struct Place {
    pc: usize,
    depth: usize,
}

/// Where the code leaves for the interpreter: a pc and the depth there,
/// and whether rax already holds the status (a helper's answer).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Exit {
    pc: usize,
    depth: usize,
    status_in_rax: bool,
}

struct Compiler<'a> {
    a: Asm,
    max_locals: usize,
    env: &'a mut dyn Env,
    /// A label for each branch target, by pc.
    labels: BTreeMap<usize, Label>,
    exits: BTreeMap<Exit, Label>,
    /// Out-of-line calls of the safepoint helper: where each starts, the
    /// pc and depth to report, and where the code goes on.
    polls: Vec<(Label, Place, Label)>,
    epilogue: Label,
    out: Compiled,
}

/// Compiles `m`, or says why it cannot.
pub fn compile(m: &Method, env: &mut dyn Env) -> Result<Compiled, String> {
    let flow = flow::analyze(m.code, m.max_stack, env)?;
    let mut a = Asm::new();
    let epilogue = a.new_label();
    let mut labels = BTreeMap::new();
    for (pc, _) in flow.targets.iter().enumerate().filter(|t| *t.1) {
        labels.insert(pc, a.new_label());
    }
    let mut c = Compiler {
        a,
        max_locals: m.max_locals,
        env,
        labels,
        exits: BTreeMap::new(),
        polls: Vec::new(),
        epilogue,
        out: Compiled::default(),
    };
    c.prologue();
    for s in &flow.steps {
        if let Some(&l) = c.labels.get(&s.ins.pc) {
            c.a.bind(l);
        }
        c.step(s);
    }
    c.exits_and_epilogue();
    let mut out = c.out;
    out.code = c.a.finish();
    Ok(out)
}

fn ctx(field: usize) -> Mem {
    mem(CTX, field as i32)
}

impl Compiler<'_> {
    /// Local `n`.
    fn local(&self, n: usize) -> Mem {
        mem(LP, 8 * n as i32)
    }

    /// Operand stack slot `d`, counted from the bottom.
    fn slot(&self, d: usize) -> Mem {
        mem(LP, 8 * (self.max_locals + d) as i32)
    }

    /// Saves the callee-saved registers the code uses (rbp too, so a
    /// debugger can walk the stack), then checks there is native stack
    /// left: compiled frames nest on the thread's own stack, the
    /// interpreter's do not. Five pushes and the return address keep rsp
    /// 16-byte aligned for the calls below (psABI 3.2.2).
    fn prologue(&mut self) {
        let a = &mut self.a;
        a.push(Rbp);
        a.mov_rr(Q, Rbp, Rsp);
        a.push(Rbx);
        a.push(R12);
        a.push(R13);
        a.push(R14);
        a.mov_rr(Q, CTX, Rdi);
        a.mov_rr(Q, LP, Rsi);
        a.load(Q, HEAP, ctx(offset_of!(Ctx, heap)));
        a.load(Q, POLL, ctx(offset_of!(Ctx, poll)));
        a.alu_rm(Alu::Cmp, Q, Rsp, ctx(offset_of!(Ctx, stack_limit)));
        let out = self.exit(0, 0, false);
        self.a.jcc(Cond::B, out);
    }

    /// The label of an exit to the interpreter at `pc`, depth `depth`.
    fn exit(&mut self, pc: usize, depth: usize, status_in_rax: bool) -> Label {
        let e = Exit {
            pc,
            depth,
            status_in_rax,
        };
        if let Some(&l) = self.exits.get(&e) {
            return l;
        }
        let l = self.a.new_label();
        self.exits.insert(e, l);
        l
    }

    /// A safepoint poll before the instruction `s`: if a collector has
    /// asked every thread to stop, call the VM's safepoint helper, which
    /// writes the frame's pc and depth back and waits. HotSpot's compiled
    /// code polls at the same places, loop back edges and returns. The
    /// frame is complete in memory, so the collector finds every
    /// reference in its slots and may move what they point to: the code
    /// reloads everything from the slots afterwards anyway.
    fn poll(&mut self, s: &Step) {
        let (stub, back) = (self.a.new_label(), self.a.new_label());
        self.a.cmp8_mi(mem(POLL, 0), 0);
        self.a.jcc(Cond::Ne, stub);
        self.a.bind(back);
        let at = Place {
            pc: s.ins.pc,
            depth: s.depth,
        };
        self.polls.push((stub, at, back));
        self.out.polls += 1;
    }

    /// Out of line, after the method's code: the polls' helper calls, and
    /// each exit, which stores where it stopped in the Ctx and returns its
    /// status.
    fn exits_and_epilogue(&mut self) {
        let f = self.env.safepoint();
        for (stub, at, back) in std::mem::take(&mut self.polls) {
            let a = &mut self.a;
            a.bind(stub);
            a.mov_rr(Q, Rdi, CTX);
            a.mov_ri(Q, Rsi, ((at.pc as i64) << 32) | at.depth as i64);
            a.mov_ri(Q, Rax, f as i64);
            a.call_r(Rax);
            a.test_rr(Q, Rax, Rax);
            let l = self.exit(at.pc, at.depth, true);
            self.a.jcc(Cond::Ne, l);
            self.a.jmp(back);
        }
        let exits: Vec<_> = self.exits.iter().map(|(e, l)| (*e, *l)).collect();
        for (e, l) in exits {
            let a = &mut self.a;
            a.bind(l);
            a.store_imm(D, ctx(offset_of!(Ctx, pc)), e.pc as i32);
            a.store_imm(D, ctx(offset_of!(Ctx, depth)), e.depth as i32);
            if !e.status_in_rax {
                a.mov_ri(D, Rax, BAIL as i64);
            }
            a.jmp(self.epilogue);
        }
        let a = &mut self.a;
        a.bind(self.epilogue);
        a.pop(R14);
        a.pop(R13);
        a.pop(R12);
        a.pop(Rbx);
        a.pop(Rbp);
        a.ret();
    }

    /// Jumps to the interpreter at this instruction if `c` holds.
    fn bail_if(&mut self, c: Cond, s: &Step) {
        let l = self.exit(s.ins.pc, s.depth, false);
        self.a.jcc(c, l);
    }

    fn bail(&mut self, s: &Step) {
        let l = self.exit(s.ins.pc, s.depth, false);
        self.a.jmp(l);
        *self.out.left.entry(s.ins.opcode).or_default() += 1;
    }

    /// Calls `f(ctx, arg)`; a status other than DONE leaves for the
    /// interpreter at this instruction.
    fn call_helper(&mut self, s: &Step, f: usize, arg: u64) {
        let a = &mut self.a;
        a.mov_rr(Q, Rdi, CTX);
        a.mov_ri(Q, Rsi, arg as i64);
        a.mov_ri(Q, Rax, f as i64);
        a.call_r(Rax);
        a.test_rr(Q, Rax, Rax);
        let l = self.exit(s.ins.pc, s.depth, true);
        self.a.jcc(Cond::Ne, l);
        self.out.helpers += 1;
    }

    /// The VM's helper for this instruction, or a bail-out if it has none.
    fn helper_or_bail(&mut self, s: &Step) {
        match self.env.helper(s.ins.pc, s.depth) {
            Some(h) => self.call_helper(s, h.f, h.arg),
            None => self.bail(s),
        }
    }

    /// Pushes int `v` at slot `d`, zero-extended.
    fn push_int(&mut self, d: usize, v: i32) {
        let m = self.slot(d);
        if v >= 0 {
            self.a.store_imm(Q, m, v);
        } else {
            self.a.mov_ri(D, Rax, i64::from(v));
            self.a.store(Q, m, Rax);
        }
    }

    /// Pushes 64-bit `v` at slot `d`.
    fn push_long(&mut self, d: usize, v: i64) {
        let m = self.slot(d);
        if i32::try_from(v).is_ok() {
            self.a.store_imm(Q, m, v as i32);
        } else {
            self.a.mov_ri(Q, Rax, v);
            self.a.store(Q, m, Rax);
        }
    }

    /// Copies slot `from` to slot `to` (both absolute memory operands).
    fn copy(&mut self, from: Mem, to: Mem) {
        self.a.load(Q, Rax, from);
        self.a.store(Q, to, Rax);
    }

    fn label(&self, pc: usize) -> Label {
        self.labels[&pc]
    }

    fn step(&mut self, s: &Step) {
        let i = &s.ins;
        let d = s.depth;
        let o = i.opcode;
        let returns = matches!(o, op::IRETURN..=op::RETURN);
        if returns || flow::targets(i).iter().any(|&t| t <= i.pc) {
            self.poll(s);
        }
        match o {
            op::NOP => {}
            op::ACONST_NULL => self.a.store_imm(Q, self.slot(d), 0),
            op::ICONST_M1..=op::ICONST_5 => {
                self.push_int(d, i32::from(o) - i32::from(op::ICONST_0))
            }
            op::LCONST_0 | op::LCONST_1 => {
                self.push_long(d, i64::from(o - op::LCONST_0))
            }
            op::FCONST_0..=op::FCONST_2 => {
                let v = f32::from(o - op::FCONST_0).to_bits();
                self.push_int(d, v as i32)
            }
            op::DCONST_0 | op::DCONST_1 => {
                let v = f64::from(o - op::DCONST_0).to_bits();
                self.push_long(d, v as i64)
            }
            op::BIPUSH | op::SIPUSH => {
                let Operand::Int(v) = i.operand else {
                    unreachable!()
                };
                self.push_int(d, v)
            }
            op::LDC | op::LDC_W | op::LDC2_W => self.ldc(s),
            op::ILOAD..=op::ALOAD => {
                let n = local_index(i);
                self.copy(self.local(n), self.slot(d))
            }
            op::ILOAD_0..=op::ALOAD_3 => {
                let n = usize::from((o - op::ILOAD_0) % 4);
                self.copy(self.local(n), self.slot(d))
            }
            op::ISTORE | op::FSTORE | op::ASTORE => {
                let n = local_index(i);
                self.copy(self.slot(d - 1), self.local(n))
            }
            op::LSTORE | op::DSTORE => {
                let n = local_index(i);
                self.copy(self.slot(d - 2), self.local(n))
            }
            op::ISTORE_0..=op::ASTORE_3 => {
                let n = usize::from((o - op::ISTORE_0) % 4);
                let kind = (o - op::ISTORE_0) / 4; // i l f d a
                let top = if kind == 1 || kind == 3 { d - 2 } else { d - 1 };
                self.copy(self.slot(top), self.local(n))
            }
            op::IINC => {
                let Operand::LocalConst(n, c) = i.operand else {
                    unreachable!()
                };
                let m = self.local(usize::from(n));
                self.a.load(D, Rax, m);
                self.a.alu_ri(Alu::Add, D, Rax, i32::from(c));
                self.a.store(Q, m, Rax);
            }
            op::POP | op::POP2 => {}
            op::DUP => self.shuffle(d, 1, &[0, 0]),
            op::DUP_X1 => self.shuffle(d, 2, &[1, 0, 1]),
            op::DUP_X2 => self.shuffle(d, 3, &[2, 0, 1, 2]),
            op::DUP2 => self.shuffle(d, 2, &[0, 1, 0, 1]),
            op::DUP2_X1 => self.shuffle(d, 3, &[1, 2, 0, 1, 2]),
            op::DUP2_X2 => self.shuffle(d, 4, &[2, 3, 0, 1, 2, 3]),
            op::SWAP => self.shuffle(d, 2, &[1, 0]),

            op::IADD => self.int_op(d, Alu::Add),
            op::ISUB => self.int_op(d, Alu::Sub),
            op::IAND => self.int_op(d, Alu::And),
            op::IOR => self.int_op(d, Alu::Or),
            op::IXOR => self.int_op(d, Alu::Xor),
            op::IMUL => {
                let (x, y) = (self.slot(d - 2), self.slot(d - 1));
                self.a.load(D, Rax, x);
                self.a.imul_rm(D, Rax, y);
                self.a.store(Q, x, Rax);
            }
            op::IDIV | op::IREM => self.div(s, D, o == op::IREM),
            op::INEG => {
                let x = self.slot(d - 1);
                self.a.load(D, Rax, x);
                self.a.neg(D, Rax);
                self.a.store(Q, x, Rax);
            }
            op::ISHL => self.shift(d, D, Shift::Shl),
            op::ISHR => self.shift(d, D, Shift::Sar),
            op::IUSHR => self.shift(d, D, Shift::Shr),
            op::LADD => self.long_op(d, Alu::Add),
            op::LSUB => self.long_op(d, Alu::Sub),
            op::LAND => self.long_op(d, Alu::And),
            op::LOR => self.long_op(d, Alu::Or),
            op::LXOR => self.long_op(d, Alu::Xor),
            op::LMUL => {
                let (x, y) = (self.slot(d - 4), self.slot(d - 2));
                self.a.load(Q, Rax, x);
                self.a.imul_rm(Q, Rax, y);
                self.a.store(Q, x, Rax);
            }
            op::LDIV | op::LREM => self.div(s, Q, o == op::LREM),
            op::LNEG => {
                let x = self.slot(d - 2);
                self.a.load(Q, Rax, x);
                self.a.neg(Q, Rax);
                self.a.store(Q, x, Rax);
            }
            op::LSHL => self.shift(d, Q, Shift::Shl),
            op::LSHR => self.shift(d, Q, Shift::Sar),
            op::LUSHR => self.shift(d, Q, Shift::Shr),
            op::LCMP => {
                let (x, y) = (self.slot(d - 4), self.slot(d - 2));
                self.a.load(Q, Rax, x);
                self.a.alu_rm(Alu::Cmp, Q, Rax, y);
                self.three_way(Cond::G, Cond::L);
                self.a.store(Q, x, Rax);
            }

            op::FADD => self.fp_op(d, Fp::S, Sse::Add),
            op::FSUB => self.fp_op(d, Fp::S, Sse::Sub),
            op::FMUL => self.fp_op(d, Fp::S, Sse::Mul),
            op::FDIV => self.fp_op(d, Fp::S, Sse::Div),
            op::DADD => self.fp_op(d, Fp::D, Sse::Add),
            op::DSUB => self.fp_op(d, Fp::D, Sse::Sub),
            op::DMUL => self.fp_op(d, Fp::D, Sse::Mul),
            op::DDIV => self.fp_op(d, Fp::D, Sse::Div),
            op::FREM => self.fp_rem(d, Fp::S),
            op::DREM => self.fp_rem(d, Fp::D),
            op::FNEG => {
                let x = self.slot(d - 1);
                self.a.load(D, Rax, x);
                self.a.alu_ri(Alu::Xor, D, Rax, i32::MIN);
                self.a.store(Q, x, Rax);
            }
            op::DNEG => {
                let x = self.slot(d - 2);
                self.a.load(Q, Rax, x);
                self.a.mov_ri(Q, Rcx, i64::MIN);
                self.a.alu_rr(Alu::Xor, Q, Rax, Rcx);
                self.a.store(Q, x, Rax);
            }
            op::FCMPL | op::FCMPG => self.fp_cmp(d, Fp::S, o == op::FCMPG),
            op::DCMPL | op::DCMPG => self.fp_cmp(d, Fp::D, o == op::DCMPG),

            op::I2L => {
                let x = self.slot(d - 1);
                self.a.load(D, Rax, x);
                self.a.sx32(Rax, Rax);
                self.a.store(Q, x, Rax);
            }
            op::L2I => {
                let x = self.slot(d - 2);
                self.a.load(D, Rax, x);
                self.a.store(Q, x, Rax);
            }
            op::I2B | op::I2C | op::I2S => {
                let x = self.slot(d - 1);
                self.a.load(D, Rax, x);
                match o {
                    op::I2B => self.a.sx8(Rax, Rax),
                    op::I2C => self.a.zx16(Rax, Rax),
                    _ => self.a.sx16(Rax, Rax),
                }
                self.a.store(Q, x, Rax);
            }
            op::I2F | op::I2D | op::L2F | op::L2D => {
                let (from, to) = match o {
                    op::I2F => (D, Fp::S),
                    op::I2D => (D, Fp::D),
                    op::L2F => (Q, Fp::S),
                    _ => (Q, Fp::D),
                };
                let x = self.slot(d - if from == Q { 2 } else { 1 });
                self.a.load(from, Rax, x);
                self.a.cvt_i2f(to, X0, from, Rax);
                self.store_fp(to, x);
            }
            op::F2D | op::D2F => {
                let (from, to) = if o == op::F2D {
                    (Fp::S, Fp::D)
                } else {
                    (Fp::D, Fp::S)
                };
                let x = self.slot(d - if from == Fp::D { 2 } else { 1 });
                self.a.fload(from, X0, x);
                self.a.cvt_ff(from, X0, X0);
                self.store_fp(to, x);
            }
            op::F2I | op::F2L | op::D2I | op::D2L => self.fp_to_int(d, o),

            op::IFEQ..=op::IFLE | op::IFNULL | op::IFNONNULL => {
                let c = match o {
                    op::IFEQ | op::IFNULL => Cond::E,
                    op::IFNE | op::IFNONNULL => Cond::Ne,
                    op::IFLT => Cond::L,
                    op::IFGE => Cond::Ge,
                    op::IFGT => Cond::G,
                    _ => Cond::Le,
                };
                self.a.alu_mi(Alu::Cmp, D, self.slot(d - 1), 0);
                let l = self.label(flow::targets(i)[0]);
                self.a.jcc(c, l);
            }
            op::IF_ICMPEQ..=op::IF_ACMPNE => {
                let c = match o {
                    op::IF_ICMPEQ | op::IF_ACMPEQ => Cond::E,
                    op::IF_ICMPNE | op::IF_ACMPNE => Cond::Ne,
                    op::IF_ICMPLT => Cond::L,
                    op::IF_ICMPGE => Cond::Ge,
                    op::IF_ICMPGT => Cond::G,
                    _ => Cond::Le,
                };
                self.a.load(D, Rax, self.slot(d - 2));
                self.a.alu_rm(Alu::Cmp, D, Rax, self.slot(d - 1));
                let l = self.label(flow::targets(i)[0]);
                self.a.jcc(c, l);
            }
            op::GOTO | op::GOTO_W => {
                let l = self.label(flow::targets(i)[0]);
                self.a.jmp(l);
            }
            op::TABLESWITCH | op::LOOKUPSWITCH => self.switch(s),
            op::IRETURN | op::FRETURN | op::ARETURN => {
                self.copy(self.slot(d - 1), self.local(0));
                self.done();
            }
            op::LRETURN | op::DRETURN => {
                self.copy(self.slot(d - 2), self.local(0));
                self.done();
            }
            op::RETURN => self.done(),

            op::GETSTATIC | op::PUTSTATIC | op::GETFIELD | op::PUTFIELD => {
                self.field(s)
            }
            op::ARRAYLENGTH => {
                let x = self.slot(d - 1);
                self.a.load(D, Rax, x);
                self.a.test_rr(D, Rax, Rax);
                self.bail_if(Cond::E, s);
                self.a.load(D, Rax, mem_index(HEAP, Rax, 1, 8));
                self.a.store(Q, x, Rax);
            }
            op::IALOAD..=op::SALOAD => self.array_load(s),
            op::IASTORE..=op::SASTORE if o != op::AASTORE => {
                self.array_store(s)
            }
            // The interpreter throws: it finds the handler, which may be
            // in this very method, and runs it.
            op::ATHROW => self.bail(s),
            _ => self.helper_or_bail(s),
        }
    }

    /// Status DONE: the result, if any, is in local 0 already.
    fn done(&mut self) {
        self.a.mov_ri(D, Rax, DONE as i64);
        self.a.jmp(self.epilogue);
    }

    /// The top `n` slots, reloaded in the order `order` gives (indexes
    /// from the deepest of the n): the dup and swap family. The slots are
    /// moved whole, whatever they hold (JVMS 6.5 dup2: "one or two
    /// values").
    fn shuffle(&mut self, d: usize, n: usize, order: &[usize]) {
        const R: [Reg; 4] = [Rax, Rcx, Rdx, Rsi];
        for (k, &r) in R.iter().enumerate().take(n) {
            self.a.load(Q, r, self.slot(d - n + k));
        }
        for (k, &from) in order.iter().enumerate() {
            self.a.store(Q, self.slot(d - n + k), R[from]);
        }
    }

    fn int_op(&mut self, d: usize, op: Alu) {
        let (x, y) = (self.slot(d - 2), self.slot(d - 1));
        self.a.load(D, Rax, x);
        self.a.alu_rm(op, D, Rax, y);
        self.a.store(Q, x, Rax);
    }

    fn long_op(&mut self, d: usize, op: Alu) {
        let (x, y) = (self.slot(d - 4), self.slot(d - 2));
        self.a.load(Q, Rax, x);
        self.a.alu_rm(op, Q, Rax, y);
        self.a.store(Q, x, Rax);
    }

    /// idiv, irem, ldiv, lrem. A zero divisor goes to the interpreter,
    /// which throws ArithmeticException. JVMS 6.5 idiv: MIN / -1 is MIN,
    /// but x86's idiv traps on it (#DE, as SIGFPE), so -1 is done apart:
    /// x / -1 is -x, which wraps to MIN, and x % -1 is 0. HotSpot does
    /// the same check (MacroAssembler::corrected_idivl).
    fn div(&mut self, s: &Step, w: W, rem: bool) {
        let d = s.depth;
        let n = if w == Q { 2 } else { 1 };
        let (x, y) = (self.slot(d - 2 * n), self.slot(d - n));
        let a = &mut self.a;
        a.load(w, Rax, x);
        a.load(w, Rcx, y);
        a.test_rr(w, Rcx, Rcx);
        self.bail_if(Cond::E, s);
        let (minus_one, end) = (self.a.new_label(), self.a.new_label());
        let a = &mut self.a;
        a.alu_ri(Alu::Cmp, w, Rcx, -1);
        a.jcc(Cond::E, minus_one);
        a.cdq(w);
        a.idiv(w, Rcx);
        if rem {
            a.mov_rr(w, Rax, Rdx);
        }
        a.jmp(end);
        a.bind(minus_one);
        if rem {
            a.alu_rr(Alu::Xor, D, Rax, Rax);
        } else {
            a.neg(w, Rax);
        }
        a.bind(end);
        a.store(Q, x, Rax);
    }

    /// Shifts: the count is an int on top; x86 masks it to 5 or 6 bits
    /// as Java does (JVMS 6.5 ishl, lshl).
    fn shift(&mut self, d: usize, w: W, op: Shift) {
        let n = if w == Q { 2 } else { 1 };
        let (x, y) = (self.slot(d - 1 - n), self.slot(d - 1));
        let a = &mut self.a;
        a.load(D, Rcx, y);
        a.load(w, Rax, x);
        a.shift_cl(op, w, Rax);
        a.store(Q, x, Rax);
    }

    /// eax = 1 if `gt`, -1 if `lt`, else 0, from the flags of a compare.
    fn three_way(&mut self, gt: Cond, lt: Cond) {
        let a = &mut self.a;
        a.setcc(gt, Rcx);
        a.setcc(lt, Rdx);
        a.zx8(Rax, Rcx);
        a.zx8(Rdx, Rdx);
        a.alu_rr(Alu::Sub, D, Rax, Rdx);
    }

    /// Stores xmm0 into slot `x`: a float's 32 bits zero-extended, a
    /// double's 64.
    fn store_fp(&mut self, p: Fp, x: Mem) {
        match p {
            Fp::S => {
                self.a.mov_rx(D, Rax, X0);
                self.a.store(Q, x, Rax);
            }
            Fp::D => self.a.fstore(Fp::D, x, X0),
        }
    }

    fn fp_op(&mut self, d: usize, p: Fp, op: Sse) {
        let n = if p == Fp::D { 2 } else { 1 };
        let (x, y) = (self.slot(d - 2 * n), self.slot(d - n));
        self.a.fload(p, X0, x);
        self.a.farith_m(op, p, X0, y);
        self.store_fp(p, x);
    }

    /// frem and drem: C's fmod, through rt.rs.
    fn fp_rem(&mut self, d: usize, p: Fp) {
        let n = if p == Fp::D { 2 } else { 1 };
        let (x, y) = (self.slot(d - 2 * n), self.slot(d - n));
        let f = match p {
            Fp::S => rt::frem as *const () as usize,
            Fp::D => rt::drem as *const () as usize,
        };
        let a = &mut self.a;
        a.fload(p, X0, x);
        a.fload(p, X1, y);
        a.mov_ri(Q, Rax, f as i64);
        a.call_r(Rax);
        self.store_fp(p, x);
    }

    /// fcmpl, fcmpg, dcmpl, dcmpg: 1, 0 or -1; a NaN gives -1 for the
    /// `l` forms and 1 for the `g` forms (JVMS 6.5 fcmp<op>). ucomiss
    /// sets PF for unordered; otherwise CF (below) and ZF (equal) act as
    /// an unsigned compare would.
    fn fp_cmp(&mut self, d: usize, p: Fp, g: bool) {
        let n = if p == Fp::D { 2 } else { 1 };
        let (x, y) = (self.slot(d - 2 * n), self.slot(d - n));
        let end = self.a.new_label();
        let a = &mut self.a;
        a.fload(p, X0, x);
        a.fload(p, X1, y);
        a.ucomi(p, X0, X1);
        a.mov_ri(D, Rax, if g { 1 } else { -1 });
        a.jcc(Cond::P, end);
        self.three_way(Cond::A, Cond::B);
        self.a.bind(end);
        self.a.store(Q, x, Rax);
    }

    /// f2i, f2l, d2i, d2l: cvttss2si and cvttsd2si answer Java's question
    /// except for NaN and out of range, where they give the "integer
    /// indefinite" value; only then does rt.rs decide (HotSpot's
    /// convert_d2i does the same).
    fn fp_to_int(&mut self, d: usize, o: u8) {
        let (from, to, f) = match o {
            op::F2I => (Fp::S, D, rt::f2i as *const () as usize),
            op::F2L => (Fp::S, Q, rt::f2l as *const () as usize),
            op::D2I => (Fp::D, D, rt::d2i as *const () as usize),
            _ => (Fp::D, Q, rt::d2l as *const () as usize),
        };
        let x = self.slot(d - if from == Fp::D { 2 } else { 1 });
        let end = self.a.new_label();
        let a = &mut self.a;
        a.fload(from, X0, x);
        a.cvt_f2i(from, to, Rax, X0);
        if to == D {
            a.alu_ri(Alu::Cmp, D, Rax, i32::MIN);
        } else {
            a.mov_ri(Q, Rcx, i64::MIN);
            a.alu_rr(Alu::Cmp, Q, Rax, Rcx);
        }
        a.jcc(Cond::Ne, end);
        a.mov_ri(Q, Rax, f as i64);
        a.call_r(Rax);
        a.bind(end);
        a.store(Q, x, Rax);
    }

    /// tableswitch and lookupswitch, as a chain of compares: fine for the
    /// small switches javac makes from most code, poor for big ones,
    /// which HotSpot's C1 turns into a jump table or a binary search.
    fn switch(&mut self, s: &Step) {
        let i = &s.ins;
        let pairs: Vec<(i32, i32)> = match &i.operand {
            Operand::TableSwitch { low, offsets, .. } => offsets
                .iter()
                .enumerate()
                .map(|(k, &off)| (low.wrapping_add(k as i32), off))
                .collect(),
            Operand::LookupSwitch { pairs, .. } => pairs.clone(),
            _ => unreachable!("a switch has its table"),
        };
        let default = match i.operand {
            Operand::TableSwitch { default, .. }
            | Operand::LookupSwitch { default, .. } => default,
            _ => unreachable!(),
        };
        let at = |off: i32| i.pc.wrapping_add_signed(off as isize);
        self.a.load(D, Rax, self.slot(s.depth - 1));
        for (key, off) in pairs {
            let l = self.label(at(off));
            self.a.alu_ri(Alu::Cmp, D, Rax, key);
            self.a.jcc(Cond::E, l);
        }
        let l = self.label(at(default));
        self.a.jmp(l);
    }

    fn ldc(&mut self, s: &Step) {
        let Operand::Cp(index) = s.ins.operand else {
            unreachable!()
        };
        match self.env.constant(index) {
            Some(Const::Int(v)) => self.push_int(s.depth, v),
            Some(Const::Float(v)) => {
                self.a.mov_ri(D, Rax, i64::from(v.to_bits()));
                self.a.store(Q, self.slot(s.depth), Rax);
            }
            Some(Const::Long(v)) => self.push_long(s.depth, v),
            Some(Const::Double(v)) => {
                self.push_long(s.depth, v.to_bits() as i64)
            }
            None => self.helper_or_bail(s),
        }
    }

    /// Loads a value of `kind` from `m` into rax, as a slot holds it:
    /// byte and short sign-extended, char and boolean zero-extended
    /// (JVMS 2.11.1), everything 32-bit zero-extended to 64.
    fn load_kind(&mut self, kind: Kind, m: Mem) {
        let a = &mut self.a;
        match kind {
            Kind::Boolean => a.load_u8(Rax, m),
            Kind::Byte => a.load_i8(Rax, m),
            Kind::Char => a.load_u16(Rax, m),
            Kind::Short => a.load_i16(Rax, m),
            Kind::Int | Kind::Float | Kind::Ref => a.load(D, Rax, m),
            Kind::Long | Kind::Double => a.load(Q, Rax, m),
        }
    }

    /// Stores rcx into `m` as a `kind`; a boolean keeps its lowest bit
    /// (JVMS 6.5 putfield).
    fn store_kind(&mut self, kind: Kind, m: Mem) {
        let a = &mut self.a;
        match kind {
            Kind::Boolean => {
                a.alu_ri(Alu::And, D, Rcx, 1);
                a.store8(m, Rcx);
            }
            Kind::Byte => a.store8(m, Rcx),
            Kind::Char | Kind::Short => a.store16(m, Rcx),
            Kind::Int | Kind::Float | Kind::Ref => a.store(D, m, Rcx),
            Kind::Long | Kind::Double => a.store(Q, m, Rcx),
        }
    }

    /// getstatic, putstatic, getfield, putfield on a resolved field: the
    /// object (or block of statics) is a reference in eax, the field at
    /// [r13 + rax + offset]. A null object goes to the interpreter, which
    /// throws NullPointerException with its message (JEP 358). A store of
    /// a reference marks the object's card (chapter 14's write barrier),
    /// and a store into a volatile field is followed by a fence.
    fn field(&mut self, s: &Step) {
        let (i, d) = (&s.ins, s.depth);
        let Operand::Cp(index) = i.operand else {
            unreachable!()
        };
        let Some(f) = self.env.field(i.opcode, index) else {
            return self.helper_or_bail(s);
        };
        let n = if matches!(f.kind, Kind::Long | Kind::Double) {
            2
        } else {
            1
        };
        let at = mem_index(HEAP, Rax, 1, f.offset);
        match i.opcode {
            op::GETSTATIC | op::PUTSTATIC => {
                let cell = f.statics.expect("a static field's block");
                self.a.mov_ri(Q, Rax, cell as i64);
                self.a.load(D, Rax, mem(Rax, 0));
            }
            op::GETFIELD => self.a.load(D, Rax, self.slot(d - 1)),
            _ => self.a.load(D, Rax, self.slot(d - 1 - n)),
        }
        self.a.test_rr(D, Rax, Rax);
        self.bail_if(Cond::E, s);
        match i.opcode {
            op::GETSTATIC => {
                self.load_kind(f.kind, at);
                self.a.store(Q, self.slot(d), Rax);
            }
            op::GETFIELD => {
                self.load_kind(f.kind, at);
                self.a.store(Q, self.slot(d - 1), Rax);
            }
            _ => {
                self.a.load(Q, Rcx, self.slot(d - n));
                self.store_kind(f.kind, at);
                if f.kind == Kind::Ref {
                    self.card_mark();
                }
                if f.volatile {
                    self.a.fence();
                }
            }
        }
    }

    /// The write barrier for a reference just stored into the object in
    /// eax: the byte for its card is dirty (0), as `Heap::put_ref` does.
    fn card_mark(&mut self) {
        let a = &mut self.a;
        a.shift_ri(Shift::Shr, D, Rax, 9);
        a.load(Q, R11, ctx(offset_of!(Ctx, cards)));
        a.store8_imm(mem_index(R11, Rax, 1, 0), 0);
    }

    /// The kind, element size and first element's offset of the array
    /// that xaload or xastore (`index` 0 to 7: i l f d a b c s) works on.
    fn element(index: u8) -> (Kind, u8, i32) {
        match index {
            0 => (Kind::Int, 4, 12),
            1 => (Kind::Long, 8, 16),
            2 => (Kind::Float, 4, 12),
            3 => (Kind::Double, 8, 16),
            4 => (Kind::Ref, 4, 12),
            5 => (Kind::Byte, 1, 12),
            6 => (Kind::Char, 2, 12),
            _ => (Kind::Short, 2, 12),
        }
    }

    /// Null check and bounds check for the array reference at slot `r`
    /// and the index at slot `x`: afterwards rax holds the array's
    /// address and rcx the index. One unsigned compare catches a negative
    /// index too. A failure goes to the interpreter, which throws.
    fn array_checks(&mut self, s: &Step, r: usize, x: usize) {
        let (r, x) = (self.slot(r), self.slot(x));
        let a = &mut self.a;
        a.load(D, Rax, r);
        a.test_rr(D, Rax, Rax);
        self.bail_if(Cond::E, s);
        let a = &mut self.a;
        a.load(D, Rcx, x);
        a.alu_rm(Alu::Cmp, D, Rcx, mem_index(HEAP, Rax, 1, 8));
        self.bail_if(Cond::Ae, s);
        self.a.lea(Rax, mem_index(HEAP, Rax, 1, 0));
    }

    /// baload reads byte and boolean arrays both: sign-extending a
    /// boolean's 0 or 1 changes nothing.
    fn array_load(&mut self, s: &Step) {
        let d = s.depth;
        let (kind, size, base) = Self::element(s.ins.opcode - op::IALOAD);
        self.array_checks(s, d - 2, d - 1);
        self.load_kind(kind, mem_index(Rax, Rcx, size, base));
        self.a.store(Q, self.slot(d - 2), Rax);
    }

    /// xastore but aastore, whose store check is the VM's. bastore into
    /// a boolean[] keeps the lowest bit, so it asks the array's class.
    fn array_store(&mut self, s: &Step) {
        let d = s.depth;
        let o = s.ins.opcode;
        let (kind, size, base) = Self::element(o - op::IASTORE);
        let n = if matches!(kind, Kind::Long | Kind::Double) {
            2
        } else {
            1
        };
        let booleans = if o == op::BASTORE {
            match self.env.boolean_array() {
                Some(id) => Some(id),
                None => return self.bail(s),
            }
        } else {
            None
        };
        self.array_checks(s, d - 2 - n, d - 1 - n);
        let at = mem_index(Rax, Rcx, size, base);
        self.a.load(Q, Rdx, self.slot(d - n));
        if let Some(id) = booleans {
            let not_boolean = self.a.new_label();
            let a = &mut self.a;
            a.alu_mi(Alu::Cmp, D, mem(Rax, 4), id as i32);
            a.jcc(Cond::Ne, not_boolean);
            a.alu_ri(Alu::And, D, Rdx, 1);
            a.bind(not_boolean);
        }
        let a = &mut self.a;
        match kind {
            Kind::Byte => a.store8(at, Rdx),
            Kind::Char | Kind::Short => a.store16(at, Rdx),
            Kind::Long | Kind::Double => a.store(Q, at, Rdx),
            _ => a.store(D, at, Rdx),
        }
    }
}

/// The local an explicit load or store names (`wide` included).
fn local_index(i: &Instruction) -> usize {
    match i.operand {
        Operand::Local(n) => usize::from(n),
        _ => unreachable!("a load or store names a local"),
    }
}
