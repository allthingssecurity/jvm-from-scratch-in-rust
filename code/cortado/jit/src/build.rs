//! From bytecode to SSA (chapter 17): abstract interpretation of each
//! method, block by block in reverse postorder, with a value in place of
//! every local and stack slot. The types come from the instructions
//! themselves (iload pushes an int, getfield the field's type), and at a
//! merge they follow the verifier's rule (JVMS 4.10.1.2): where two
//! paths bring different types, the slot is top, unusable. A block that
//! control reaches from more than one place, or from a back edge, starts
//! with a phi for every slot; phis that turn out to be trivial (all
//! inputs one value, or the phi itself) are removed afterwards, the
//! simple form of Braun et al.'s construction (CC 2013).
//!
//! Small methods are inlined as they are met: the callee's blocks are
//! built into the same graph, its arguments are the caller's values, and
//! its returns jump to a block that continues the caller. Each inlined
//! method is a **scope**; its frame states point to the caller's state
//! at the invoke, so one state describes the whole chain of interpreter
//! frames the code stands for at that point.
//!
//! Exception handlers are not compiled. Anything that would throw leaves
//! compiled code first (a check fails, the instruction is athrow), and
//! the interpreter throws and runs the handler.
use crate::Kind;
use crate::ir::*;
use crate::op;
use crate::opt::{Constant, MethodInfo, OptEnv, Options, Target};
use classfile::bytecode::{Instruction, Operand, decode};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A basic block of one method's bytecode.
struct Bb {
    start: usize,
    /// The pcs of its instructions.
    pcs: Vec<usize>,
    succs: Vec<usize>,
    preds: Vec<usize>,
}

/// The abstract frame while a block is interpreted: what each local and
/// stack slot holds, and the IR block instructions go to.
#[derive(Clone)]
struct Frame {
    locals: Vec<Slot>,
    stack: Vec<Slot>,
    cur: B,
}

/// A scope's way out: the block it returns from, and the value.
type Exit = (B, Option<V>);

/// What `step` did with an instruction.
enum Flow {
    Next,
    /// The block ended with a branch, a switch or a return.
    Ended,
    /// The block left compiled code: nothing after it runs.
    Left,
}

/// One method being built: its bytecode, its blocks, its place in the
/// chain of inlined scopes.
struct Sc<'a> {
    m: MethodId,
    info: &'a MethodInfo,
    scope: u32,
    caller: Option<S>,
    ins: &'a BTreeMap<usize, Instruction>,
    bb_at: HashMap<usize, usize>,
    start: Vec<Option<B>>,
    depth: usize,
    chain: Vec<MethodId>,
    returns: Vec<Exit>,
}

impl Sc<'_> {
    /// The IR block where the bytecode block at `pc` starts.
    fn target(&self, pc: usize) -> B {
        self.start[self.bb_at[&pc]].expect("a reachable target")
    }
}

pub struct Builder<'e> {
    env: &'e mut dyn OptEnv,
    o: Options,
    pub f: Func,
    /// Values non-null by definition: `this`, new objects, constants.
    pub nonnull: HashSet<V>,
    /// Phis whose inputs disagree on the type: top.
    conflicts: Vec<V>,
    /// Bytes of bytecode inlined so far, against the budget.
    inlined: usize,
    osr_frame: Option<Frame>,
    /// For -Xtrace:jit: what was inlined, and why not.
    pub notes: Vec<String>,
}

/// Decodes every instruction of `code`: the code array is a sequence
/// of instructions with no gaps (JVMS 4.9.1).
fn decode_all(code: &[u8]) -> Result<BTreeMap<usize, Instruction>, String> {
    let mut out = BTreeMap::new();
    let mut pc = 0;
    while pc < code.len() {
        let i = decode(code, pc).map_err(|e| format!("pc {pc}: {e:?}"))?;
        pc += i.len;
        out.insert(i.pc, i);
    }
    Ok(out)
}

fn ends_block(o: u8) -> bool {
    matches!(
        o,
        op::IFEQ..=op::RETURN | op::IFNULL | op::IFNONNULL | op::GOTO_W
    ) || o == op::ATHROW
}

fn falls_through(o: u8) -> bool {
    !matches!(
        o,
        op::GOTO | op::GOTO_W | op::TABLESWITCH | op::LOOKUPSWITCH | op::IRETURN
            ..=op::RETURN | op::ATHROW
    )
}

/// The basic blocks of a method and the reverse postorder of those
/// reachable from pc 0.
fn blocks(
    ins: &BTreeMap<usize, Instruction>,
) -> Result<(Vec<Bb>, Vec<usize>), String> {
    let mut leaders: Vec<usize> = vec![0];
    for i in ins.values() {
        if matches!(i.opcode, op::JSR | op::RET | op::JSR_W) {
            return Err("jsr/ret".into());
        }
        if ends_block(i.opcode) {
            leaders.extend(crate::flow::targets(i));
            leaders.push(i.pc + i.len);
        }
    }
    let end = ins.last_key_value().map_or(0, |(pc, i)| pc + i.len);
    leaders.sort_unstable();
    leaders.dedup();
    leaders.retain(|&l| l < end);
    if let Some(l) = leaders.iter().find(|l| !ins.contains_key(l)) {
        return Err(format!("a branch into the middle of pc {l}"));
    }
    let index: HashMap<usize, usize> =
        leaders.iter().enumerate().map(|(k, &l)| (l, k)).collect();
    let mut bbs: Vec<Bb> = Vec::new();
    for (k, &l) in leaders.iter().enumerate() {
        let stop = leaders.get(k + 1).copied().unwrap_or(end);
        let pcs: Vec<usize> = ins.range(l..stop).map(|(pc, _)| *pc).collect();
        let last = &ins[pcs.last().expect("a block has an instruction")];
        let mut succs: Vec<usize> = Vec::new();
        for t in crate::flow::targets(last) {
            let t = *index.get(&t).ok_or("a branch out of the code")?;
            if !succs.contains(&t) {
                succs.push(t);
            }
        }
        if falls_through(last.opcode) {
            let next = index.get(&stop).ok_or("control falls off the end")?;
            if !succs.contains(next) {
                succs.push(*next);
            }
        }
        bbs.push(Bb {
            start: l,
            pcs,
            succs,
            preds: Vec::new(),
        });
    }
    let mut seen = vec![false; bbs.len()];
    let mut post = Vec::new();
    let mut stack = vec![(0usize, 0usize)];
    seen[0] = true;
    while let Some((b, i)) = stack.pop() {
        if i < bbs[b].succs.len() {
            stack.push((b, i + 1));
            let s = bbs[b].succs[i];
            if !seen[s] {
                seen[s] = true;
                stack.push((s, 0));
            }
        } else {
            post.push(b);
        }
    }
    post.reverse();
    for &b in &post {
        for s in bbs[b].succs.clone() {
            bbs[s].preds.push(b);
        }
    }
    Ok((bbs, post))
}

fn local(i: &Instruction) -> usize {
    match i.operand {
        Operand::Local(n) | Operand::LocalConst(n, _) => usize::from(n),
        _ => unreachable!("a local instruction names a local"),
    }
}

fn cp_index(i: &Instruction) -> bool {
    matches!(i.operand, Operand::Cp(_) | Operand::CpByte(..))
}

/// The element kind of an array load or store, from its offset from
/// iaload or iastore (i l f d a b c s).
fn elem_kind(k: u8) -> Kind {
    match k {
        0 => Kind::Int,
        1 => Kind::Long,
        2 => Kind::Float,
        3 => Kind::Double,
        4 => Kind::Ref,
        5 => Kind::Byte,
        6 => Kind::Char,
        _ => Kind::Short,
    }
}

/// Stores value `v` of type `ty` in local `n`: a long or double also
/// takes n+1, and a value whose other half is overwritten becomes top.
fn put(locals: &mut [Slot], n: usize, v: V, ty: Ty) {
    if n > 0 && locals[n] == Slot::Hi {
        locals[n - 1] = Slot::Top;
    }
    let w = ty.slots();
    if let Some(Slot::Hi) = locals.get(n + w) {
        locals[n + w] = Slot::Top;
    }
    locals[n] = Slot::Val(v);
    if w == 2 {
        locals[n + 1] = Slot::Hi;
    }
}

fn push(fr: &mut Frame, v: V, ty: Ty) {
    fr.stack.push(Slot::Val(v));
    if ty.slots() == 2 {
        fr.stack.push(Slot::Hi);
    }
}

fn pop(fr: &mut Frame) -> Result<V, String> {
    let mut s = fr.stack.pop();
    if s == Some(Slot::Hi) {
        s = fr.stack.pop();
    }
    match s {
        Some(Slot::Val(v)) => Ok(v),
        _ => Err("the operand stack holds no value there".into()),
    }
}

/// The dup and swap family on raw slots: the top `n`, reloaded in
/// `order` (indexes from the deepest of the n), as the template JIT
/// does it.
fn shuffle(fr: &mut Frame, n: usize, order: &[usize]) -> Result<(), String> {
    if fr.stack.len() < n {
        return Err("stack underflow".into());
    }
    let top: Vec<Slot> = fr.stack.split_off(fr.stack.len() - n);
    fr.stack.extend(order.iter().map(|&k| top[k]));
    Ok(())
}

impl<'e> Builder<'e> {
    pub fn new(env: &'e mut dyn OptEnv, o: Options) -> Builder<'e> {
        Builder {
            env,
            o,
            f: Func::default(),
            nonnull: HashSet::new(),
            conflicts: Vec::new(),
            inlined: 0,
            osr_frame: None,
            notes: Vec::new(),
        }
    }

    /// Builds the graph for method `m` and whatever it inlines.
    pub fn build(mut self, m: MethodId) -> Result<(Func, Builder<'e>), String> {
        let info = self.env.method(m);
        let entry = self.f.new_block();
        self.f.entry = entry;
        let mut locals = vec![Slot::Top; info.max_locals];
        let mut n = 0;
        for (k, &ty) in info.params.iter().enumerate() {
            let v = self.f.push(entry, Op::Param(n as u16), ty);
            if k == 0 && !info.is_static {
                self.nonnull.insert(v);
            }
            if n + ty.slots() > locals.len() {
                return Err("parameters overflow the locals".into());
            }
            put(&mut locals, n, v, ty);
            n += ty.slots();
        }
        let exits = self.scope(m, &info, locals, None, entry, vec![m])?;
        for (b, v) in exits {
            self.f.set_term(b, Term::Return(v));
        }
        // An OSR entry needs the types at the loop header, which come from
        // the paths into it: if every one of them leaves compiled code,
        // there is no entry (and starting at pc 0 would run the method's
        // beginning twice).
        if self.o.osr_pc.is_some() && self.f.osr.is_none() {
            return Err("the OSR entry's loop is not reached".into());
        }
        self.finish()?;
        let f = std::mem::take(&mut self.f);
        Ok((f, self))
    }

    fn konst(&mut self, b: B, ty: Ty, bits: u64) -> V {
        self.f.push(b, Op::Const(bits), ty)
    }

    fn snapshot(&mut self, sc: &Sc, pc: usize, fr: &Frame) -> S {
        self.f.states.push(State {
            scope: sc.scope,
            pc: pc as u32,
            locals: fr.locals.clone(),
            stack: fr.stack.clone(),
            caller: sc.caller,
        });
        (self.f.states.len() - 1) as S
    }

    /// Builds one method's blocks, entered from block `from` with these
    /// locals; returns its returns. `caller` is the caller's state at
    /// the invoke, for an inlined method.
    fn scope(
        &mut self,
        m: MethodId,
        info: &MethodInfo,
        locals: Vec<Slot>,
        caller: Option<S>,
        from: B,
        chain: Vec<MethodId>,
    ) -> Result<Vec<Exit>, String> {
        let depth = chain.len() - 1;
        let scope = self.f.scopes.len() as u32;
        self.f.scopes.push(Scope {
            method: m,
            name: info.name.clone(),
            max_locals: info.max_locals,
            max_stack: info.max_stack,
            depth,
        });
        let ins = decode_all(&info.code)?;
        let (bbs, rpo) = blocks(&ins)?;
        let osr = if depth == 0 { self.o.osr_pc } else { None };
        let mut start: Vec<Option<B>> = vec![None; bbs.len()];
        for &b in &rpo {
            start[b] = Some(self.f.new_block());
        }
        let rpo_index: HashMap<usize, usize> =
            rpo.iter().enumerate().map(|(k, &b)| (b, k)).collect();
        let mut sc = Sc {
            m,
            info,
            scope,
            caller,
            ins: &ins,
            bb_at: bbs.iter().enumerate().map(|(k, b)| (b.start, k)).collect(),
            start,
            depth,
            chain,
            returns: Vec::new(),
        };
        let mut exits: Vec<Option<Frame>> = vec![None; bbs.len()];
        // Phis to fill: (bytecode block, slot in locals ++ stack, phi).
        let mut phis: Vec<(usize, usize, V)> = Vec::new();
        let entry_frame = Frame {
            locals,
            stack: Vec::new(),
            cur: from,
        };
        let b0 = sc.start[0].expect("block 0 is reachable");
        self.f.set_term(from, Term::Goto(b0));
        for &b in &rpo {
            let bb = &bbs[b];
            let ir = sc.start[b].expect("reachable");
            let me = rpo_index[&b];
            let header = bb.preds.iter().any(|p| rpo_index[p] >= me);
            self.f.blocks[ir as usize].loop_header = header;
            let mut done: Vec<&Frame> =
                bb.preds.iter().filter_map(|p| exits[*p].as_ref()).collect();
            if b == 0 {
                done.insert(0, &entry_frame);
            }
            let Some(first) = done.first() else {
                continue; // every way in left compiled code
            };
            let ways_in = bb.preds.len() + usize::from(b == 0);
            let osr_here = osr == Some(bb.start);
            let mut fr = (*first).clone();
            fr.cur = ir;
            if ways_in > 1 || header || osr_here {
                let n = fr.locals.len();
                let slots: Vec<Slot> =
                    fr.locals.iter().chain(fr.stack.iter()).copied().collect();
                for (k, s) in slots.iter().enumerate() {
                    if let Slot::Val(v) = *s {
                        let p = self.f.phi(ir, self.f.ty(v));
                        phis.push((b, k, p));
                        if k < n {
                            fr.locals[k] = Slot::Val(p);
                        } else {
                            fr.stack[k - n] = Slot::Val(p);
                        }
                    }
                }
            }
            if osr_here {
                if !fr.stack.is_empty() {
                    return Err("OSR where the stack is not empty".into());
                }
                self.osr_entry(&fr, bb.start as u32);
            }
            exits[b] = self.block(&mut sc, bb, fr)?;
        }
        // The phis' inputs: one per predecessor, in the order of the IR
        // block's predecessors.
        let mut by_exit: HashMap<B, Frame> = HashMap::new();
        for fr in exits.iter().flatten() {
            by_exit.insert(fr.cur, fr.clone());
        }
        by_exit.insert(from, entry_frame);
        if depth == 0
            && let Some(fr) = self.osr_frame.take()
        {
            by_exit.insert(fr.cur, fr);
        }
        for (b, k, p) in phis {
            let ir = sc.start[b].expect("reachable");
            let preds = self.f.blocks[ir as usize].preds.clone();
            let ty = self.f.ty(p);
            let mut inputs = Vec::new();
            let mut ok = true;
            for pb in preds {
                let fr =
                    by_exit.get(&pb).ok_or("a predecessor without a frame")?;
                let n = fr.locals.len();
                let s = if k < n {
                    fr.locals[k]
                } else {
                    fr.stack.get(k - n).copied().unwrap_or(Slot::Top)
                };
                match s {
                    Slot::Val(v) if self.f.ty(v) == ty => inputs.push(v),
                    _ => {
                        ok = false;
                        inputs.push(p);
                    }
                }
            }
            self.f.insts[p as usize].op = Op::Phi(inputs);
            if !ok {
                self.conflicts.push(p);
            }
        }
        Ok(sc.returns)
    }

    /// For an OSR compilation: a second entry, which reads the typed
    /// locals from the interpreter's frame and jumps into the loop.
    fn osr_entry(&mut self, fr: &Frame, pc: u32) {
        let ob = self.f.new_block();
        let mut locals = vec![Slot::Top; fr.locals.len()];
        for (k, s) in fr.locals.iter().enumerate() {
            if let Slot::Val(p) = *s {
                let ty = self.f.ty(p);
                let v = self.f.push(ob, Op::OsrLocal(k as u16), ty);
                put(&mut locals, k, v, ty);
            }
        }
        self.f.set_term(ob, Term::Goto(fr.cur));
        self.f.osr = Some((pc, ob));
        self.osr_frame = Some(Frame {
            locals,
            stack: Vec::new(),
            cur: ob,
        });
    }

    /// Interprets one bytecode block; returns its frame at the end, or
    /// None if it left compiled code or returned.
    fn block(
        &mut self,
        sc: &mut Sc,
        bb: &Bb,
        mut fr: Frame,
    ) -> Result<Option<Frame>, String> {
        for (k, &pc) in bb.pcs.iter().enumerate() {
            let i = &sc.ins[&pc];
            match self.step(sc, i, &mut fr)? {
                Flow::Next => {}
                Flow::Ended => return Ok(Some(fr)),
                Flow::Left => return Ok(None),
            }
            if k + 1 == bb.pcs.len() {
                let next = sc.target(pc + i.len);
                self.f.set_term(fr.cur, Term::Goto(next));
                return Ok(Some(fr));
            }
        }
        unreachable!("a block ends with its last instruction")
    }

    fn leave(&mut self, fr: &Frame, st: S) -> Flow {
        self.f.set_term(fr.cur, Term::Leave(st));
        Flow::Left
    }

    fn null_check(&mut self, fr: &Frame, v: V, st: S) {
        if !self.nonnull.contains(&v) {
            self.f.push(fr.cur, Op::NullCheck(v, st), Ty::V);
        }
    }

    fn bin(&mut self, fr: &mut Frame, op: BinOp, ty: Ty) -> Result<(), String> {
        let b = pop(fr)?;
        let a = pop(fr)?;
        let v = self.f.push(fr.cur, Op::Bin(op, a, b), ty);
        push(fr, v, ty);
        Ok(())
    }

    fn conv(&mut self, fr: &mut Frame, c: Conv, ty: Ty) -> Result<(), String> {
        let a = pop(fr)?;
        let v = self.f.push(fr.cur, Op::Conv(c, a), ty);
        push(fr, v, ty);
        Ok(())
    }

    /// A conditional branch on `a cmp b`, or a backward one with a
    /// safepoint poll first.
    fn branch(
        &mut self,
        sc: &Sc,
        i: &Instruction,
        fr: &mut Frame,
        cmp: Cmp,
        a: V,
        b: V,
    ) -> Flow {
        let ts = crate::flow::targets(i);
        let t = sc.target(ts[0]);
        let f = sc.target(i.pc + i.len);
        self.f.set_term(fr.cur, Term::If { cmp, a, b, t, f });
        Flow::Ended
    }

    /// A safepoint poll before a backward branch, where chapter 16's
    /// template code polls too: the state is the one before the branch,
    /// so the interpreter can take over.
    fn poll_if_backward(&mut self, sc: &Sc, i: &Instruction, fr: &Frame) {
        let back = crate::flow::targets(i).iter().any(|&t| t <= i.pc);
        if back {
            let st = self.snapshot(sc, i.pc, fr);
            self.f.push(fr.cur, Op::Poll(st), Ty::V);
        }
    }

    /// One instruction.
    fn step(
        &mut self,
        sc: &mut Sc,
        i: &Instruction,
        fr: &mut Frame,
    ) -> Result<Flow, String> {
        let o = i.opcode;
        let pc = i.pc;
        let cur = fr.cur;
        match o {
            op::NOP => {}
            op::ACONST_NULL => {
                let v = self.konst(cur, Ty::A, 0);
                push(fr, v, Ty::A);
            }
            op::ICONST_M1..=op::ICONST_5 => {
                let c = i32::from(o) - i32::from(op::ICONST_0);
                let v = self.konst(cur, Ty::I, u64::from(c as u32));
                push(fr, v, Ty::I);
            }
            op::LCONST_0 | op::LCONST_1 => {
                let v = self.konst(cur, Ty::J, u64::from(o - op::LCONST_0));
                push(fr, v, Ty::J);
            }
            op::FCONST_0..=op::FCONST_2 => {
                let bits = f32::from(o - op::FCONST_0).to_bits();
                let v = self.konst(cur, Ty::F, u64::from(bits));
                push(fr, v, Ty::F);
            }
            op::DCONST_0 | op::DCONST_1 => {
                let bits = f64::from(o - op::DCONST_0).to_bits();
                let v = self.konst(cur, Ty::D, bits);
                push(fr, v, Ty::D);
            }
            op::BIPUSH | op::SIPUSH => {
                let Operand::Int(c) = i.operand else {
                    unreachable!()
                };
                let v = self.konst(cur, Ty::I, u64::from(c as u32));
                push(fr, v, Ty::I);
            }
            op::LDC | op::LDC_W | op::LDC2_W => {
                let st = self.snapshot(sc, pc, fr);
                match self.env.constant(sc.m, pc) {
                    Some(Constant::Int(c)) => {
                        let v = self.konst(cur, Ty::I, u64::from(c as u32));
                        push(fr, v, Ty::I);
                    }
                    Some(Constant::Float(c)) => {
                        let v = self.konst(cur, Ty::F, u64::from(c.to_bits()));
                        push(fr, v, Ty::F);
                    }
                    Some(Constant::Long(c)) => {
                        let v = self.konst(cur, Ty::J, c as u64);
                        push(fr, v, Ty::J);
                    }
                    Some(Constant::Double(c)) => {
                        let v = self.konst(cur, Ty::D, c.to_bits());
                        push(fr, v, Ty::D);
                    }
                    Some(Constant::Cell(addr)) => {
                        let v =
                            self.f.push(cur, Op::LoadCell(addr as u64), Ty::A);
                        self.nonnull.insert(v);
                        push(fr, v, Ty::A);
                    }
                    None => return Ok(self.leave(fr, st)),
                }
            }
            op::ILOAD..=op::ALOAD | op::ILOAD_0..=op::ALOAD_3 => {
                let n = if o <= op::ALOAD {
                    local(i)
                } else {
                    usize::from((o - op::ILOAD_0) % 4)
                };
                let Some(Slot::Val(v)) = fr.locals.get(n).copied() else {
                    return Err(format!("pc {pc}: local {n} holds no value"));
                };
                push(fr, v, self.f.ty(v));
            }
            op::ISTORE..=op::ASTORE | op::ISTORE_0..=op::ASTORE_3 => {
                let n = if o <= op::ASTORE {
                    local(i)
                } else {
                    usize::from((o - op::ISTORE_0) % 4)
                };
                let v = pop(fr)?;
                let ty = self.f.ty(v);
                if n + ty.slots() > fr.locals.len() {
                    return Err(format!("pc {pc}: store past the locals"));
                }
                put(&mut fr.locals, n, v, ty);
            }
            op::IINC => {
                let Operand::LocalConst(n, c) = i.operand else {
                    unreachable!()
                };
                let n = usize::from(n);
                let Some(Slot::Val(v)) = fr.locals.get(n).copied() else {
                    return Err(format!("pc {pc}: iinc of an empty local"));
                };
                let c = self.konst(cur, Ty::I, u64::from(i32::from(c) as u32));
                let r = self.f.push(cur, Op::Bin(BinOp::Add, v, c), Ty::I);
                put(&mut fr.locals, n, r, Ty::I);
            }
            op::POP => {
                fr.stack.pop();
            }
            op::POP2 => {
                fr.stack.pop();
                fr.stack.pop();
            }
            op::DUP => shuffle(fr, 1, &[0, 0])?,
            op::DUP_X1 => shuffle(fr, 2, &[1, 0, 1])?,
            op::DUP_X2 => shuffle(fr, 3, &[2, 0, 1, 2])?,
            op::DUP2 => shuffle(fr, 2, &[0, 1, 0, 1])?,
            op::DUP2_X1 => shuffle(fr, 3, &[1, 2, 0, 1, 2])?,
            op::DUP2_X2 => shuffle(fr, 4, &[2, 3, 0, 1, 2, 3])?,
            op::SWAP => shuffle(fr, 2, &[1, 0])?,

            op::IADD..=op::DREM => {
                let k = o - op::IADD;
                let ty = [Ty::I, Ty::J, Ty::F, Ty::D][usize::from(k % 4)];
                let bop = [
                    BinOp::Add,
                    BinOp::Sub,
                    BinOp::Mul,
                    BinOp::Div,
                    BinOp::Rem,
                ][usize::from(k / 4)];
                if matches!(bop, BinOp::Div | BinOp::Rem) && !ty.is_fp() {
                    let st = self.snapshot(sc, pc, fr);
                    let d = match fr.stack.last() {
                        Some(Slot::Hi) => fr.stack[fr.stack.len() - 2],
                        s => *s.ok_or("stack underflow")?,
                    };
                    if let Slot::Val(d) = d
                        && self.f.konst(d).is_none_or(|c| c == 0)
                    {
                        self.f.push(cur, Op::ZeroCheck(d, st), Ty::V);
                    }
                }
                self.bin(fr, bop, ty)?;
            }
            op::INEG..=op::DNEG => {
                let ty =
                    [Ty::I, Ty::J, Ty::F, Ty::D][usize::from(o - op::INEG)];
                let a = pop(fr)?;
                let v = self.f.push(cur, Op::Neg(a), ty);
                push(fr, v, ty);
            }
            op::ISHL..=op::LUSHR => {
                let k = o - op::ISHL;
                let ty = if k.is_multiple_of(2) { Ty::I } else { Ty::J };
                let bop =
                    [BinOp::Shl, BinOp::Shr, BinOp::Ushr][usize::from(k / 2)];
                self.bin(fr, bop, ty)?;
            }
            op::IAND..=op::LXOR => {
                let k = o - op::IAND;
                let ty = if k.is_multiple_of(2) { Ty::I } else { Ty::J };
                let bop =
                    [BinOp::And, BinOp::Or, BinOp::Xor][usize::from(k / 2)];
                self.bin(fr, bop, ty)?;
            }
            op::I2L => self.conv(fr, Conv::I2L, Ty::J)?,
            op::I2F => self.conv(fr, Conv::I2F, Ty::F)?,
            op::I2D => self.conv(fr, Conv::I2D, Ty::D)?,
            op::L2I => self.conv(fr, Conv::L2I, Ty::I)?,
            op::L2F => self.conv(fr, Conv::L2F, Ty::F)?,
            op::L2D => self.conv(fr, Conv::L2D, Ty::D)?,
            op::F2I => self.conv(fr, Conv::F2I, Ty::I)?,
            op::F2L => self.conv(fr, Conv::F2L, Ty::J)?,
            op::F2D => self.conv(fr, Conv::F2D, Ty::D)?,
            op::D2I => self.conv(fr, Conv::D2I, Ty::I)?,
            op::D2L => self.conv(fr, Conv::D2L, Ty::J)?,
            op::D2F => self.conv(fr, Conv::D2F, Ty::F)?,
            op::I2B => self.conv(fr, Conv::I2B, Ty::I)?,
            op::I2C => self.conv(fr, Conv::I2C, Ty::I)?,
            op::I2S => self.conv(fr, Conv::I2S, Ty::I)?,
            op::LCMP | op::FCMPL | op::FCMPG | op::DCMPL | op::DCMPG => {
                let b = pop(fr)?;
                let a = pop(fr)?;
                let g = matches!(o, op::FCMPG | op::DCMPG);
                let v = self.f.push(cur, Op::Cmp3 { g, a, b }, Ty::I);
                push(fr, v, Ty::I);
            }
            op::IFEQ..=op::IFLE | op::IFNULL | op::IFNONNULL => {
                self.poll_if_backward(sc, i, fr);
                let v = pop(fr)?;
                let cmp = match o {
                    op::IFEQ | op::IFNULL => Cmp::Eq,
                    op::IFNE | op::IFNONNULL => Cmp::Ne,
                    op::IFLT => Cmp::Lt,
                    op::IFGE => Cmp::Ge,
                    op::IFGT => Cmp::Gt,
                    _ => Cmp::Le,
                };
                // lcmp; ifxx compares the longs themselves (C1 does too).
                if let Op::Cmp3 { a, b, .. } = *self.f.op(v)
                    && self.f.ty(a) == Ty::J
                {
                    return Ok(self.branch(sc, i, fr, cmp, a, b));
                }
                let ty = self.f.ty(v);
                let z = self.konst(fr.cur, ty, 0);
                return Ok(self.branch(sc, i, fr, cmp, v, z));
            }
            op::IF_ICMPEQ..=op::IF_ACMPNE => {
                self.poll_if_backward(sc, i, fr);
                let b = pop(fr)?;
                let a = pop(fr)?;
                let cmp = match o {
                    op::IF_ICMPEQ | op::IF_ACMPEQ => Cmp::Eq,
                    op::IF_ICMPNE | op::IF_ACMPNE => Cmp::Ne,
                    op::IF_ICMPLT => Cmp::Lt,
                    op::IF_ICMPGE => Cmp::Ge,
                    op::IF_ICMPGT => Cmp::Gt,
                    _ => Cmp::Le,
                };
                return Ok(self.branch(sc, i, fr, cmp, a, b));
            }
            op::GOTO | op::GOTO_W => {
                self.poll_if_backward(sc, i, fr);
                let t = sc.target(crate::flow::targets(i)[0]);
                self.f.set_term(fr.cur, Term::Goto(t));
                return Ok(Flow::Ended);
            }
            op::TABLESWITCH | op::LOOKUPSWITCH => {
                self.poll_if_backward(sc, i, fr);
                let v = pop(fr)?;
                let at = |off: i32| pc.wrapping_add_signed(off as isize);
                let (default, cases): (i32, Vec<(i32, i32)>) = match &i.operand
                {
                    Operand::TableSwitch {
                        default,
                        low,
                        offsets,
                        ..
                    } => (
                        *default,
                        offsets
                            .iter()
                            .enumerate()
                            .map(|(k, &off)| (low.wrapping_add(k as i32), off))
                            .collect(),
                    ),
                    Operand::LookupSwitch { default, pairs } => {
                        (*default, pairs.clone())
                    }
                    _ => unreachable!("a switch has its table"),
                };
                let cases = cases
                    .into_iter()
                    .map(|(k, off)| (k, sc.target(at(off))))
                    .collect();
                let default = sc.target(at(default));
                self.f.set_term(fr.cur, Term::Switch { v, cases, default });
                return Ok(Flow::Ended);
            }
            op::IRETURN..=op::RETURN => {
                let v = if o == op::RETURN {
                    None
                } else {
                    Some(pop(fr)?)
                };
                if sc.depth == 0 {
                    let mut before = fr.clone();
                    if let Some(v) = v {
                        push(&mut before, v, self.f.ty(v));
                    }
                    let st = self.snapshot(sc, pc, &before);
                    self.f.push(fr.cur, Op::Poll(st), Ty::V);
                }
                sc.returns.push((fr.cur, v));
                return Ok(Flow::Left);
            }
            op::GETSTATIC..=op::PUTFIELD => return self.field(sc, i, fr),
            op::INVOKEVIRTUAL..=op::INVOKEINTERFACE => {
                return self.invoke(sc, i, fr);
            }
            op::INVOKEDYNAMIC | op::MULTIANEWARRAY | op::ATHROW => {
                let st = self.snapshot(sc, pc, fr);
                return Ok(self.leave(fr, st));
            }
            op::NEW => {
                let st = self.snapshot(sc, pc, fr);
                let Some(class) = self.env.class(sc.m, pc) else {
                    return Ok(self.leave(fr, st));
                };
                let v = self.f.push(cur, Op::New { class, state: st }, Ty::A);
                self.nonnull.insert(v);
                push(fr, v, Ty::A);
            }
            op::NEWARRAY | op::ANEWARRAY => {
                let st = self.snapshot(sc, pc, fr);
                let Some(class) = self.env.class(sc.m, pc) else {
                    return Ok(self.leave(fr, st));
                };
                let len = pop(fr)?;
                let op = Op::NewArray {
                    class,
                    len,
                    state: st,
                };
                let v = self.f.push(cur, op, Ty::A);
                self.nonnull.insert(v);
                push(fr, v, Ty::A);
            }
            op::ARRAYLENGTH => {
                let st = self.snapshot(sc, pc, fr);
                let a = pop(fr)?;
                self.null_check(fr, a, st);
                let v = self.f.push(cur, Op::ArrayLength(a), Ty::I);
                push(fr, v, Ty::I);
            }
            op::IALOAD..=op::SALOAD => {
                let st = self.snapshot(sc, pc, fr);
                let kind = elem_kind(o - op::IALOAD);
                let idx = pop(fr)?;
                let arr = pop(fr)?;
                self.null_check(fr, arr, st);
                let bc = Op::BoundsCheck {
                    arr,
                    idx,
                    state: st,
                };
                self.f.push(cur, bc, Ty::V);
                let ty = Ty::of_kind(kind);
                let v = self.f.push(cur, Op::LoadElem { arr, idx, kind }, ty);
                push(fr, v, ty);
            }
            op::IASTORE..=op::SASTORE => {
                let st = self.snapshot(sc, pc, fr);
                let kind = elem_kind(o - op::IASTORE);
                let val = pop(fr)?;
                let idx = pop(fr)?;
                let arr = pop(fr)?;
                let booleans = if o == op::BASTORE {
                    match self.env.boolean_array() {
                        Some(id) => Some(id),
                        None => return Ok(self.leave(fr, st)),
                    }
                } else {
                    None
                };
                self.null_check(fr, arr, st);
                let bc = Op::BoundsCheck {
                    arr,
                    idx,
                    state: st,
                };
                self.f.push(cur, bc, Ty::V);
                if o == op::AASTORE && self.f.konst(val) != Some(0) {
                    let sc_op = Op::StoreCheck {
                        arr,
                        val,
                        state: st,
                    };
                    self.f.push(cur, sc_op, Ty::V);
                }
                let op = Op::StoreElem {
                    arr,
                    idx,
                    val,
                    kind,
                    booleans,
                };
                self.f.push(cur, op, Ty::V);
            }
            op::CHECKCAST | op::INSTANCEOF => {
                let st = self.snapshot(sc, pc, fr);
                let Some(class) = self.env.class(sc.m, pc) else {
                    return Ok(self.leave(fr, st));
                };
                let obj = pop(fr)?;
                if o == op::CHECKCAST {
                    if self.f.konst(obj) != Some(0) {
                        let op = Op::CheckCast {
                            obj,
                            class,
                            state: st,
                        };
                        self.f.push(cur, op, Ty::V);
                    }
                    push(fr, obj, Ty::A);
                } else {
                    let op = Op::InstanceOf { obj, class };
                    let v = self.f.push(cur, op, Ty::I);
                    push(fr, v, Ty::I);
                }
            }
            // Chapter 15's locks, through the VM: a lock that is free or
            // this thread's already is taken (or released) there; any
            // other case leaves, and the interpreter waits for it.
            op::MONITORENTER | op::MONITOREXIT => {
                let st = self.snapshot(sc, pc, fr);
                let obj = pop(fr)?;
                self.null_check(fr, obj, st);
                let enter = o == op::MONITORENTER;
                let m = Op::Monitor {
                    obj,
                    enter,
                    state: st,
                };
                self.f.push(fr.cur, m, Ty::V);
            }
            _ => return Err(format!("pc {pc}: opcode {o:#04x}")),
        }
        Ok(Flow::Next)
    }

    fn field(
        &mut self,
        sc: &mut Sc,
        i: &Instruction,
        fr: &mut Frame,
    ) -> Result<Flow, String> {
        let st = self.snapshot(sc, i.pc, fr);
        let cur = fr.cur;
        let Some(f) = self.env.field(sc.m, i.pc).filter(|_| cp_index(i)) else {
            return Ok(self.leave(fr, st));
        };
        let ty = Ty::of_kind(f.kind);
        let (off, kind, vol) = (f.offset, f.kind, f.volatile);
        match (i.opcode, f.statics) {
            (op::GETSTATIC, Some(cell)) => {
                let cell = cell as u64;
                let op = Op::GetStatic {
                    cell,
                    off,
                    kind,
                    vol,
                };
                let v = self.f.push(cur, op, ty);
                push(fr, v, ty);
            }
            (op::PUTSTATIC, Some(cell)) => {
                let cell = cell as u64;
                let val = pop(fr)?;
                let op = Op::PutStatic {
                    cell,
                    off,
                    kind,
                    val,
                    vol,
                };
                self.f.push(cur, op, Ty::V);
            }
            (op::GETFIELD, None) => {
                let obj = pop(fr)?;
                self.null_check(fr, obj, st);
                let op = Op::GetField {
                    obj,
                    off,
                    kind,
                    vol,
                };
                let v = self.f.push(cur, op, ty);
                push(fr, v, ty);
            }
            (op::PUTFIELD, None) => {
                let val = pop(fr)?;
                let obj = pop(fr)?;
                self.null_check(fr, obj, st);
                let op = Op::PutField {
                    obj,
                    off,
                    kind,
                    val,
                    vol,
                };
                self.f.push(cur, op, Ty::V);
            }
            _ => return Ok(self.leave(fr, st)),
        }
        Ok(Flow::Next)
    }

    fn invoke(
        &mut self,
        sc: &mut Sc,
        i: &Instruction,
        fr: &mut Frame,
    ) -> Result<Flow, String> {
        let pc = i.pc;
        let st = self.snapshot(sc, pc, fr);
        let Some(inv) = self.env.invoke(sc.m, pc) else {
            return Ok(self.leave(fr, st));
        };
        let mut args = Vec::new();
        for _ in 0..inv.args.len() {
            args.push(pop(fr)?);
        }
        args.reverse();
        let ret = inv.ret;
        let (target, dep, this) = match inv.target {
            Target::Unsupported => return Ok(self.leave(fr, st)),
            // Chapter 18: a few instructions instead of a call.
            Target::Intrinsic(x) => {
                let state = match x {
                    Intr::BytesEqual => {
                        self.null_check(fr, args[0], st);
                        self.null_check(fr, args[1], st);
                        None
                    }
                    Intr::ArrayCopy => Some(st),
                    _ => None,
                };
                let v = self.f.push(fr.cur, Op::Intrinsic(x, args, state), ret);
                if ret != Ty::V {
                    push(fr, v, ret);
                }
                return Ok(Flow::Next);
            }
            Target::Static(t) => (t, None, false),
            Target::Special(t) => (t, None, true),
            Target::Virtual {
                unique: Some((t, dep)),
                ..
            } => (t, Some(dep), true),
            Target::Virtual { index, .. } => {
                let kind = CallKind::Virtual(index);
                return self.call(fr, kind, args, ret, st);
            }
            Target::Interface => {
                return self.call(fr, CallKind::Interface, args, ret, st);
            }
        };
        if let Some(dep) = dep {
            self.f.deps.push(dep);
        }
        let callee = self.env.method(target);
        if let Err(why) = self.may_inline(sc, target, &callee) {
            self.notes.push(format!(
                "{}{} @ {pc}: {} not inlined ({why})",
                "  ".repeat(sc.depth),
                sc.info.name,
                callee.name
            ));
            return self.call(fr, CallKind::Direct(target), args, ret, st);
        }
        self.notes.push(format!(
            "{}{} @ {pc}: inlined {} ({} bytes){}",
            "  ".repeat(sc.depth),
            sc.info.name,
            callee.name,
            callee.code.len(),
            if dep.is_some() {
                ", by class hierarchy"
            } else {
                ""
            }
        ));
        if this {
            // Not added to `nonnull`: that set is for values non-null by
            // their definition, and the check itself would go.
            self.null_check(fr, args[0], st);
        }
        self.inlined += callee.code.len();
        let below = self.snapshot(sc, pc, fr);
        let mut locals = vec![Slot::Top; callee.max_locals];
        let mut n = 0;
        for &a in &args {
            let ty = self.f.ty(a);
            if n + ty.slots() > locals.len() {
                return Err("arguments overflow the callee's locals".into());
            }
            put(&mut locals, n, a, ty);
            n += ty.slots();
        }
        let mut chain = sc.chain.clone();
        chain.push(target);
        let exits =
            self.scope(target, &callee, locals, Some(below), fr.cur, chain)?;
        let cont = self.f.new_block();
        let mut vals = Vec::new();
        for (b, v) in exits {
            self.f.set_term(b, Term::Goto(cont));
            if let Some(v) = v {
                vals.push(v);
            }
        }
        fr.cur = cont;
        if ret != Ty::V {
            let v = match vals.as_slice() {
                [] => self.konst(cont, ret, 0), // it never returns
                [v] => *v,
                _ => {
                    let p = self.f.phi(cont, ret);
                    self.f.insts[p as usize].op = Op::Phi(vals);
                    p
                }
            };
            push(fr, v, ret);
        }
        Ok(Flow::Next)
    }

    fn call(
        &mut self,
        fr: &mut Frame,
        kind: CallKind,
        args: Vec<V>,
        ret: Ty,
        st: S,
    ) -> Result<Flow, String> {
        let op = Op::Call {
            kind,
            args,
            state: st,
        };
        let v = self.f.push(fr.cur, op, ret);
        if ret != Ty::V {
            push(fr, v, ret);
        }
        Ok(Flow::Next)
    }

    /// HotSpot's rules, simplified (InlineTree::should_inline): small
    /// (MaxInlineSize, 35 bytes), not too deep (MaxInlineLevel), not
    /// recursive beyond one level, within a budget for the whole
    /// compilation.
    fn may_inline(
        &self,
        sc: &Sc,
        target: MethodId,
        callee: &MethodInfo,
    ) -> Result<(), &'static str> {
        if !callee.inline {
            return Err("not inlinable");
        }
        if callee.code.len() > self.o.max_inline_size {
            return Err("too big");
        }
        if sc.depth + 1 > self.o.max_inline_depth {
            return Err("too deep");
        }
        // HotSpot's MaxRecursiveInlineLevel: a method inlines itself at
        // most once.
        if sc.chain.iter().filter(|&&m| m == target).count() > 1 {
            return Err("recursive");
        }
        if self.inlined + callee.code.len() > self.o.inline_budget {
            return Err("budget spent");
        }
        Ok(())
    }

    /// After the last block: phis that merge different types are top,
    /// trivial phis go, and the blocks no one reaches go too.
    fn finish(&mut self) -> Result<(), String> {
        // Top spreads to every phi that uses a top phi.
        let mut dead: HashSet<V> = self.conflicts.iter().copied().collect();
        loop {
            let mut grew = false;
            for (v, inst) in self.f.insts.iter().enumerate() {
                let v = v as V;
                if let Op::Phi(ins) = &inst.op
                    && !dead.contains(&v)
                    && ins.iter().any(|x| dead.contains(x))
                {
                    dead.insert(v);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        // Trivial phis: replaced by their one input, until none is left.
        let n = self.f.insts.len();
        let mut repl: Vec<V> = (0..n as V).collect();
        fn find(r: &mut [V], v: V) -> V {
            let mut x = v;
            while r[x as usize] != x {
                x = r[x as usize];
            }
            r[v as usize] = x;
            x
        }
        loop {
            let mut changed = false;
            for v in 0..n as V {
                if dead.contains(&v) || find(&mut repl, v) != v {
                    continue;
                }
                let Op::Phi(ins) = &self.f.insts[v as usize].op else {
                    continue;
                };
                let ins: Vec<V> = ins.clone();
                let mut one = None;
                let mut trivial = true;
                for x in ins {
                    let x = find(&mut repl, x);
                    if x == v || Some(x) == one {
                        continue;
                    }
                    if one.is_some() {
                        trivial = false;
                        break;
                    }
                    one = Some(x);
                }
                if trivial && let Some(x) = one {
                    repl[v as usize] = x;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let map: Vec<V> = (0..n as V).map(|v| find(&mut repl, v)).collect();
        let r = |v: &mut V| *v = map[*v as usize];
        for inst in &mut self.f.insts {
            rewrite(&mut inst.op, r);
        }
        for b in &mut self.f.blocks {
            if let Some(t) = &mut b.term {
                match t {
                    Term::If { a, b, .. } => {
                        r(a);
                        r(b);
                    }
                    Term::Switch { v, .. } => r(v),
                    Term::Return(Some(v)) => r(v),
                    _ => {}
                }
            }
            b.insts.retain(|&v| map[v as usize] == v);
        }
        for st in &mut self.f.states {
            for s in st.locals.iter_mut().chain(st.stack.iter_mut()) {
                if let Slot::Val(v) = s {
                    let x = map[*v as usize];
                    *s = if dead.contains(&x) {
                        Slot::Top
                    } else {
                        Slot::Val(x)
                    };
                }
            }
        }
        self.nonnull = self.nonnull.iter().map(|v| map[*v as usize]).collect();
        // A top value used by anything but a state or another top phi is
        // a method the verifier would reject.
        let live = self.f.rpo();
        for &b in &live {
            for &v in &self.f.blocks[b as usize].insts {
                let op = &self.f.insts[v as usize].op;
                if matches!(op, Op::Phi(_)) && dead.contains(&v) {
                    continue;
                }
                if Func::operands(op).iter().any(|x| dead.contains(x)) {
                    return Err(format!("v{v} uses a value of no one type"));
                }
            }
        }
        for b in 0..self.f.blocks.len() as B {
            let blk = &mut self.f.blocks[b as usize];
            blk.insts.retain(|v| !dead.contains(v));
        }
        crate::passes::remove_unreachable(&mut self.f);
        Ok(())
    }
}

/// Applies `r` to every value an instruction reads.
pub fn rewrite(op: &mut Op, r: impl Fn(&mut V)) {
    match op {
        Op::Param(_)
        | Op::OsrLocal(_)
        | Op::Const(_)
        | Op::LoadCell(_)
        | Op::GetStatic { .. }
        | Op::New { .. }
        | Op::Poll(_) => {}
        Op::Phi(v) | Op::Call { args: v, .. } | Op::Intrinsic(_, v, _) => {
            v.iter_mut().for_each(r)
        }
        Op::Bin(_, a, b) | Op::Cmp3 { a, b, .. } => {
            r(a);
            r(b);
        }
        Op::Neg(a) | Op::Conv(_, a) | Op::ArrayLength(a) => r(a),
        Op::NullCheck(a, _) | Op::ZeroCheck(a, _) => r(a),
        Op::BoundsCheck { arr, idx, .. } | Op::LoadElem { arr, idx, .. } => {
            r(arr);
            r(idx);
        }
        Op::GetField { obj, .. } => r(obj),
        Op::PutField { obj, val, .. } => {
            r(obj);
            r(val);
        }
        Op::PutStatic { val, .. } => r(val),
        Op::StoreElem { arr, idx, val, .. } => {
            r(arr);
            r(idx);
            r(val);
        }
        Op::StoreCheck { arr, val, .. } => {
            r(arr);
            r(val);
        }
        Op::NewArray { len, .. } => r(len),
        Op::CheckCast { obj, .. }
        | Op::InstanceOf { obj, .. }
        | Op::Monitor { obj, .. } => r(obj),
    }
}
