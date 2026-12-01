//! Where the optimizing JIT keeps each value (chapter 17): the simplest
//! answer that works, a stack slot of the frame for every value, for the
//! whole method. No register holds a value from one instruction to the
//! next, so a call destroys nothing, and deoptimization and the
//! collector find every value in memory. Chapter 18 replaces this with
//! linear-scan register allocation; the code generator (emit.rs) takes
//! either, through `Alloc`.
//!
//! The collector's map at every place the code calls out is then every
//! slot that holds a reference. A slot holds its value from the
//! instruction that defines it on; before that it must hold something
//! the collector can read, so the prologue clears those slots (`zero`).
use crate::asm::Reg;
use crate::ir::*;
use std::collections::HashMap;

/// The registers values may live in (chapter 18's allocator uses them;
/// this one does not). rax, rcx, rdx and r11 are the code generator's
/// scratch; rbx, r12 and r13 hold the frame, the Ctx and the heap's base;
/// rsp and rbp the native stack.
pub const GPRS: [Reg; 7] = [
    Reg::Rsi,
    Reg::Rdi,
    Reg::R8,
    Reg::R9,
    Reg::R10,
    Reg::R14,
    Reg::R15,
];
/// xmm14 and xmm15 are scratch.
pub const XMMS: u8 = 14;

/// Where a value lives for its whole life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Gpr(Reg),
    Xmm(u8),
    /// A slot of the frame, counted from the first spill slot.
    Slot(u16),
    /// Not anywhere: a constant (rematerialized at each use) or a value
    /// no one reads.
    Nowhere,
}

pub struct Alloc {
    /// The blocks in the order the code is laid out.
    pub order: Vec<B>,
    pub at: Vec<Where>,
    /// The save slot of a value in a register that lives across a call.
    pub save: HashMap<V, u16>,
    /// Slots used, spill and save together.
    pub slots: usize,
    /// For each call: the values that live across it.
    pub across: HashMap<V, Vec<V>>,
    /// Slots the prologue sets to 0 (null), so that an oop map may list
    /// them before their value is computed.
    pub zero: Vec<u16>,
}

/// Whether the instruction `v` calls out: an `Op::Bin(Rem)` only for
/// floats and doubles (an int remainder is idiv).
pub fn calls(f: &Func, v: V) -> bool {
    let op = f.op(v);
    match op {
        Op::Bin(BinOp::Rem, ..) => f.ty(v).is_fp(),
        Op::Poll(_) => true,
        _ => Func::is_call(op),
    }
}

/// Whether a value needs a place: it has a type, is not a constant.
pub fn placed(f: &Func, v: V) -> bool {
    f.ty(v) != Ty::V && !matches!(f.op(v), Op::Const(_))
}

/// A slot for every value, in the order the blocks are laid out. Every
/// call's map lists every reference slot: each holds null or the value
/// last computed there, a reference the collector updated at every call
/// since, so listing it everywhere is safe, if not tight.
pub fn every_value_a_slot(f: &Func) -> Alloc {
    let order = f.rpo();
    let mut at = vec![Where::Nowhere; f.insts.len()];
    let mut refs = Vec::new();
    let mut zero = Vec::new();
    let mut slots: u16 = 0;
    for &b in &order {
        for &v in &f.blocks[b as usize].insts {
            if !placed(f, v) {
                continue;
            }
            at[v as usize] = Where::Slot(slots);
            if f.ty(v) == Ty::A {
                refs.push(v);
                zero.push(slots);
            }
            slots += 1;
        }
    }
    let mut across = HashMap::new();
    for &b in &order {
        for &v in &f.blocks[b as usize].insts {
            if calls(f, v) {
                across.insert(v, refs.clone());
            }
        }
    }
    Alloc {
        order,
        at,
        save: HashMap::new(),
        slots: usize::from(slots),
        across,
        zero,
    }
}
