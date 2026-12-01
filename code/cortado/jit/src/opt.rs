//! The optimizing JIT (chapters 17 and 18): what it asks the VM, what
//! it gives back, and the pipeline from bytecode to machine code.
//!
//! ```text
//! bytecode --build--> SSA graph, small methods inlined (build.rs)
//!          --passes--> no unreachable blocks or critical edges, fewer
//!                      null and range checks, no dead code (passes.rs)
//!          --lsra-->   a register or a stack slot for every value
//!                      (lsra.rs, Poletto and Sarkar's linear scan;
//!                      alloc.rs has chapter 17's slot for every value)
//!          --emit-->   x86-64, with the metadata deoptimization and the
//!                      collector need at each call and trap (emit.rs)
//! ```
//!
//! As with the template JIT, this crate knows nothing of the VM's types:
//! methods, classes and constant pool entries reach it as numbers and
//! the answers to `OptEnv`'s questions.
use crate::Field;
use crate::ir::{Func, Intr, MethodId, Ty};

pub use crate::emit::{Loc, OptCompiled, ScopeFrame, Site, SiteKind};

/// What the VM tells the compiler about a method.
#[derive(Clone, Debug)]
pub struct MethodInfo {
    /// `Class.name(descriptor)`, for traces.
    pub name: String,
    pub code: Vec<u8>,
    pub max_locals: usize,
    pub max_stack: usize,
    /// Parameter types, `this` first for an instance method.
    pub params: Vec<Ty>,
    pub ret: Ty,
    pub is_static: bool,
    /// May be inlined: not native, synchronized, abstract or
    /// caller-sensitive, and with bytecode.
    pub inline: bool,
}

/// A resolved constant `ldc` pushes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Constant {
    Int(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    /// A String or Class object, whose reference is in this word (which
    /// a moving collector keeps up to date).
    Cell(usize),
}

/// What an invoke calls, as far as the VM knows now.
#[derive(Clone, Debug)]
pub enum Target {
    /// invokestatic of a method of an initialized class.
    Static(MethodId),
    /// invokespecial, or a private or final method: no selection, but a
    /// receiver that must not be null.
    Special(MethodId),
    /// invokevirtual through vtable slot `index`. `unique`: class
    /// hierarchy analysis found one method for every loaded class, and
    /// the VM's number for that assumption (a dependency).
    Virtual {
        index: u32,
        unique: Option<(MethodId, u64)>,
    },
    Interface,
    /// A method the compiler replaces with its own code (chapter 18).
    Intrinsic(Intr),
    /// Something compiled code leaves to the interpreter (a method
    /// handle intrinsic, a signature polymorphic call).
    Unsupported,
}

#[derive(Clone, Debug)]
pub struct Invoke {
    /// Argument types, `this` first.
    pub args: Vec<Ty>,
    pub ret: Ty,
    pub target: Target,
}

/// A call from compiled code that the VM makes a call site for, once the
/// frame layout is known.
#[derive(Clone, Debug)]
pub struct CallReq {
    pub kind: crate::ir::CallKind,
    /// The method and pc of the invoke (the innermost scope).
    pub method: MethodId,
    pub pc: u32,
    /// Where the arguments are: this slot, from the caller's local 0.
    pub args: usize,
    /// The number of the call's site in the code (its frame state and
    /// oop map); the frame's pc says it while the call runs.
    pub site: u32,
}

/// The VM's functions compiled code calls, all `extern "sysv64"`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Helpers {
    /// `call(ctx, site)`: a call through a CallSite the VM made.
    pub call: usize,
    /// `deopt(ctx, code << 32 | site, status, saved registers) ->
    /// DEOPT`.
    pub deopt: usize,
    /// `new_object(ctx, tag, class) -> ref` (0: leave).
    pub new_object: usize,
    /// `new_array(ctx, tag, class, len) -> ref` (0: leave).
    pub new_array: usize,
    /// `subtype(ctx, ref, class) -> 0 or 1`, for a non-null ref.
    pub subtype: usize,
    /// `may_store(ctx, array, value) -> 0 or 1`: aastore's check.
    pub may_store: usize,
    /// `safepoint(ctx, tag) -> status`.
    pub safepoint: usize,
    /// `monitor(ctx, 0, obj, enter) -> 0 (done) or 1 (leave)`.
    pub monitor: usize,
    /// `arraycopy(ctx, tag, args) -> 0 (done) or 1 (leave)` (chapter 18).
    pub arraycopy: usize,
}

pub trait OptEnv {
    fn method(&self, m: MethodId) -> MethodInfo;
    /// The invoke at `pc` of method `m`; None if it is not resolved.
    fn invoke(&mut self, m: MethodId, pc: usize) -> Option<Invoke>;
    /// The field the get/put at `pc` uses, resolved (its class
    /// initialized, for a static one).
    fn field(&self, m: MethodId, pc: usize) -> Option<Field>;
    fn constant(&self, m: MethodId, pc: usize) -> Option<Constant>;
    /// The class `new` (initialized), `newarray`/`anewarray` (the array
    /// class), `checkcast` or `instanceof` at `pc` names, if resolved.
    fn class(&self, m: MethodId, pc: usize) -> Option<u32>;
    /// The class number of `boolean[]`, if it is loaded.
    fn boolean_array(&self) -> Option<u32>;
    /// The argument compiled code passes to `Helpers::call` for a call.
    fn call_site(&mut self, req: &CallReq) -> u64;
    fn helpers(&self) -> Helpers;
    /// The number of the code being compiled, which the deopt and
    /// allocation helpers are told with each site.
    fn code_id(&self) -> u32;
    /// The address of the byte that says the code was invalidated.
    fn invalid_flag(&self) -> usize;
}

/// HotSpot's inlining limits (c2_globals.hpp, globals.hpp at JDK 21):
/// MaxInlineSize 35 bytes of bytecode, MaxInlineLevel 15. The budget
/// stands in for C2's node limit.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub max_inline_size: usize,
    pub max_inline_depth: usize,
    pub inline_budget: usize,
    /// Compile for on-stack replacement at this loop header.
    pub osr_pc: Option<usize>,
    /// Keep the IR's text (-Xtrace:ir).
    pub print_ir: bool,
    /// Chapter 18: run the optimizations of passes.rs (off: the plain
    /// graph), and allocate registers (off: chapter 17's slots).
    pub optimize: bool,
    pub registers: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            max_inline_size: 35,
            max_inline_depth: 15,
            inline_budget: 2000,
            osr_pc: None,
            print_ir: false,
            optimize: true,
            registers: true,
        }
    }
}

/// Compiles method `m` (or its OSR entry at `o.osr_pc`).
pub fn compile_opt(
    env: &mut dyn OptEnv,
    m: MethodId,
    o: Options,
) -> Result<OptCompiled, String> {
    let (mut f, b) = crate::build::Builder::new(env, o).build(m)?;
    let (notes, nonnull) = (b.notes, b.nonnull);
    crate::passes::split_critical_edges(&mut f);
    let mut stats = crate::passes::Stats::default();
    if o.optimize {
        stats = crate::passes::optimize(&mut f, &nonnull);
    }
    let mut ir = o.print_ir.then(|| f.print());
    let alloc = if o.registers {
        crate::lsra::allocate(&f)
    } else {
        crate::alloc::every_value_a_slot(&f)
    };
    if let Some(text) = &mut ir {
        text.push_str(&crate::alloc::describe(&f, &alloc));
    }
    let mut out = crate::emit::generate(&f, &alloc, env)?;
    out.notes = notes;
    out.stats = stats;
    out.ir = ir;
    out.deps = f.deps.clone();
    Ok(out)
}

/// For tests and traces: the graph alone.
pub fn build_only(
    env: &mut dyn OptEnv,
    m: MethodId,
    o: Options,
) -> Result<Func, String> {
    let (mut f, b) = crate::build::Builder::new(env, o).build(m)?;
    crate::passes::split_critical_edges(&mut f);
    if o.optimize {
        crate::passes::optimize(&mut f, &b.nonnull);
    }
    Ok(f)
}
