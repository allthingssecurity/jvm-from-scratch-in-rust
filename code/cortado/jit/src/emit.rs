//! Machine code from the allocated graph (chapters 17 and 18), and the
//! metadata the VM needs to live with it.
//!
//! The frame. Compiled code still runs on the thread's slot array, as
//! the template JIT's does, but it no longer keeps the interpreter's
//! layout: values live in registers, and the slots above the method's
//! locals are the allocator's spill and save slots, then the outgoing
//! arguments of calls (where the callee's locals will be):
//!
//! ```text
//!  rbx (local 0)
//!  | locals as passed (read once)  | spill and save slots | out args |
//!  0                     max_locals                       OUT        OUT+args
//! ```
//!
//! **Sites.** Every instruction that can leave the code or call out has
//! a site: a number, the interpreter frames its frame state describes
//! (one per inlined scope, each slot's value given as a register, a
//! stack slot or a constant), and for a call, its oop map: the slots
//! that hold references while the call runs. While a call runs, the
//! frame's record says the site in its pc (the VM tags it), so the
//! collector knows which slots to update and a stack trace knows which
//! methods the frame stands for.
//!
//! **Leaving.** A failed check jumps to a stub that stores every
//! register on the native stack and calls the VM's `deopt` helper with
//! the site;
//! it rebuilds the interpreter's frames from the site's description and
//! the code returns DEOPT: the interpreter carries on. A call that comes
//! back with BAIL (the interpreter should run the invoke) or THROW (the
//! callee threw), or after which the code has been invalidated (a class
//! loaded that breaks an inlining assumption), does the same from its
//! save slots.
use crate::alloc::{Alloc, GPRS, Where, XMMS, calls};
use crate::asm::{
    Alu, Asm, Cond, Fp, Label, Mem, Reg, Shift, Sse, W, Xmm, mem, mem_index,
};
use crate::ir::*;
use crate::opt::{CallReq, Helpers, OptEnv};
use crate::{BAIL, Ctx, DONE, Kind};
use std::mem::offset_of;

use Reg::*;
use W::{D, Q};

const LP: Reg = Rbx;
const CTX: Reg = R12;
const HEAP: Reg = R13;
const X14: Xmm = Xmm(14);
const X15: Xmm = Xmm(15);
/// Bytes of native stack the exit stub saves the registers in.
const SAVED: i32 = 8 * 32;

/// Where deoptimization finds one slot's value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loc {
    Top,
    /// The second slot of a long or double: nothing to write.
    Hi,
    Const(u64),
    /// A register, as the exit stub saved it: word `n` of its save area.
    Reg(u8, Ty),
    /// An xmm register: word `16 + n`.
    Xmm(u8, Ty),
    /// A slot of the compiled frame, from local 0.
    Slot(u16, Ty),
}

/// One interpreter frame a site stands for.
#[derive(Clone, Debug)]
pub struct ScopeFrame {
    pub method: MethodId,
    pub pc: u32,
    pub locals: Vec<Loc>,
    pub stack: Vec<Loc>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SiteKind {
    /// A check failed or the code cannot go on: re-run the instruction
    /// at the innermost pc in the interpreter.
    Trap,
    /// A call: its arguments start at slot `out`, take `arg_slots`, and
    /// its result comes back in slot `out`.
    Call {
        out: usize,
        arg_slots: usize,
        ret: Ty,
    },
    /// A call into the VM that may collect (an allocation, arraycopy).
    Gc,
    /// A safepoint poll's call into the VM.
    Poll,
    /// monitorenter or monitorexit, which the VM could not do without
    /// waiting (or throwing): the interpreter runs it. Not a failure.
    Lock,
    /// An instruction compiled code does not do (unresolved, athrow,
    /// invokedynamic...): the interpreter runs it.
    Leave,
}

#[derive(Clone, Debug)]
pub struct Site {
    pub kind: SiteKind,
    /// Outermost first.
    pub scopes: Vec<ScopeFrame>,
    /// The slots (from local 0) that hold references during the call.
    pub refs: Vec<u16>,
}

#[derive(Debug, Default)]
pub struct OptCompiled {
    pub code: Vec<u8>,
    /// Slots the frame takes, from local 0: what must fit in the slot
    /// array, including the interpreter frames deoptimization rebuilds.
    pub frame_slots: usize,
    pub sites: Vec<Site>,
    pub deps: Vec<u64>,
    pub notes: Vec<String>,
    pub ir: Option<String>,
    pub stats: crate::passes::Stats,
    /// The slots values live in, above the method's locals.
    pub spill_slots: usize,
    pub osr_pc: Option<u32>,
}

/// A place a parallel move reads or writes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ml {
    G(Reg),
    X(u8),
    S(i32),
    C(u64),
}

struct Stub {
    label: Label,
    site: u32,
    /// The status to pass, or None: it is in eax already.
    status: Option<u64>,
}

struct Gen<'a> {
    f: &'a Func,
    al: &'a Alloc,
    env: &'a mut dyn OptEnv,
    a: Asm,
    h: Helpers,
    code_id: u64,
    labels: Vec<Label>,
    /// The first spill slot and the first outgoing argument slot.
    s0: usize,
    out: usize,
    sites: Vec<Site>,
    stubs: Vec<Stub>,
    common: Label,
    epilogue: Label,
    bail0: Label,
    invalid: usize,
}

fn ctx(field: usize) -> Mem {
    mem(CTX, field as i32)
}

fn cond(c: Cmp) -> Cond {
    match c {
        Cmp::Eq => Cond::E,
        Cmp::Ne => Cond::Ne,
        Cmp::Lt => Cond::L,
        Cmp::Ge => Cond::Ge,
        Cmp::Gt => Cond::G,
        Cmp::Le => Cond::Le,
    }
}

fn width(ty: Ty) -> W {
    if ty == Ty::J { Q } else { D }
}

fn fp(ty: Ty) -> Fp {
    if ty == Ty::D { Fp::D } else { Fp::S }
}

/// The size, element offset and kind of array elements.
fn elem(kind: Kind) -> (u8, i32) {
    match kind {
        Kind::Long | Kind::Double => (8, 16),
        Kind::Int | Kind::Float | Kind::Ref => (4, 12),
        Kind::Char | Kind::Short => (2, 12),
        Kind::Byte | Kind::Boolean => (1, 12),
    }
}

pub fn generate(
    f: &Func,
    al: &Alloc,
    env: &mut dyn OptEnv,
) -> Result<OptCompiled, String> {
    let mut a = Asm::new();
    let labels = (0..f.blocks.len()).map(|_| a.new_label()).collect();
    let common = a.new_label();
    let epilogue = a.new_label();
    let bail0 = a.new_label();
    let s0 = f.scopes[0].max_locals;
    let out = s0 + al.slots;
    let h = env.helpers();
    let code_id = u64::from(env.code_id());
    let invalid = env.invalid_flag();
    let mut g = Gen {
        f,
        al,
        env,
        a,
        h,
        code_id,
        labels,
        s0,
        out,
        sites: Vec::new(),
        stubs: Vec::new(),
        common,
        epilogue,
        bail0,
        invalid,
    };
    g.prologue();
    let start = match f.osr {
        Some((_, b)) => b,
        None => f.entry,
    };
    if al.order.first() != Some(&start) {
        let l = g.labels[start as usize];
        g.a.jmp(l);
    }
    for (k, &b) in al.order.iter().enumerate() {
        let l = g.labels[b as usize];
        g.a.bind(l);
        for &v in &f.blocks[b as usize].insts {
            g.inst(v)?;
        }
        g.term(b, al.order.get(k + 1).copied())?;
    }
    g.stubs_and_epilogue();
    // The frame: what the code uses, and what deoptimization rebuilds.
    let mut max_out = 0;
    for &b in &al.order {
        for &v in &f.blocks[b as usize].insts {
            match f.op(v) {
                Op::Call { args, .. } => {
                    let n: usize = args.iter().map(|x| f.ty(*x).slots()).sum();
                    max_out = max_out.max(n + 2);
                }
                Op::Intrinsic(Intr::ArrayCopy, ..) => max_out = max_out.max(5),
                _ => {}
            }
        }
    }
    let mut deopt = 0;
    for st in &f.states {
        let mut need = 0;
        let mut s = Some(st);
        while let Some(x) = s {
            let sc = &f.scopes[x.scope as usize];
            need += sc.max_locals + sc.max_stack;
            s = x.caller.map(|c| &f.states[c as usize]);
        }
        deopt = deopt.max(need);
    }
    let frame_slots = (g.out + max_out).max(deopt).max(s0 + 1);
    let sites = std::mem::take(&mut g.sites);
    Ok(OptCompiled {
        code: g.a.finish(),
        frame_slots,
        sites,
        spill_slots: al.slots,
        osr_pc: f.osr.map(|o| o.0),
        ..OptCompiled::default()
    })
}

impl Gen<'_> {
    fn at(&self, v: V) -> Where {
        self.al.at[v as usize]
    }

    fn slot(&self, s: u16) -> Mem {
        mem(LP, 8 * (self.s0 + usize::from(s)) as i32)
    }

    fn frame(&self, n: usize) -> Mem {
        mem(LP, 8 * n as i32)
    }

    /// Saves the callee-saved registers the code uses and checks the
    /// native stack, as the template JIT's prologue does; one more push
    /// keeps rsp 16-byte aligned.
    fn prologue(&mut self) {
        let a = &mut self.a;
        a.push(Rbp);
        a.mov_rr(Q, Rbp, Rsp);
        a.push(Rbx);
        a.push(R12);
        a.push(R13);
        a.push(R14);
        a.push(R15);
        a.alu_ri(Alu::Sub, Q, Rsp, 8);
        a.mov_rr(Q, CTX, Rdi);
        a.mov_rr(Q, LP, Rsi);
        a.load(Q, HEAP, ctx(offset_of!(Ctx, heap)));
        a.alu_rm(Alu::Cmp, Q, Rsp, ctx(offset_of!(Ctx, stack_limit)));
        a.jcc(Cond::B, self.bail0);
        for k in 0..self.al.zero.len() {
            let m = self.slot(self.al.zero[k]);
            self.a.store_imm(Q, m, 0);
        }
    }

    fn stubs_and_epilogue(&mut self) {
        let stubs = std::mem::take(&mut self.stubs);
        for s in stubs {
            self.a.bind(s.label);
            if let Some(st) = s.status {
                self.a.mov_ri(D, Rax, st as i64);
            }
            self.a.mov_ri(D, R11, i64::from(s.site));
            self.a.jmp(self.common);
        }
        // Every register to 32 words on the native stack (general
        // registers by number, then xmm0 on), then deopt(ctx, code |
        // site, status, the words). 256 bytes keep rsp 16-byte aligned.
        let a = &mut self.a;
        a.bind(self.common);
        a.alu_ri(Alu::Sub, Q, Rsp, SAVED);
        for r in GPRS {
            a.store(Q, mem(Rsp, 8 * r as i32), r);
        }
        for x in 0..XMMS {
            a.fstore(Fp::D, mem(Rsp, 8 * (16 + i32::from(x))), Xmm(x));
        }
        a.mov_rr(Q, Rdx, Rax);
        a.mov_ri(Q, Rsi, (self.code_id << 32) as i64);
        a.alu_rr(Alu::Or, Q, Rsi, R11);
        a.mov_rr(Q, Rcx, Rsp);
        a.mov_rr(Q, Rdi, CTX);
        a.mov_ri(Q, Rax, self.h.deopt as i64);
        a.call_r(Rax);
        a.alu_ri(Alu::Add, Q, Rsp, SAVED);
        a.jmp(self.epilogue);
        // Not enough native stack: the interpreter runs the method from
        // its start; nothing in the frame has changed yet.
        a.bind(self.bail0);
        let pc = self.f.osr.map_or(0, |o| o.0);
        a.store_imm(D, ctx(offset_of!(Ctx, pc)), pc as i32);
        a.store_imm(D, ctx(offset_of!(Ctx, depth)), 0);
        a.mov_ri(D, Rax, BAIL as i64);
        a.bind(self.epilogue);
        a.alu_ri(Alu::Add, Q, Rsp, 8);
        a.pop(R15);
        a.pop(R14);
        a.pop(R13);
        a.pop(R12);
        a.pop(Rbx);
        a.pop(Rbp);
        a.ret();
    }

    fn stub(&mut self, site: u32, status: Option<u64>) -> Label {
        let label = self.a.new_label();
        self.stubs.push(Stub {
            label,
            site,
            status,
        });
        label
    }

    // Operands.

    /// v's value into `dst`, 32 bits (zero-extended) or 64.
    fn load_g(&mut self, w: W, dst: Reg, v: V) {
        if let Some(c) = self.f.konst(v) {
            let c = if w == D {
                i64::from(c as u32)
            } else {
                c as i64
            };
            self.a.mov_ri(w, dst, c);
            return;
        }
        match self.at(v) {
            Where::Gpr(r) if r == dst => {}
            Where::Gpr(r) => self.a.mov_rr(w, dst, r),
            Where::Slot(s) => {
                let m = self.slot(s);
                self.a.load(w, dst, m)
            }
            w2 => panic!(
                "v{v} ({:?}) is not in a general register: {w2:?}",
                self.f.ty(v)
            ),
        }
    }

    /// v in a general register: its own, or `scratch` loaded with it.
    fn reg_g(&mut self, w: W, v: V, scratch: Reg) -> Reg {
        match self.at(v) {
            Where::Gpr(r) if self.f.konst(v).is_none() => r,
            _ => {
                self.load_g(w, scratch, v);
                scratch
            }
        }
    }

    /// The register v's value is computed in: its own, or rax.
    fn dst_g(&self, v: V) -> Reg {
        match self.at(v) {
            Where::Gpr(r) => r,
            _ => Rax,
        }
    }

    /// After computing v in `r`: to its slot if it lives in one.
    fn done_g(&mut self, v: V, r: Reg) {
        if let Where::Slot(s) = self.at(v) {
            let m = self.slot(s);
            self.a.store(Q, m, r);
        }
    }

    /// `op dst, v`: a register, a slot, or an immediate.
    fn alu_v(&mut self, op: Alu, w: W, dst: Reg, v: V) {
        if let Some(c) = self.f.konst(v) {
            let c = if w == D {
                c as u32 as i32 as i64
            } else {
                c as i64
            };
            if let Ok(i) = i32::try_from(c) {
                self.a.alu_ri(op, w, dst, i);
            } else {
                self.a.mov_ri(Q, R11, c);
                self.a.alu_rr(op, w, dst, R11);
            }
            return;
        }
        match self.at(v) {
            Where::Gpr(r) => self.a.alu_rr(op, w, dst, r),
            Where::Slot(s) => {
                let m = self.slot(s);
                self.a.alu_rm(op, w, dst, m)
            }
            _ => panic!("v{v} has no place"),
        }
    }

    fn load_x(&mut self, p: Fp, dst: Xmm, v: V) {
        if let Some(c) = self.f.konst(v) {
            self.a.mov_ri(Q, R11, c as i64);
            self.a.mov_xr(Q, dst, R11);
            return;
        }
        match self.at(v) {
            Where::Xmm(x) if x == dst.0 => {}
            Where::Xmm(x) => self.a.movaps(dst, Xmm(x)),
            Where::Slot(s) => {
                let m = self.slot(s);
                self.a.fload(p, dst, m)
            }
            w => panic!("v{v} is not in an xmm register: {w:?}"),
        }
    }

    fn reg_x(&mut self, p: Fp, v: V, scratch: Xmm) -> Xmm {
        match self.at(v) {
            Where::Xmm(x) if self.f.konst(v).is_none() => Xmm(x),
            _ => {
                self.load_x(p, scratch, v);
                scratch
            }
        }
    }

    fn dst_x(&self, v: V) -> Xmm {
        match self.at(v) {
            Where::Xmm(x) => Xmm(x),
            _ => X15,
        }
    }

    fn done_x(&mut self, v: V, x: Xmm) {
        if let Where::Slot(s) = self.at(v) {
            let m = self.slot(s);
            self.a.fstore(Fp::D, m, x);
        }
    }

    /// Stores v in a frame slot as the interpreter keeps it: an int, a
    /// float's bits or a reference zero-extended to 64 bits.
    fn store_to(&mut self, m: Mem, v: V) {
        match self.f.ty(v) {
            Ty::F => {
                let x = self.reg_x(Fp::S, v, X14);
                self.a.mov_rx(D, Rax, x);
                self.a.store(Q, m, Rax);
            }
            Ty::D => {
                let x = self.reg_x(Fp::D, v, X14);
                self.a.fstore(Fp::D, m, x);
            }
            ty => {
                self.load_g(width(ty), Rax, v);
                self.a.store(Q, m, Rax);
            }
        }
    }

    // Sites.

    fn loc(&self, v: V, at_call: bool) -> Loc {
        let ty = self.f.ty(v);
        if let Some(c) = self.f.konst(v) {
            return Loc::Const(c);
        }
        match self.at(v) {
            Where::Gpr(r) if at_call => match self.al.save.get(&v) {
                Some(&s) => Loc::Slot((self.s0 + usize::from(s)) as u16, ty),
                None => Loc::Reg(r as u8, ty),
            },
            Where::Xmm(x) if at_call => match self.al.save.get(&v) {
                Some(&s) => Loc::Slot((self.s0 + usize::from(s)) as u16, ty),
                None => Loc::Xmm(x, ty),
            },
            Where::Gpr(r) => Loc::Reg(r as u8, ty),
            Where::Xmm(x) => Loc::Xmm(x, ty),
            Where::Slot(s) => Loc::Slot((self.s0 + usize::from(s)) as u16, ty),
            Where::Nowhere => Loc::Top,
        }
    }

    /// A site for instruction `v` (None: a block's way out) with state
    /// `s`; at a call, values come from their save slots.
    fn site(&mut self, v: Option<V>, s: S, kind: SiteKind) -> u32 {
        let at_call = v.is_some_and(|v| calls(self.f, v));
        let mut scopes = Vec::new();
        let mut st = Some(s);
        while let Some(i) = st {
            let x = &self.f.states[i as usize];
            let conv = |sl: &Slot| match *sl {
                Slot::Top => Loc::Top,
                Slot::Hi => Loc::Hi,
                Slot::Val(v) => self.loc(v, at_call),
            };
            scopes.push(ScopeFrame {
                method: self.f.scopes[x.scope as usize].method,
                pc: x.pc,
                locals: x.locals.iter().map(conv).collect(),
                stack: x.stack.iter().map(conv).collect(),
            });
            st = x.caller;
        }
        scopes.reverse();
        let mut refs = Vec::new();
        if let Some(v) = v
            && let Some(across) = self.al.across.get(&v)
        {
            for &x in across {
                if self.f.ty(x) != Ty::A {
                    continue;
                }
                match (self.at(x), self.al.save.get(&x)) {
                    (_, Some(&s)) | (Where::Slot(s), None) => {
                        refs.push((self.s0 + usize::from(s)) as u16)
                    }
                    _ => {}
                }
            }
        }
        self.sites.push(Site { kind, scopes, refs });
        (self.sites.len() - 1) as u32
    }

    fn trap(&mut self, v: V, s: S) -> Label {
        let site = self.site(Some(v), s, SiteKind::Trap);
        self.stub(site, Some(BAIL))
    }

    fn tag(&self, site: u32) -> i64 {
        ((self.code_id << 32) | u64::from(site)) as i64
    }

    /// Before a call: every register value that lives across it to its
    /// save slot.
    fn save_live(&mut self, call: V) {
        let across = self.al.across.get(&call).cloned().unwrap_or_default();
        for x in across {
            let Some(&s) = self.al.save.get(&x) else {
                continue;
            };
            let m = self.slot(s);
            match self.at(x) {
                Where::Gpr(r) => self.a.store(Q, m, r),
                Where::Xmm(r) => self.a.fstore(Fp::D, m, Xmm(r)),
                _ => {}
            }
        }
    }

    /// After it: back from the save slots, which the collector may have
    /// updated.
    fn restore_live(&mut self, call: V) {
        let across = self.al.across.get(&call).cloned().unwrap_or_default();
        for x in across {
            let Some(&s) = self.al.save.get(&x) else {
                continue;
            };
            let m = self.slot(s);
            match self.at(x) {
                Where::Gpr(r) => self.a.load(Q, r, m),
                Where::Xmm(r) => self.a.fload(Fp::D, Xmm(r), m),
                _ => {}
            }
        }
    }

    /// Calls helper `f(ctx, tag, a, b, c)`; the result is in rax. The
    /// argument registers are loaded so that none is overwritten before
    /// it is read: rdx and rcx are scratch, r8 is loaded last.
    fn call_helper(&mut self, f: usize, tag: i64, args: &[Arg]) {
        const R: [Reg; 3] = [Rdx, Rcx, R8];
        for (k, arg) in args.iter().enumerate() {
            match *arg {
                Arg::V(v, w) => self.load_g(w, R[k], v),
                Arg::I(i) => self.a.mov_ri(Q, R[k], i),
            }
        }
        let a = &mut self.a;
        a.mov_ri(Q, Rsi, tag);
        a.mov_rr(Q, Rdi, CTX);
        a.mov_ri(Q, Rax, f as i64);
        a.call_r(Rax);
    }

    /// Dirties the card of the object whose reference is in `obj`
    /// (chapter 14's barrier, in compiled code).
    fn card_mark(&mut self, obj: Reg) {
        let a = &mut self.a;
        if obj != Rax {
            a.mov_rr(D, Rax, obj);
        }
        a.load(Q, R11, ctx(offset_of!(Ctx, cards)));
        a.shift_ri(Shift::Shr, D, Rax, 9);
        a.store8_imm(mem_index(R11, Rax, 1, 0), 0);
    }

    // Instructions.

    fn inst(&mut self, v: V) -> Result<(), String> {
        let f = self.f;
        let ty = f.ty(v);
        let op = f.op(v).clone();
        match op {
            Op::Const(_) | Op::Phi(_) => {}
            Op::Param(n) | Op::OsrLocal(n) => {
                let m = self.frame(usize::from(n));
                match self.at(v) {
                    Where::Gpr(r) => self.a.load(width(ty), r, m),
                    Where::Xmm(x) => self.a.fload(fp(ty), Xmm(x), m),
                    Where::Slot(s) => {
                        let d = self.slot(s);
                        self.a.load(Q, Rax, m);
                        self.a.store(Q, d, Rax);
                    }
                    Where::Nowhere => {}
                }
            }
            Op::Bin(op, a, b) => self.bin(v, ty, op, a, b),
            Op::Neg(a) => match ty {
                Ty::F | Ty::D => {
                    let w = if ty == Ty::F { D } else { Q };
                    let x = self.reg_x(fp(ty), a, X14);
                    self.a.mov_rx(w, Rax, x);
                    if ty == Ty::F {
                        self.a.alu_ri(Alu::Xor, D, Rax, i32::MIN);
                    } else {
                        self.a.mov_ri(Q, Rcx, i64::MIN);
                        self.a.alu_rr(Alu::Xor, Q, Rax, Rcx);
                    }
                    let d = self.dst_x(v);
                    self.a.mov_xr(w, d, Rax);
                    self.done_x(v, d);
                }
                _ => {
                    let d = self.dst_g(v);
                    self.load_g(width(ty), d, a);
                    self.a.neg(width(ty), d);
                    self.done_g(v, d);
                }
            },
            Op::Conv(c, a) => self.conv(v, c, a),
            Op::Cmp3 { g, a, b } => self.cmp3(v, g, a, b),
            Op::NullCheck(x, s) => {
                let l = self.trap(v, s);
                self.test_zero(D, x, l);
            }
            Op::ZeroCheck(x, s) => {
                let l = self.trap(v, s);
                self.test_zero(width(f.ty(x)), x, l);
            }
            Op::BoundsCheck { arr, idx, state } => {
                let l = self.trap(v, state);
                let ra = self.reg_g(D, arr, Rax);
                let ri = self.reg_g(D, idx, Rcx);
                self.a.alu_rm(Alu::Cmp, D, ri, mem_index(HEAP, ra, 1, 8));
                self.a.jcc(Cond::Ae, l);
            }
            Op::ArrayLength(a) => {
                let ra = self.reg_g(D, a, Rax);
                let d = self.dst_g(v);
                self.a.load(D, d, mem_index(HEAP, ra, 1, 8));
                self.done_g(v, d);
            }
            // A volatile load is an ordinary load on x86-64 (chapter 15);
            // what matters is that it stays where it is, which ir.rs sees
            // to. A volatile store is followed by the one fence the Java
            // memory model needs there, as chapter 16's template does.
            Op::GetField { obj, off, kind, .. } => {
                let r = self.reg_g(D, obj, Rax);
                self.load_kind(v, kind, mem_index(HEAP, r, 1, off));
            }
            Op::PutField {
                obj,
                off,
                kind,
                val,
                vol,
            } => {
                let r = self.reg_g(D, obj, Rax);
                if r == Rax {
                    self.a.mov_rr(D, Rdx, Rax);
                }
                let r = if r == Rax { Rdx } else { r };
                self.store_kind(kind, mem_index(HEAP, r, 1, off), val);
                if kind == Kind::Ref && f.konst(val) != Some(0) {
                    self.card_mark(r);
                }
                if vol {
                    self.a.fence();
                }
            }
            Op::GetStatic {
                cell, off, kind, ..
            } => {
                self.a.mov_ri(Q, Rax, cell as i64);
                self.a.load(D, Rax, mem(Rax, 0));
                self.load_kind(v, kind, mem_index(HEAP, Rax, 1, off));
            }
            Op::PutStatic {
                cell,
                off,
                kind,
                val,
                vol,
            } => {
                // Statics need no card: every collection scans them.
                self.a.mov_ri(Q, Rdx, cell as i64);
                self.a.load(D, Rdx, mem(Rdx, 0));
                self.store_kind(kind, mem_index(HEAP, Rdx, 1, off), val);
                if vol {
                    self.a.fence();
                }
            }
            Op::LoadElem { arr, idx, kind } => {
                let at = self.element(arr, idx, kind);
                self.load_kind(v, kind, at);
            }
            Op::StoreElem {
                arr,
                idx,
                val,
                kind,
                booleans,
            } => self.store_elem(arr, idx, val, kind, booleans),
            Op::StoreCheck { arr, val, state } => {
                let l = self.trap(v, state);
                let ok = self.a.new_label();
                let rv = self.reg_g(D, val, Rax);
                self.a.test_rr(D, rv, rv);
                self.a.jcc(Cond::E, ok);
                self.save_live(v);
                let args = [Arg::V(arr, D), Arg::V(val, D)];
                self.call_helper(self.h.may_store, 0, &args);
                self.restore_live(v);
                self.a.test_rr(D, Rax, Rax);
                self.a.jcc(Cond::E, l);
                self.a.bind(ok);
            }
            Op::New { class, state } => {
                let site = self.site(Some(v), state, SiteKind::Gc);
                let l = self.stub(site, Some(BAIL));
                self.save_live(v);
                let tag = self.tag(site);
                let args = [Arg::I(i64::from(class))];
                self.call_helper(self.h.new_object, tag, &args);
                self.restore_live(v);
                self.result_rax(v, l);
            }
            Op::NewArray { class, len, state } => {
                let site = self.site(Some(v), state, SiteKind::Gc);
                let l = self.stub(site, Some(BAIL));
                self.save_live(v);
                let tag = self.tag(site);
                let args = [Arg::I(i64::from(class)), Arg::V(len, D)];
                self.call_helper(self.h.new_array, tag, &args);
                self.restore_live(v);
                self.result_rax(v, l);
            }
            Op::CheckCast { obj, class, state } => {
                let l = self.trap(v, state);
                let ok = self.a.new_label();
                let r = self.reg_g(D, obj, Rax);
                self.a.test_rr(D, r, r);
                self.a.jcc(Cond::E, ok);
                let cls = mem_index(HEAP, r, 1, 4);
                self.a.alu_mi(Alu::Cmp, D, cls, class as i32);
                self.a.jcc(Cond::E, ok);
                self.save_live(v);
                let args = [Arg::V(obj, D), Arg::I(i64::from(class))];
                self.call_helper(self.h.subtype, 0, &args);
                self.restore_live(v);
                self.a.test_rr(D, Rax, Rax);
                self.a.jcc(Cond::E, l);
                self.a.bind(ok);
            }
            Op::InstanceOf { obj, class } => {
                let (no, yes, end) = (
                    self.a.new_label(),
                    self.a.new_label(),
                    self.a.new_label(),
                );
                let r = self.reg_g(D, obj, Rax);
                self.a.test_rr(D, r, r);
                self.a.jcc(Cond::E, no);
                let cls = mem_index(HEAP, r, 1, 4);
                self.a.alu_mi(Alu::Cmp, D, cls, class as i32);
                self.a.jcc(Cond::E, yes);
                self.save_live(v);
                let args = [Arg::V(obj, D), Arg::I(i64::from(class))];
                self.call_helper(self.h.subtype, 0, &args);
                self.restore_live(v);
                self.a.jmp(end);
                self.a.bind(no);
                self.a.alu_rr(Alu::Xor, D, Rax, Rax);
                self.a.jmp(end);
                self.a.bind(yes);
                self.a.mov_ri(D, Rax, 1);
                self.a.bind(end);
                let d = self.dst_g(v);
                self.a.mov_rr(D, d, Rax);
                self.done_g(v, d);
            }
            Op::Call { kind, args, state } => self.call(v, kind, &args, state),
            Op::LoadCell(cell) => {
                let d = self.dst_g(v);
                self.a.mov_ri(Q, Rax, cell as i64);
                self.a.load(D, d, mem(Rax, 0));
                self.done_g(v, d);
            }
            Op::Intrinsic(x, args, state) => self.intrinsic(v, x, &args, state),
            Op::Monitor { obj, enter, state } => {
                let site = self.site(Some(v), state, SiteKind::Lock);
                let l = self.stub(site, Some(BAIL));
                self.save_live(v);
                let args = [Arg::V(obj, D), Arg::I(i64::from(enter))];
                self.call_helper(self.h.monitor, 0, &args);
                self.restore_live(v);
                self.a.test_rr(D, Rax, Rax);
                self.a.jcc(Cond::Ne, l);
            }
            Op::Poll(s) => {
                // Chapter 15's safepoint flag, a byte, as the template
                // code tests it; the slow path is a call into the VM.
                let site = self.site(Some(v), s, SiteKind::Poll);
                let l = self.stub(site, None);
                let skip = self.a.new_label();
                self.a.load(Q, R11, ctx(offset_of!(Ctx, poll)));
                self.a.cmp8_mi(mem(R11, 0), 0);
                self.a.jcc(Cond::E, skip);
                self.save_live(v);
                let tag = self.tag(site);
                self.call_helper(self.h.safepoint, tag, &[]);
                self.restore_live(v);
                self.a.test_rr(D, Rax, Rax);
                self.a.jcc(Cond::Ne, l);
                self.a.bind(skip);
            }
        }
        Ok(())
    }

    /// The reference a helper returned in rax, 0 meaning "leave".
    fn result_rax(&mut self, v: V, leave: Label) {
        self.a.test_rr(D, Rax, Rax);
        self.a.jcc(Cond::E, leave);
        let d = self.dst_g(v);
        self.a.mov_rr(D, d, Rax);
        self.done_g(v, d);
    }

    /// Jumps to `l` if v is zero (null).
    fn test_zero(&mut self, w: W, v: V, l: Label) {
        if let Some(c) = self.f.konst(v) {
            let zero = if w == D { c as u32 == 0 } else { c == 0 };
            if zero {
                self.a.jmp(l);
            }
            return;
        }
        match self.at(v) {
            Where::Gpr(r) => self.a.test_rr(w, r, r),
            Where::Slot(s) => {
                let m = self.slot(s);
                self.a.alu_mi(Alu::Cmp, w, m, 0)
            }
            _ => panic!("v{v} has no place"),
        }
        self.a.jcc(Cond::E, l);
    }

    fn load_kind(&mut self, v: V, kind: Kind, m: Mem) {
        if matches!(kind, Kind::Float | Kind::Double) {
            let d = self.dst_x(v);
            let p = if kind == Kind::Float { Fp::S } else { Fp::D };
            self.a.fload(p, d, m);
            self.done_x(v, d);
            return;
        }
        let d = self.dst_g(v);
        let a = &mut self.a;
        match kind {
            Kind::Boolean => a.load_u8(d, m),
            Kind::Byte => a.load_i8(d, m),
            Kind::Char => a.load_u16(d, m),
            Kind::Short => a.load_i16(d, m),
            Kind::Long => a.load(Q, d, m),
            _ => a.load(D, d, m),
        }
        self.done_g(v, d);
    }

    /// Stores v at `m` as a `kind`; `m` uses neither rcx nor r11.
    fn store_kind(&mut self, kind: Kind, m: Mem, val: V) {
        match kind {
            Kind::Float => {
                let x = self.reg_x(Fp::S, val, X14);
                self.a.fstore(Fp::S, m, x);
            }
            Kind::Double => {
                let x = self.reg_x(Fp::D, val, X14);
                self.a.fstore(Fp::D, m, x);
            }
            Kind::Long => {
                let r = self.reg_g(Q, val, Rcx);
                self.a.store(Q, m, r);
            }
            _ => {
                self.load_g(D, Rcx, val);
                let a = &mut self.a;
                match kind {
                    Kind::Boolean => {
                        a.alu_ri(Alu::And, D, Rcx, 1);
                        a.store8(m, Rcx);
                    }
                    Kind::Byte => a.store8(m, Rcx),
                    Kind::Char | Kind::Short => a.store16(m, Rcx),
                    _ => a.store(D, m, Rcx),
                }
            }
        }
    }

    /// The address of `arr[idx]` (both checked already): rax holds the
    /// array's address, the index is in a register.
    fn element(&mut self, arr: V, idx: V, kind: Kind) -> Mem {
        let (size, base) = elem(kind);
        if let Some(c) = self.f.konst(idx) {
            let ra = self.reg_g(D, arr, Rax);
            self.a.lea(Rax, mem_index(HEAP, ra, 1, 0));
            return mem(Rax, base + size as i32 * c as u32 as i32);
        }
        let ri = self.reg_g(D, idx, Rdx);
        let ra = self.reg_g(D, arr, Rax);
        self.a.lea(Rax, mem_index(HEAP, ra, 1, 0));
        mem_index(Rax, ri, size, base)
    }

    fn store_elem(
        &mut self,
        arr: V,
        idx: V,
        val: V,
        kind: Kind,
        booleans: Option<u32>,
    ) {
        let at = self.element(arr, idx, kind);
        if let Some(id) = booleans {
            // A boolean[] keeps the lowest bit (JVMS 6.5 bastore); rax
            // holds the array's address.
            let (byte, end) = (self.a.new_label(), self.a.new_label());
            self.load_g(D, Rcx, val);
            self.a.alu_mi(Alu::Cmp, D, mem(Rax, 4), id as i32);
            self.a.jcc(Cond::Ne, byte);
            self.a.alu_ri(Alu::And, D, Rcx, 1);
            self.a.bind(byte);
            self.a.store8(at, Rcx);
            self.a.bind(end);
            return;
        }
        self.store_kind(kind, at, val);
        if kind == Kind::Ref && self.f.konst(val) != Some(0) {
            let ra = self.reg_g(D, arr, Rax);
            self.card_mark(ra);
        }
    }

    fn bin(&mut self, v: V, ty: Ty, op: BinOp, a: V, b: V) {
        if ty.is_fp() {
            return self.fbin(v, ty, op, a, b);
        }
        let w = width(ty);
        match op {
            BinOp::Add | BinOp::Sub | BinOp::And | BinOp::Or | BinOp::Xor => {
                let alu = match op {
                    BinOp::Add => Alu::Add,
                    BinOp::Sub => Alu::Sub,
                    BinOp::And => Alu::And,
                    BinOp::Or => Alu::Or,
                    _ => Alu::Xor,
                };
                let d = self.dst_g(v);
                self.load_g(w, d, a);
                self.alu_v(alu, w, d, b);
                self.done_g(v, d);
            }
            BinOp::Mul => {
                let d = self.dst_g(v);
                self.load_g(w, d, a);
                let rb = self.reg_g(w, b, Rcx);
                self.a.imul_rr(w, d, rb);
                self.done_g(v, d);
            }
            BinOp::Shl | BinOp::Shr | BinOp::Ushr => {
                let sh = match op {
                    BinOp::Shl => Shift::Shl,
                    BinOp::Shr => Shift::Sar,
                    _ => Shift::Shr,
                };
                let d = self.dst_g(v);
                if let Some(c) = self.f.konst(b) {
                    let mask = if w == Q { 63 } else { 31 };
                    self.load_g(w, d, a);
                    self.a.shift_ri(sh, w, d, (c as u8) & mask);
                } else {
                    self.load_g(D, Rcx, b);
                    self.load_g(w, d, a);
                    self.a.shift_cl(sh, w, d);
                }
                self.done_g(v, d);
            }
            BinOp::Div | BinOp::Rem => {
                // JVMS 6.5 idiv: MIN / -1 is MIN, which x86's idiv traps
                // on; x / -1 is -x and x % -1 is 0 (corrected_idivl).
                // The divisor is not zero: a ZeroCheck came first.
                self.load_g(w, Rax, a);
                self.load_g(w, Rcx, b);
                let (minus_one, end) = (self.a.new_label(), self.a.new_label());
                let x = &mut self.a;
                x.alu_ri(Alu::Cmp, w, Rcx, -1);
                x.jcc(Cond::E, minus_one);
                x.cdq(w);
                x.idiv(w, Rcx);
                if op == BinOp::Rem {
                    x.mov_rr(w, Rax, Rdx);
                }
                x.jmp(end);
                x.bind(minus_one);
                if op == BinOp::Rem {
                    x.alu_rr(Alu::Xor, D, Rax, Rax);
                } else {
                    x.neg(w, Rax);
                }
                x.bind(end);
                let d = self.dst_g(v);
                self.a.mov_rr(w, d, Rax);
                self.done_g(v, d);
            }
        }
    }

    fn fbin(&mut self, v: V, ty: Ty, op: BinOp, a: V, b: V) {
        let p = fp(ty);
        if op == BinOp::Rem {
            // C's fmod, through rt.rs: a call, every register saved.
            let f = match p {
                Fp::S => crate::rt::frem as *const () as usize,
                Fp::D => crate::rt::drem as *const () as usize,
            };
            self.save_live(v);
            self.load_x(p, X15, b);
            self.load_x(p, Xmm(0), a);
            self.a.movaps(Xmm(1), X15);
            self.a.mov_ri(Q, Rax, f as i64);
            self.a.call_r(Rax);
            self.a.movaps(X15, Xmm(0));
            self.restore_live(v);
            let d = self.dst_x(v);
            if d != X15 {
                self.a.movaps(d, X15);
            }
            self.done_x(v, d);
            return;
        }
        let sse = match op {
            BinOp::Add => Sse::Add,
            BinOp::Sub => Sse::Sub,
            BinOp::Mul => Sse::Mul,
            _ => Sse::Div,
        };
        let d = self.dst_x(v);
        self.load_x(p, d, a);
        let xb = self.reg_x(p, b, X14);
        self.a.farith(sse, p, d, xb);
        self.done_x(v, d);
    }

    fn conv(&mut self, v: V, c: Conv, a: V) {
        match c {
            Conv::I2L => {
                let d = self.dst_g(v);
                let r = self.reg_g(D, a, Rax);
                self.a.sx32(d, r);
                self.done_g(v, d);
            }
            Conv::L2I => {
                let d = self.dst_g(v);
                self.load_g(D, d, a);
                self.done_g(v, d);
            }
            Conv::I2B | Conv::I2C | Conv::I2S => {
                let d = self.dst_g(v);
                let r = self.reg_g(D, a, Rax);
                match c {
                    Conv::I2B => self.a.sx8(d, r),
                    Conv::I2C => self.a.zx16(d, r),
                    _ => self.a.sx16(d, r),
                }
                self.done_g(v, d);
            }
            Conv::I2F | Conv::I2D | Conv::L2F | Conv::L2D => {
                let (w, p) = match c {
                    Conv::I2F => (D, Fp::S),
                    Conv::I2D => (D, Fp::D),
                    Conv::L2F => (Q, Fp::S),
                    _ => (Q, Fp::D),
                };
                let r = self.reg_g(w, a, Rax);
                let d = self.dst_x(v);
                // cvtsi2s* writes only the low part: clear the rest.
                self.a.xorps(d, d);
                self.a.cvt_i2f(p, d, w, r);
                self.done_x(v, d);
            }
            Conv::F2D | Conv::D2F => {
                let from = if c == Conv::F2D { Fp::S } else { Fp::D };
                let x = self.reg_x(from, a, X14);
                let d = self.dst_x(v);
                self.a.cvt_ff(from, d, x);
                self.done_x(v, d);
            }
            Conv::F2I | Conv::F2L | Conv::D2I | Conv::D2L => {
                // JVMS 6.5 f2i: NaN is 0, out of range saturates. The
                // instruction gives MIN for both; only then is it fixed.
                let (p, w) = match c {
                    Conv::F2I => (Fp::S, D),
                    Conv::F2L => (Fp::S, Q),
                    Conv::D2I => (Fp::D, D),
                    _ => (Fp::D, Q),
                };
                let x = self.reg_x(p, a, X14);
                let (end, nan) = (self.a.new_label(), self.a.new_label());
                let s = &mut self.a;
                s.cvt_f2i(p, w, Rax, x);
                if w == D {
                    s.alu_ri(Alu::Cmp, D, Rax, i32::MIN);
                } else {
                    s.mov_ri(Q, Rcx, i64::MIN);
                    s.alu_rr(Alu::Cmp, Q, Rax, Rcx);
                }
                s.jcc(Cond::Ne, end);
                s.ucomi(p, x, x);
                s.jcc(Cond::P, nan);
                s.xorps(X15, X15);
                s.ucomi(p, x, X15);
                s.jcc(Cond::Be, end); // negative: MIN is right
                if w == D {
                    s.mov_ri(D, Rax, i64::from(i32::MAX));
                } else {
                    s.mov_ri(Q, Rax, i64::MAX);
                }
                s.jmp(end);
                s.bind(nan);
                s.alu_rr(Alu::Xor, D, Rax, Rax);
                s.bind(end);
                let d = self.dst_g(v);
                self.a.mov_rr(w, d, Rax);
                self.done_g(v, d);
            }
        }
    }

    /// lcmp, fcmpl, fcmpg, dcmpl, dcmpg: eax = 1, 0 or -1.
    fn cmp3(&mut self, v: V, g: bool, a: V, b: V) {
        let ty = self.f.ty(a);
        let end = self.a.new_label();
        let (gt, lt) = if ty == Ty::J {
            self.load_g(Q, Rax, a);
            self.alu_v(Alu::Cmp, Q, Rax, b);
            (Cond::G, Cond::L)
        } else {
            let p = fp(ty);
            let xa = self.reg_x(p, a, X14);
            let xb = self.reg_x(p, b, X15);
            self.a.ucomi(p, xa, xb);
            self.a.mov_ri(D, Rax, if g { 1 } else { -1 });
            self.a.jcc(Cond::P, end);
            (Cond::A, Cond::B)
        };
        let x = &mut self.a;
        x.setcc(gt, Rcx);
        x.setcc(lt, Rdx);
        x.zx8(Rax, Rcx);
        x.zx8(Rdx, Rdx);
        x.alu_rr(Alu::Sub, D, Rax, Rdx);
        x.bind(end);
        let d = self.dst_g(v);
        self.a.mov_rr(D, d, Rax);
        self.done_g(v, d);
    }

    fn call(&mut self, v: V, kind: CallKind, args: &[V], s: S) {
        let f = self.f;
        let arg_slots: usize = args.iter().map(|x| f.ty(*x).slots()).sum();
        let ret = f.ty(v);
        let out = self.out;
        let site = self.site(
            Some(v),
            s,
            SiteKind::Call {
                out,
                arg_slots,
                ret,
            },
        );
        let st = &f.states[s as usize];
        let req = CallReq {
            kind,
            method: f.scopes[st.scope as usize].method,
            pc: st.pc,
            args: out,
            site,
        };
        let arg = self.env.call_site(&req);
        let mut k = out;
        for &x in args {
            let m = self.frame(k);
            self.store_to(m, x);
            k += f.ty(x).slots();
        }
        self.save_live(v);
        let failed = self.stub(site, None);
        let invalid = self.stub(site, Some(DONE));
        let a = &mut self.a;
        a.mov_rr(Q, Rdi, CTX);
        a.mov_ri(Q, Rsi, arg as i64);
        a.mov_ri(Q, Rax, self.h.call as i64);
        a.call_r(Rax);
        a.test_rr(D, Rax, Rax);
        a.jcc(Cond::Ne, failed);
        // Class loading during the call may have invalidated this code.
        a.mov_ri(Q, R11, self.invalid as i64);
        a.load_u8(R11, mem(R11, 0));
        a.test_rr(D, R11, R11);
        a.jcc(Cond::Ne, invalid);
        self.restore_live(v);
        if ret == Ty::V || self.at(v) == Where::Nowhere {
            return;
        }
        let m = self.frame(out);
        if ret.is_fp() {
            let d = self.dst_x(v);
            self.a.fload(fp(ret), d, m);
            self.done_x(v, d);
        } else {
            let d = self.dst_g(v);
            self.a.load(width(ret), d, m);
            self.done_g(v, d);
        }
    }

    fn intrinsic(&mut self, v: V, x: Intr, args: &[V], s: Option<S>) {
        match x {
            Intr::MinI | Intr::MaxI | Intr::MinJ | Intr::MaxJ => {
                let w = if matches!(x, Intr::MinI | Intr::MaxI) {
                    D
                } else {
                    Q
                };
                let d = self.dst_g(v);
                self.load_g(w, d, args[0]);
                let rb = self.reg_g(w, args[1], Rcx);
                self.a.alu_rr(Alu::Cmp, w, d, rb);
                let c = if matches!(x, Intr::MinI | Intr::MinJ) {
                    Cond::G
                } else {
                    Cond::L
                };
                self.a.cmov(c, w, d, rb);
                self.done_g(v, d);
            }
            Intr::AbsI | Intr::AbsJ => {
                // abs(MIN) is MIN, as Math.abs says.
                let w = if x == Intr::AbsI { D } else { Q };
                let d = self.dst_g(v);
                self.load_g(w, d, args[0]);
                self.a.mov_rr(w, Rcx, d);
                self.a.shift_ri(
                    Shift::Sar,
                    w,
                    Rcx,
                    if w == D { 31 } else { 63 },
                );
                self.a.alu_rr(Alu::Xor, w, d, Rcx);
                self.a.alu_rr(Alu::Sub, w, d, Rcx);
                self.done_g(v, d);
            }
            Intr::AbsD => {
                let xa = self.reg_x(Fp::D, args[0], X14);
                self.a.mov_rx(Q, Rax, xa);
                self.a.mov_ri(Q, Rcx, i64::MAX);
                self.a.alu_rr(Alu::And, Q, Rax, Rcx);
                let d = self.dst_x(v);
                self.a.mov_xr(Q, d, Rax);
                self.done_x(v, d);
            }
            Intr::Sqrt => {
                let xa = self.reg_x(Fp::D, args[0], X14);
                let d = self.dst_x(v);
                self.a.farith(Sse::Sqrt, Fp::D, d, xa);
                self.done_x(v, d);
            }
            Intr::BytesEqual => self.bytes_equal(v, args[0], args[1]),
            Intr::ArrayCopy => {
                let s = s.expect("arraycopy has a state");
                let site = self.site(Some(v), s, SiteKind::Gc);
                let l = self.stub(site, Some(BAIL));
                for (k, &x) in args.iter().enumerate() {
                    let m = self.frame(self.out + k);
                    self.store_to(m, x);
                }
                self.save_live(v);
                let tag = self.tag(site);
                let at = [Arg::I(self.out as i64)];
                self.call_helper(self.h.arraycopy, tag, &at);
                self.restore_live(v);
                self.a.test_rr(D, Rax, Rax);
                self.a.jcc(Cond::Ne, l);
            }
        }
    }

    /// Two byte arrays, the same length and bytes: eight at a time, then
    /// one at a time. Treated as a call, so every register is free.
    fn bytes_equal(&mut self, v: V, x: V, y: V) {
        self.save_live(v);
        self.load_g(D, Rax, x);
        self.load_g(D, Rdx, y);
        self.a.mov_rr(D, Rsi, Rax);
        self.a.mov_rr(D, Rdi, Rdx);
        let (no, yes, l8, l1, end) = (
            self.a.new_label(),
            self.a.new_label(),
            self.a.new_label(),
            self.a.new_label(),
            self.a.new_label(),
        );
        let a = &mut self.a;
        a.lea(Rsi, mem_index(HEAP, Rsi, 1, 0));
        a.lea(Rdi, mem_index(HEAP, Rdi, 1, 0));
        a.load(D, Rcx, mem(Rsi, 8));
        a.alu_rm(Alu::Cmp, D, Rcx, mem(Rdi, 8));
        a.jcc(Cond::Ne, no);
        a.alu_ri(Alu::Add, Q, Rsi, 12);
        a.alu_ri(Alu::Add, Q, Rdi, 12);
        a.bind(l8);
        a.alu_ri(Alu::Cmp, D, Rcx, 8);
        a.jcc(Cond::B, l1);
        a.load(Q, Rax, mem(Rsi, 0));
        a.alu_rm(Alu::Cmp, Q, Rax, mem(Rdi, 0));
        a.jcc(Cond::Ne, no);
        a.alu_ri(Alu::Add, Q, Rsi, 8);
        a.alu_ri(Alu::Add, Q, Rdi, 8);
        a.alu_ri(Alu::Sub, D, Rcx, 8);
        a.jmp(l8);
        a.bind(l1);
        a.test_rr(D, Rcx, Rcx);
        a.jcc(Cond::E, yes);
        a.load_u8(Rax, mem(Rsi, 0));
        a.load_u8(Rdx, mem(Rdi, 0));
        a.alu_rr(Alu::Cmp, D, Rax, Rdx);
        a.jcc(Cond::Ne, no);
        a.alu_ri(Alu::Add, Q, Rsi, 1);
        a.alu_ri(Alu::Add, Q, Rdi, 1);
        a.alu_ri(Alu::Sub, D, Rcx, 1);
        a.jmp(l1);
        a.bind(yes);
        a.mov_ri(D, Rax, 1);
        a.jmp(end);
        a.bind(no);
        a.alu_rr(Alu::Xor, D, Rax, Rax);
        a.bind(end);
        a.mov_rr(D, R11, Rax);
        self.restore_live(v);
        let d = self.dst_g(v);
        self.a.mov_rr(D, d, R11);
        self.done_g(v, d);
    }

    // Terminators.

    fn term(&mut self, b: B, next: Option<B>) -> Result<(), String> {
        let f = self.f;
        match f.term(b).clone() {
            Term::None => return Err(format!("B{b} has no end")),
            Term::Goto(s) => {
                self.phi_moves(b, s);
                if next != Some(s) {
                    let l = self.labels[s as usize];
                    self.a.jmp(l);
                }
            }
            Term::If {
                cmp,
                a,
                b: y,
                t,
                f: e,
            } => {
                self.edge_has_no_moves(b, t)?;
                self.edge_has_no_moves(b, e)?;
                let ty = f.ty(a);
                let w = width(ty);
                let (cmp, x, y) =
                    if f.konst(a).is_some() && f.konst(y).is_none() {
                        (cmp.swap(), y, a)
                    } else {
                        (cmp, a, y)
                    };
                let r = self.reg_g(w, x, Rax);
                self.alu_v(Alu::Cmp, w, r, y);
                let (lt, le) =
                    (self.labels[t as usize], self.labels[e as usize]);
                if next == Some(t) {
                    self.a.jcc(cond(cmp.negate()), le);
                } else {
                    self.a.jcc(cond(cmp), lt);
                    if next != Some(e) {
                        self.a.jmp(le);
                    }
                }
            }
            Term::Switch { v, cases, default } => {
                for s in f.term(b).succs() {
                    self.edge_has_no_moves(b, s)?;
                }
                self.load_g(D, Rax, v);
                for (k, s) in cases {
                    let l = self.labels[s as usize];
                    self.a.alu_ri(Alu::Cmp, D, Rax, k);
                    self.a.jcc(Cond::E, l);
                }
                if next != Some(default) {
                    let l = self.labels[default as usize];
                    self.a.jmp(l);
                }
            }
            Term::Return(v) => {
                if let Some(v) = v {
                    let m = self.frame(0);
                    self.store_to(m, v);
                }
                self.a.mov_ri(D, Rax, DONE as i64);
                self.a.jmp(self.epilogue);
            }
            Term::Leave(s) => {
                let site = self.site(None, s, SiteKind::Leave);
                let l = self.stub(site, Some(BAIL));
                self.a.jmp(l);
            }
        }
        Ok(())
    }

    fn edge_has_no_moves(&self, b: B, s: B) -> Result<(), String> {
        let has_phi = self.f.blocks[s as usize]
            .insts
            .first()
            .is_some_and(|&v| matches!(self.f.op(v), Op::Phi(_)));
        if has_phi {
            return Err(format!("critical edge B{b} -> B{s} not split"));
        }
        Ok(())
    }

    fn ml(&self, v: V) -> Option<Ml> {
        if let Some(c) = self.f.konst(v) {
            return Some(Ml::C(c));
        }
        match self.at(v) {
            Where::Gpr(r) => Some(Ml::G(r)),
            Where::Xmm(x) => Some(Ml::X(x)),
            Where::Slot(s) => {
                Some(Ml::S(8 * (self.s0 + usize::from(s)) as i32))
            }
            Where::Nowhere => None,
        }
    }

    /// The moves that phis of `s` need on the edge from `b`, done as a
    /// parallel move: no destination is written while a pending move
    /// still reads it; a cycle goes through rax.
    fn phi_moves(&mut self, b: B, s: B) {
        let f = self.f;
        let Some(k) = f.blocks[s as usize].preds.iter().position(|&p| p == b)
        else {
            return;
        };
        let mut moves: Vec<(Ml, Ml)> = Vec::new();
        for &p in &f.blocks[s as usize].insts {
            let Op::Phi(ins) = f.op(p) else { break };
            let (Some(dst), Some(src)) = (self.ml(p), self.ml(ins[k])) else {
                continue;
            };
            if src != dst {
                moves.push((src, dst));
            }
        }
        while !moves.is_empty() {
            let free = moves
                .iter()
                .position(|(_, d)| !moves.iter().any(|(s2, _)| s2 == d));
            match free {
                Some(i) => {
                    let (src, dst) = moves.remove(i);
                    self.mv(src, dst);
                }
                None => {
                    let src = moves[0].0;
                    self.mv(src, Ml::G(Rax));
                    for m in &mut moves {
                        if m.0 == src {
                            m.0 = Ml::G(Rax);
                        }
                    }
                }
            }
        }
    }

    fn mv(&mut self, src: Ml, dst: Ml) {
        let a = &mut self.a;
        let m = |o: i32| mem(LP, o);
        match (src, dst) {
            (Ml::G(x), Ml::G(y)) => a.mov_rr(Q, y, x),
            (Ml::G(x), Ml::X(y)) => a.mov_xr(Q, Xmm(y), x),
            (Ml::G(x), Ml::S(o)) => a.store(Q, m(o), x),
            (Ml::X(x), Ml::X(y)) => a.movaps(Xmm(y), Xmm(x)),
            (Ml::X(x), Ml::G(y)) => a.mov_rx(Q, y, Xmm(x)),
            (Ml::X(x), Ml::S(o)) => a.fstore(Fp::D, m(o), Xmm(x)),
            (Ml::S(o), Ml::G(y)) => a.load(Q, y, m(o)),
            (Ml::S(o), Ml::X(y)) => a.fload(Fp::D, Xmm(y), m(o)),
            (Ml::S(o), Ml::S(p)) => {
                a.load(Q, R11, m(o));
                a.store(Q, m(p), R11);
            }
            (Ml::C(c), Ml::G(y)) => a.mov_ri(Q, y, c as i64),
            (Ml::C(c), Ml::X(y)) => {
                a.mov_ri(Q, R11, c as i64);
                a.mov_xr(Q, Xmm(y), R11);
            }
            (Ml::C(c), Ml::S(o)) => {
                a.mov_ri(Q, R11, c as i64);
                a.store(Q, m(o), R11);
            }
            (_, Ml::C(_)) => unreachable!("a move into a constant"),
        }
    }
}

/// An argument for a helper: a value, or an immediate.
enum Arg {
    V(V, W),
    I(i64),
}
