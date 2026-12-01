//! The optimizing JIT's intermediate representation (chapter 17): a
//! control-flow graph of basic blocks whose instructions are in SSA form.
//! Every value is defined once, by the instruction that computes it, and
//! named by that instruction's number; where control merges, a phi picks
//! the value that came in on each edge. HotSpot's C1 uses the same shape
//! (its HIR); C2 uses a "sea of nodes" with no blocks until scheduling
//! (Click and Paleczny 1995).
//!
//! The operand stack and the local variables are gone: the builder
//! (build.rs) interprets the bytecode abstractly and turns each slot into
//! the value it holds. They come back in one place only, the **frame
//! states**: at every instruction that may leave compiled code (a call,
//! an allocation, a check that may fail), a state says which value each
//! local and stack slot of the interpreter's frame held, for every method
//! inlined there. Deoptimization (chapter 17) rebuilds the interpreter's
//! frames from it.
use crate::Kind;
use std::fmt::Write;

/// A value: the number of the instruction that defines it.
pub type V = u32;
/// A basic block.
pub type B = u32;
/// A frame state.
pub type S = u32;
/// What the VM calls a method: an opaque number it hands out.
pub type MethodId = usize;

/// The type of a value. Boolean, byte, char and short are ints, as on the
/// operand stack (JVMS 2.11.1); `A` is a reference; `V` is no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    I,
    J,
    F,
    D,
    A,
    V,
}

impl Ty {
    /// Slots it takes in a frame (JVMS 2.6.1).
    pub fn slots(self) -> usize {
        match self {
            Ty::J | Ty::D => 2,
            Ty::V => 0,
            _ => 1,
        }
    }

    pub fn is_fp(self) -> bool {
        matches!(self, Ty::F | Ty::D)
    }

    /// The type a field or array element of `kind` has on the stack.
    pub fn of_kind(kind: Kind) -> Ty {
        match kind {
            Kind::Long => Ty::J,
            Kind::Float => Ty::F,
            Kind::Double => Ty::D,
            Kind::Ref => Ty::A,
            _ => Ty::I,
        }
    }

    fn letter(self) -> char {
        match self {
            Ty::I => 'i',
            Ty::J => 'j',
            Ty::F => 'f',
            Ty::D => 'd',
            Ty::A => 'a',
            Ty::V => 'v',
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Ushr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conv {
    I2L,
    L2I,
    I2F,
    I2D,
    L2F,
    L2D,
    F2D,
    D2F,
    F2I,
    F2L,
    D2I,
    D2L,
    I2B,
    I2C,
    I2S,
}

/// A comparison of two ints, longs or references (signed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Ge,
    Gt,
    Le,
}

impl Cmp {
    pub fn negate(self) -> Cmp {
        match self {
            Cmp::Eq => Cmp::Ne,
            Cmp::Ne => Cmp::Eq,
            Cmp::Lt => Cmp::Ge,
            Cmp::Ge => Cmp::Lt,
            Cmp::Gt => Cmp::Le,
            Cmp::Le => Cmp::Gt,
        }
    }

    /// The same test with the operands swapped.
    pub fn swap(self) -> Cmp {
        match self {
            Cmp::Lt => Cmp::Gt,
            Cmp::Gt => Cmp::Lt,
            Cmp::Le => Cmp::Ge,
            Cmp::Ge => Cmp::Le,
            c => c,
        }
    }

    fn sym(self) -> &'static str {
        match self {
            Cmp::Eq => "==",
            Cmp::Ne => "!=",
            Cmp::Lt => "<",
            Cmp::Ge => ">=",
            Cmp::Gt => ">",
            Cmp::Le => "<=",
        }
    }
}

/// Methods the compiler knows better than their bytecode (chapter 18;
/// HotSpot's vmIntrinsics.hpp): a few instructions instead of a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intr {
    MinI,
    MaxI,
    AbsI,
    MinJ,
    MaxJ,
    AbsJ,
    AbsD,
    Sqrt,
    /// StringLatin1.equals: two byte[] of the same length and bytes.
    BytesEqual,
    /// System.arraycopy.
    ArrayCopy,
}

/// What a call names, as the builder found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallKind {
    /// No selection: invokestatic, invokespecial, a private or final
    /// method, or one class hierarchy analysis found to be the only one.
    Direct(MethodId),
    /// invokevirtual through the vtable, at this index.
    Virtual(u32),
    /// invokeinterface: the VM selects.
    Interface,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// Local `n` of the compiled method as it is entered.
    Param(u16),
    /// Local `n` of the interpreter's frame, read at an OSR entry.
    OsrLocal(u16),
    /// A constant: its bits (a float's 32, zero-extended).
    Const(u64),
    /// One input per predecessor of the block, in the same order.
    Phi(Vec<V>),
    Bin(BinOp, V, V),
    Neg(V),
    Conv(Conv, V),
    /// lcmp, fcmpl, fcmpg, dcmpl, dcmpg: -1, 0 or 1; `g` decides NaN.
    Cmp3 {
        g: bool,
        a: V,
        b: V,
    },
    /// Leaves compiled code (state `S`) if the reference is null.
    NullCheck(V, S),
    /// Leaves compiled code if the divisor is zero.
    ZeroCheck(V, S),
    /// Leaves compiled code unless 0 <= index < length.
    BoundsCheck {
        arr: V,
        idx: V,
        state: S,
    },
    ArrayLength(V),
    /// `vol`: a volatile field (JLS 17.4). Its load is never removed;
    /// its store is followed by a fence.
    GetField {
        obj: V,
        off: i32,
        kind: Kind,
        vol: bool,
    },
    PutField {
        obj: V,
        off: i32,
        kind: Kind,
        val: V,
        vol: bool,
    },
    /// `cell` is the address of the word that holds the class's block
    /// of statics, read each time (a moving collector may change it).
    GetStatic {
        cell: u64,
        off: i32,
        kind: Kind,
        vol: bool,
    },
    PutStatic {
        cell: u64,
        off: i32,
        kind: Kind,
        val: V,
        vol: bool,
    },
    LoadElem {
        arr: V,
        idx: V,
        kind: Kind,
    },
    /// `booleans`: bastore's boolean[] class, whose elements keep only
    /// their lowest bit (JVMS 6.5 bastore).
    StoreElem {
        arr: V,
        idx: V,
        val: V,
        kind: Kind,
        booleans: Option<u32>,
    },
    /// aastore's store check (JVMS 6.5): leaves if it fails.
    StoreCheck {
        arr: V,
        val: V,
        state: S,
    },
    /// An object of class `class`: a call into the VM, a GC point.
    New {
        class: u32,
        state: S,
    },
    /// An array of class `class`; a negative length leaves.
    NewArray {
        class: u32,
        len: V,
        state: S,
    },
    /// checkcast: leaves if `obj` is not null and not a `class`.
    CheckCast {
        obj: V,
        class: u32,
        state: S,
    },
    InstanceOf {
        obj: V,
        class: u32,
    },
    /// A call: arguments `this` first; the state is the one before the
    /// invoke, arguments on the stack. `pc` is the invoke's pc in the
    /// method the state's scope names.
    Call {
        kind: CallKind,
        args: Vec<V>,
        state: S,
    },
    /// The reference in the word at `cell` (an ldc'd String or Class).
    LoadCell(u64),
    /// An intrinsic (chapter 18), with a state if it may leave.
    Intrinsic(Intr, Vec<V>, Option<S>),
    /// monitorenter or monitorexit of a non-null `obj`, through the VM;
    /// leaves if the lock is another thread's (the interpreter waits).
    Monitor {
        obj: V,
        enter: bool,
        state: S,
    },
    /// A safepoint poll: a loop's back edge or a return.
    Poll(S),
}

/// How a block ends.
#[derive(Clone, Debug, PartialEq)]
pub enum Term {
    /// Not built yet.
    None,
    Goto(B),
    If {
        cmp: Cmp,
        a: V,
        b: V,
        t: B,
        f: B,
    },
    Switch {
        v: V,
        cases: Vec<(i32, B)>,
        default: B,
    },
    Return(Option<V>),
    /// Unconditional exit to the interpreter (athrow and the like).
    Leave(S),
}

impl Term {
    pub fn succs(&self) -> Vec<B> {
        match self {
            Term::Goto(b) => vec![*b],
            Term::If { t, f, .. } if t == f => vec![*t],
            Term::If { t, f, .. } => vec![*t, *f],
            Term::Switch { cases, default, .. } => {
                let mut v: Vec<B> = cases.iter().map(|c| c.1).collect();
                v.push(*default);
                let mut seen = Vec::new();
                v.retain(|b| {
                    let new = !seen.contains(b);
                    seen.push(*b);
                    new
                });
                v
            }
            _ => Vec::new(),
        }
    }

    pub fn replace_succ(&mut self, from: B, to: B) {
        let r = |b: &mut B| {
            if *b == from {
                *b = to;
            }
        };
        match self {
            Term::Goto(b) => r(b),
            Term::If { t, f, .. } => {
                r(t);
                r(f);
            }
            Term::Switch { cases, default, .. } => {
                cases.iter_mut().for_each(|c| r(&mut c.1));
                r(default);
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug)]
pub struct Inst {
    pub op: Op,
    pub ty: Ty,
    pub block: B,
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    /// Phis first, then the rest, in order.
    pub insts: Vec<V>,
    pub term: Option<Term>,
    pub preds: Vec<B>,
    /// The target of a back edge.
    pub loop_header: bool,
}

/// What one interpreter slot holds at a frame state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Nothing the method can read (JVMS 4.10.1.2's top).
    Top,
    Val(V),
    /// The second slot of a long or double.
    Hi,
}

/// The interpreter's frame of one method at one pc, and the frame it was
/// inlined into (whose state is at the invoke, its arguments popped).
#[derive(Clone, Debug)]
pub struct State {
    pub scope: u32,
    pub pc: u32,
    pub locals: Vec<Slot>,
    pub stack: Vec<Slot>,
    pub caller: Option<S>,
}

/// A method compiled into this code, the outermost first.
#[derive(Clone, Debug)]
pub struct Scope {
    pub method: MethodId,
    pub name: String,
    pub max_locals: usize,
    pub max_stack: usize,
    pub depth: usize,
}

#[derive(Debug, Default)]
pub struct Func {
    pub insts: Vec<Inst>,
    pub blocks: Vec<Block>,
    pub states: Vec<State>,
    pub scopes: Vec<Scope>,
    pub entry: B,
    /// The OSR entry block, if this is an OSR compilation.
    pub osr: Option<(u32, B)>,
    /// Class hierarchy assumptions the code depends on (the VM's
    /// numbers for them).
    pub deps: Vec<u64>,
}

impl Func {
    pub fn new_block(&mut self) -> B {
        self.blocks.push(Block::default());
        (self.blocks.len() - 1) as B
    }

    /// Appends an instruction to block `b`.
    pub fn push(&mut self, b: B, op: Op, ty: Ty) -> V {
        let v = self.insts.len() as V;
        self.insts.push(Inst { op, ty, block: b });
        self.blocks[b as usize].insts.push(v);
        v
    }

    /// A phi at the head of block `b`, inputs filled in later.
    pub fn phi(&mut self, b: B, ty: Ty) -> V {
        let v = self.insts.len() as V;
        self.insts.push(Inst {
            op: Op::Phi(Vec::new()),
            ty,
            block: b,
        });
        let at = self.blocks[b as usize]
            .insts
            .iter()
            .take_while(|&&i| matches!(self.insts[i as usize].op, Op::Phi(_)))
            .count();
        self.blocks[b as usize].insts.insert(at, v);
        v
    }

    pub fn set_term(&mut self, b: B, t: Term) {
        for s in t.succs() {
            self.blocks[s as usize].preds.push(b);
        }
        self.blocks[b as usize].term = Some(t);
    }

    pub fn term(&self, b: B) -> &Term {
        self.blocks[b as usize].term.as_ref().unwrap_or(&Term::None)
    }

    pub fn op(&self, v: V) -> &Op {
        &self.insts[v as usize].op
    }

    pub fn ty(&self, v: V) -> Ty {
        self.insts[v as usize].ty
    }

    pub fn konst(&self, v: V) -> Option<u64> {
        match self.op(v) {
            Op::Const(c) => Some(*c),
            _ => None,
        }
    }

    /// The values an instruction reads (frame states apart).
    pub fn operands(op: &Op) -> Vec<V> {
        match op {
            Op::Param(_) | Op::OsrLocal(_) | Op::Const(_) | Op::LoadCell(_) => {
                vec![]
            }
            Op::Phi(v) => v.clone(),
            Op::Bin(_, a, b) | Op::Cmp3 { a, b, .. } => vec![*a, *b],
            Op::Neg(a) | Op::Conv(_, a) | Op::ArrayLength(a) => vec![*a],
            Op::NullCheck(a, _) | Op::ZeroCheck(a, _) => vec![*a],
            Op::BoundsCheck { arr, idx, .. } => vec![*arr, *idx],
            Op::GetField { obj, .. } => vec![*obj],
            Op::PutField { obj, val, .. } => vec![*obj, *val],
            Op::GetStatic { .. } | Op::New { .. } => vec![],
            Op::PutStatic { val, .. } => vec![*val],
            Op::LoadElem { arr, idx, .. } => vec![*arr, *idx],
            Op::StoreElem { arr, idx, val, .. } => vec![*arr, *idx, *val],
            Op::StoreCheck { arr, val, .. } => vec![*arr, *val],
            Op::NewArray { len, .. } => vec![*len],
            Op::CheckCast { obj, .. } | Op::InstanceOf { obj, .. } => {
                vec![*obj]
            }
            Op::Call { args, .. } | Op::Intrinsic(_, args, _) => args.clone(),
            Op::Monitor { obj, .. } => vec![*obj],
            Op::Poll(_) => vec![],
        }
    }

    /// The frame state an instruction carries, if any.
    pub fn state_of(op: &Op) -> Option<S> {
        match op {
            Op::NullCheck(_, s) | Op::ZeroCheck(_, s) | Op::Poll(s) => Some(*s),
            Op::BoundsCheck { state, .. }
            | Op::StoreCheck { state, .. }
            | Op::New { state, .. }
            | Op::NewArray { state, .. }
            | Op::CheckCast { state, .. }
            | Op::Call { state, .. }
            | Op::Monitor { state, .. } => Some(*state),
            Op::Intrinsic(_, _, s) => *s,
            _ => None,
        }
    }

    /// Whether it calls out of compiled code: every register is lost.
    pub fn is_call(op: &Op) -> bool {
        matches!(
            op,
            Op::Call { .. }
                | Op::New { .. }
                | Op::NewArray { .. }
                | Op::StoreCheck { .. }
                | Op::CheckCast { .. }
                | Op::InstanceOf { .. }
                | Op::Monitor { .. }
                | Op::Bin(BinOp::Rem, ..)
                | Op::Intrinsic(Intr::BytesEqual | Intr::ArrayCopy, ..)
        )
    }

    /// Whether it may be removed when nothing uses its value.
    pub fn is_pure(op: &Op) -> bool {
        matches!(
            op,
            Op::Param(_)
                | Op::OsrLocal(_)
                | Op::Const(_)
                | Op::Phi(_)
                | Op::Bin(..)
                | Op::Neg(_)
                | Op::Conv(..)
                | Op::Cmp3 { .. }
                | Op::ArrayLength(_)
                | Op::GetField { vol: false, .. }
                | Op::GetStatic { vol: false, .. }
                | Op::LoadElem { .. }
                | Op::LoadCell(_)
                | Op::InstanceOf { .. }
        ) || matches!(
            op,
            Op::Intrinsic(
                Intr::MinI
                    | Intr::MaxI
                    | Intr::AbsI
                    | Intr::MinJ
                    | Intr::MaxJ
                    | Intr::AbsJ
                    | Intr::AbsD
                    | Intr::Sqrt,
                ..
            )
        )
    }

    /// Every value a state (and the states it was inlined into) names.
    pub fn state_values(&self, s: S, out: &mut Vec<V>) {
        let mut s = Some(s);
        while let Some(i) = s {
            let st = &self.states[i as usize];
            for x in st.locals.iter().chain(st.stack.iter()) {
                if let Slot::Val(v) = x {
                    out.push(*v);
                }
            }
            s = st.caller;
        }
    }

    /// The blocks reachable from the entries, in reverse postorder.
    pub fn rpo(&self) -> Vec<B> {
        let n = self.blocks.len();
        let mut seen = vec![false; n];
        let mut post = Vec::new();
        let mut roots = vec![self.entry];
        if let Some((_, b)) = self.osr {
            roots.push(b);
        }
        for root in roots {
            let mut stack = vec![(root, 0usize)];
            if seen[root as usize] {
                continue;
            }
            seen[root as usize] = true;
            while let Some((b, i)) = stack.pop() {
                let succs = self.term(b).succs();
                if i < succs.len() {
                    stack.push((b, i + 1));
                    let s = succs[i];
                    if !seen[s as usize] {
                        seen[s as usize] = true;
                        stack.push((s, 0));
                    }
                } else {
                    post.push(b);
                }
            }
        }
        post.reverse();
        post
    }

    /// The IR as text, for `-Xtrace:ir`.
    pub fn print(&self) -> String {
        let mut o = String::new();
        for (i, s) in self.scopes.iter().enumerate() {
            let pad = "  ".repeat(s.depth);
            let _ = writeln!(o, "  scope {i}: {pad}{}", s.name);
        }
        for b in self.rpo() {
            let blk = &self.blocks[b as usize];
            let preds: Vec<String> =
                blk.preds.iter().map(|p| format!("B{p}")).collect();
            let _ = writeln!(
                o,
                "  B{b}{}{}:",
                if blk.loop_header { " (loop)" } else { "" },
                if preds.is_empty() {
                    String::new()
                } else {
                    format!(" <- {}", preds.join(" "))
                }
            );
            for &v in &blk.insts {
                let i = &self.insts[v as usize];
                let _ = writeln!(o, "    {}", self.print_inst(v, i));
            }
            let _ = writeln!(o, "    {}", self.print_term(self.term(b)));
        }
        o
    }

    fn print_inst(&self, v: V, i: &Inst) -> String {
        let ops = |vs: &[V]| {
            vs.iter()
                .map(|x| format!("v{x}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let st = |s: &S| {
            let st = &self.states[*s as usize];
            format!(
                " [s{s}: @{} {}]",
                st.pc, self.scopes[st.scope as usize].name
            )
        };
        let body = match &i.op {
            Op::Param(n) => format!("param {n}"),
            Op::OsrLocal(n) => format!("osr local {n}"),
            Op::Const(c) => match i.ty {
                Ty::F => format!("const {}", f32::from_bits(*c as u32)),
                Ty::D => format!("const {}", f64::from_bits(*c)),
                Ty::J => format!("const {}", *c as i64),
                Ty::A => {
                    format!("const null{}", if *c == 0 { "" } else { "?" })
                }
                _ => format!("const {}", *c as u32 as i32),
            },
            Op::Phi(ins) => format!("phi({})", ops(ins)),
            Op::Bin(op, a, b) => format!("{op:?} v{a}, v{b}").to_lowercase(),
            Op::Neg(a) => format!("neg v{a}"),
            Op::Conv(c, a) => format!("{c:?} v{a}").to_lowercase(),
            Op::Cmp3 { g, a, b } => {
                format!("cmp{} v{a}, v{b}", if *g { "g" } else { "l" })
            }
            Op::NullCheck(a, s) => format!("nullcheck v{a}{}", st(s)),
            Op::ZeroCheck(a, s) => format!("zerocheck v{a}{}", st(s)),
            Op::BoundsCheck { arr, idx, state } => {
                format!("rangecheck v{arr}[v{idx}]{}", st(state))
            }
            Op::ArrayLength(a) => format!("arraylength v{a}"),
            Op::GetField {
                obj,
                off,
                kind,
                vol,
            } => {
                format!("getfield v{obj}+{off} {kind:?}{}", vol_(*vol))
            }
            Op::PutField {
                obj,
                off,
                kind,
                val,
                vol,
            } => {
                format!("putfield v{obj}+{off} {kind:?}{} = v{val}", vol_(*vol))
            }
            Op::GetStatic { off, kind, vol, .. } => {
                format!("getstatic +{off} {kind:?}{}", vol_(*vol))
            }
            Op::PutStatic {
                off,
                kind,
                val,
                vol,
                ..
            } => {
                format!("putstatic +{off} {kind:?}{} = v{val}", vol_(*vol))
            }
            Op::LoadElem { arr, idx, kind } => {
                format!("load v{arr}[v{idx}] {kind:?}")
            }
            Op::StoreElem {
                arr,
                idx,
                val,
                kind,
                ..
            } => {
                format!("store v{arr}[v{idx}] {kind:?} = v{val}")
            }
            Op::StoreCheck { arr, val, state } => {
                format!("storecheck v{arr} <- v{val}{}", st(state))
            }
            Op::New { class, state } => {
                format!("new class {class}{}", st(state))
            }
            Op::NewArray { class, len, state } => {
                format!("newarray class {class} [v{len}]{}", st(state))
            }
            Op::CheckCast { obj, class, state } => {
                format!("checkcast v{obj} class {class}{}", st(state))
            }
            Op::InstanceOf { obj, class } => {
                format!("instanceof v{obj} class {class}")
            }
            Op::Call { kind, args, state } => {
                let k = match kind {
                    CallKind::Direct(_) => "direct".to_string(),
                    CallKind::Virtual(i) => format!("vtable[{i}]"),
                    CallKind::Interface => "interface".to_string(),
                };
                format!("call {k} ({}){}", ops(args), st(state))
            }
            Op::LoadCell(c) => format!("loadcell {c:#x}"),
            Op::Intrinsic(x, args, _) => format!("{x:?} ({})", ops(args)),
            Op::Monitor { obj, enter, state } => format!(
                "monitor{} v{obj}{}",
                if *enter { "enter" } else { "exit" },
                st(state)
            ),
            Op::Poll(s) => format!("safepoint poll{}", st(s)),
        };
        if i.ty == Ty::V {
            body
        } else {
            format!("v{v}:{} = {body}", i.ty.letter())
        }
    }

    fn print_term(&self, t: &Term) -> String {
        match t {
            Term::None => "(none)".into(),
            Term::Goto(b) => format!("goto B{b}"),
            Term::If { cmp, a, b, t, f } => {
                format!("if v{a} {} v{b} then B{t} else B{f}", cmp.sym())
            }
            Term::Switch { v, cases, default } => {
                let c: Vec<String> =
                    cases.iter().map(|(k, b)| format!("{k}: B{b}")).collect();
                format!("switch v{v} {{{}, default: B{default}}}", c.join(", "))
            }
            Term::Return(Some(v)) => format!("return v{v}"),
            Term::Return(None) => "return".into(),
            Term::Leave(s) => {
                let st = &self.states[*s as usize];
                format!("leave to the interpreter [s{s}: @{}]", st.pc)
            }
        }
    }
}

fn vol_(v: bool) -> &'static str {
    if v { " volatile" } else { "" }
}
