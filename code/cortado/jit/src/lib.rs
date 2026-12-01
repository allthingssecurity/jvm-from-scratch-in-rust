//! cortado's template JIT (chapter 16): an x86-64 assembler (`asm`), a
//! code cache (`cache`), and a compiler that turns a method's bytecode
//! into machine code one template per instruction (`compile`, with the
//! stack depths from `flow`).
//!
//! The compiled code keeps the interpreter's frame: locals and operand
//! stack stay in the thread's array of 64-bit slots, at the same places,
//! holding the same bits. What the compiler gains is everything the
//! interpreter decides again at each instruction: the dispatch, the
//! stack pointer (a template knows the depth at its pc, so every slot is
//! a fixed offset from the locals), the bounds checks on the slot array.
//! Anything unusual (an exception to throw, a class to initialize, an
//! instruction without a template) is not handled here: the code stops
//! at that instruction, the frame looks exactly as the interpreter would
//! have left it, and the interpreter carries on from there.
//!
//! This crate knows nothing of the VM's types: the VM answers questions
//! about the constant pool through `Env` and gives the addresses of its
//! helpers, which compiled code calls with a `Ctx`.
//!
//! Chapter 17 adds the optimizing JIT beside it: an SSA graph built from
//! bytecode with small methods inlined (`ir`, `build`, `passes`), a
//! place for every value (`alloc`; chapter 18's `lsra` puts values in
//! registers) and a code generator (`emit`) that
//! also describes, for every place the code may stop, the interpreter
//! frames to rebuild and the references the collector must update.
//! `opt` holds the pipeline and its interface to the VM.
#![deny(unsafe_code)]

pub mod alloc;
pub mod asm;
pub mod build;
pub mod cache;
pub mod compile;
pub mod emit;
pub mod flow;
pub mod ir;
pub mod lsra;
mod op;
pub mod opt;
pub mod passes;
pub mod rt;

#[cfg(test)]
mod asm_tests;
#[cfg(test)]
mod opt_tests;
#[cfg(test)]
mod tests;

pub use cache::CodeCache;
pub use compile::{Compiled, compile};

/// What compiled code shares with the VM's helpers. The code reads and
/// writes these fields at their offsets (`offset_of!`), so the layout is
/// C's.
#[repr(C)]
#[derive(Default, Debug)]
pub struct Ctx {
    /// The heap's base address: a reference is an offset from it.
    pub heap: u64,
    /// Compiled code does not run with its stack pointer below this: it
    /// gives the method to the interpreter instead, whose frames take no
    /// native stack.
    pub stack_limit: u64,
    /// Where the code stopped (status BAIL or THROW): a pc, and the depth
    /// of the operand stack there.
    pub pc: u32,
    pub depth: u32,
    /// For the helpers: the VM and the thread, as the VM sees them.
    pub vm: usize,
    pub thread: usize,
    /// The address of the byte a collector sets when it wants every
    /// thread stopped (chapter 15's safepoint flag): loops and returns
    /// test it.
    pub poll: u64,
    /// The card table's address: a reference store into an object
    /// dirties the byte at `cards + (reference >> 9)` (chapter 14).
    pub cards: u64,
}

/// The method returned; its result, if any, is in its local 0.
pub const DONE: u64 = 0;
/// The method stopped before the instruction at `Ctx::pc`, with the
/// operand stack `Ctx::depth` deep: the interpreter runs it from there.
pub const BAIL: u64 = 1;
/// A callee threw: the VM holds the exception, and the method stopped at
/// the call at `Ctx::pc`.
pub const THROW: u64 = 2;
/// Optimized code left (chapter 17): the VM has rebuilt the interpreter
/// frames it stood for, and the interpreter goes on from the top one
/// (throwing the pending exception, if the VM holds one).
pub const DEOPT: u64 = 3;

/// A helper compiled code calls: `f(ctx, arg)`, returning a status.
#[derive(Clone, Copy, Debug)]
pub struct Helper {
    pub f: usize,
    pub arg: u64,
}

/// What a field or array element holds (as the VM's object::Kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Boolean,
    Byte,
    Char,
    Short,
    Int,
    Float,
    Long,
    Double,
    Ref,
}

/// A resolved field: its offset in the object (or in the class's block
/// of statics) and its kind. For a static field, `statics` is the
/// address of the word that holds the block's reference: the code reads
/// it each time, so a collector that moved the block would only have to
/// update that word. `volatile`: a store needs a fence after it (JLS
/// 17.4; on x86-64 the only barrier the memory model needs, chapter 15).
#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub offset: i32,
    pub kind: Kind,
    pub statics: Option<usize>,
    pub volatile: bool,
}

/// A numeric constant `ldc` pushes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Const {
    Int(i32),
    Float(f32),
    Long(i64),
    Double(f64),
}

/// What the compiler asks the VM about the method it compiles.
pub trait Env {
    /// Slots the parameters (without `this`) and the result take, for the
    /// invoke instruction `opcode` naming constant pool entry `index`.
    fn call_slots(&self, opcode: u8, index: u16) -> Option<(usize, usize)>;
    /// Slots the field at `index` takes: 1, or 2 for long and double.
    fn field_slots(&self, index: u16) -> Option<usize>;
    /// The value `ldc` pushes from `index`, if it is a number.
    fn constant(&self, index: u16) -> Option<Const>;
    /// The field get/put `opcode` at `index` uses, if it is resolved (and
    /// its class initialized, for a static one).
    fn field(&self, opcode: u8, index: u16) -> Option<Field>;
    /// The class number of `boolean[]`, if it is loaded: bastore masks a
    /// boolean to its lowest bit (JVMS 6.5 bastore).
    fn boolean_array(&self) -> Option<u32>;
    /// A helper that runs the instruction at `pc`, the operand stack
    /// `depth` deep, inside the VM; None leaves it to the interpreter.
    fn helper(&mut self, pc: usize, depth: usize) -> Option<Helper>;
    /// The helper a safepoint poll calls when the flag is set, with the
    /// pc and depth where the code stopped, as `helper`'s `arg`.
    fn safepoint(&self) -> usize;
}
