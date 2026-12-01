//! The template JIT's side of the VM (chapter 16): when a method is hot
//! enough to compile, who compiles it, what the compiler is told about
//! its constant pool, and what happens when compiled code calls, returns,
//! or stops.
//!
//! Compiled code runs on the interpreter's frames. A compiled method has
//! the same frame record in `Thread::frames` as an interpreted one, and
//! its locals and operand stack are the same slots of `Thread::stack`. So
//! the collector, the exception unwinder and stack traces need nothing
//! new, and a compiled method can stop at any instruction and let the
//! interpreter finish it: its frame is already what the interpreter would
//! have made. That is how compiled code deals with everything unusual
//! (a class to initialize, an exception to throw, a lock another thread
//! holds, a call it cannot make): it stops before the instruction
//! ("bails out") and the interpreter runs it. HotSpot's C1 and C2
//! deoptimize the same way, but their frames are not the interpreter's
//! and have to be rebuilt (chapter 17).
//!
//! The price is in calls. The frame records are a Rust `Vec` that
//! compiled code does not touch, so every call goes through Rust (`call`
//! and `slow` in jit_rt.rs), which pushes the callee's record and enters
//! its code, or runs it in the interpreter.
//!
//! What threads share: each method's counters and code (`MethodJit`,
//! atomics), and the JIT's state in `Shared` (`Jit`): the options, the
//! code cache behind a lock, and the queue of methods waiting for the
//! compiler thread. What each thread has: the exception on its way out
//! of compiled code, and where its native stack ends (`JitThread`).
//!
//! The hooks in the rest of the VM, all marked "chapter 16": the fields
//! `Method::jit`, `Shared::jit` and `Vm::jit_thread`, `Heap::base_addr`
//! and `Heap::cards_addr`, and in interp.rs the call of `jit_call` in
//! `invoke!` and the backward-branch count in `jump!`.
//!
//! Chapter 17 puts the optimizing tier (opt.rs) above the template code:
//! a method keeps counting calls after its template code is installed,
//! and goes to the compiler again when it is hot enough for C2's
//! thresholds. Its optimized code may leave with DEOPT, after which the
//! interpreter runs the frames deoptimization rebuilt.
use crate::abort::Abort;
use crate::class::{ClassId, ClassRef, Entry, Loader, MethodRef};
use crate::gc;
use crate::heap::Ref;
use crate::interp::{Frame, MAX_FRAMES, Thread};
use crate::object::{self, Kind};
use crate::op;
use crate::runtime::{Shared, Vm};
use classfile::Constant;
use classfile::descriptor;
use jit::{BAIL, CodeCache, DEOPT, DONE, Helper, THROW};
use std::collections::VecDeque;
use std::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Instant;

/// HotSpot's thresholds for compiling at its first compiled tier (C1,
/// which `-XX:TieredStopAtLevel=1` stops at): a method is compiled once
/// it has been called 200 times, or 100 times with calls and backward
/// branches together over 2000 (compiler_globals.hpp,
/// Tier3InvocationThreshold, Tier3MinInvocationThreshold,
/// Tier3CompileThreshold).
pub const INVOCATIONS: u32 = 200;

/// The code cache: address space only, until methods fill it.
const CACHE_SIZE: usize = 64 << 20;

/// A method's way through the JIT.
const INTERPRETED: u8 = 0;
/// Hot, and waiting for the compiler (or being compiled).
const QUEUED: u8 = 1;
const COMPILED: u8 = 2;
/// It could not be compiled; it is never tried again.
const FAILED: u8 = 3;

/// What the JIT knows about one method. Every thread that runs the
/// method counts here.
#[derive(Default)]
pub(crate) struct MethodJit {
    /// Calls while interpreted, and backward branches taken.
    pub(crate) calls: AtomicU32,
    pub(crate) backedges: AtomicU32,
    /// Its machine code, 0 if none: written by the thread that compiled
    /// it, after the code is in the cache. Chapter 17: the optimized code
    /// once there is some, the template code again if that is thrown
    /// away.
    pub(crate) entry: AtomicUsize,
    state: AtomicU8,
    /// Times its code stopped and left the rest to the interpreter.
    bails: AtomicU32,
    /// Chapter 17: its template code, kept when optimized code takes
    /// `entry`; the slots its largest optimized frame needs (only grows);
    /// its way through the optimizing tier (opt.rs NONE, QUEUED...); how
    /// often its optimized code was thrown away; its OSR code, as (loop
    /// header, code number), the number u32::MAX if that failed and
    /// OSR_QUEUED while it is compiled.
    pub(crate) template: AtomicUsize,
    pub(crate) frame: AtomicUsize,
    pub(crate) opt_state: AtomicU8,
    pub(crate) recompiles: AtomicU32,
    pub(crate) osr: Mutex<Vec<(u32, u32)>>,
}

/// An OSR request on the queue (`MethodJit::osr`).
pub(crate) const OSR_QUEUED: u32 = u32::MAX - 1;

/// HotSpot's counters are plain increments that two threads can race on
/// and lose a count (interp_masm_x86.cpp, increment_mask_and_jump: "This
/// update is actually not atomic"); so are these: a load and a store, not
/// a locked add.
fn bump(c: &AtomicU32) -> u32 {
    let n = c.load(Relaxed).saturating_add(1);
    c.store(n, Relaxed);
    n
}

impl MethodJit {
    /// A backward branch in the interpreter (interp.rs, `jump!`).
    #[inline(always)]
    pub(crate) fn backedge(&self) -> u32 {
        bump(&self.backedges)
    }

    /// Backward branches taken so far (chapter 17: OSR).
    #[inline(always)]
    pub(crate) fn backedges(&self) -> u32 {
        self.backedges.load(Relaxed)
    }

    /// The machine code, 0 if none. Acquire: a thread that sees the
    /// address sees the code the compiling thread wrote before it.
    #[inline(always)]
    pub(crate) fn entry(&self) -> usize {
        self.entry.load(Acquire)
    }
}

/// A call that was resolved when its method was compiled: the compiled
/// code passes its address to `jit_rt::call` instead of decoding the
/// invoke again each time.
pub(crate) struct CallSite {
    /// The caller's pc while the call runs (chapter 17: for optimized
    /// code, the site, tagged with opt::OPT_TAG).
    pc: usize,
    /// The first argument's slot (`this`, for an instance method),
    /// counted from the caller's local 0.
    args: usize,
    target: Target,
}

/// A tag byte first (repr(u8)), as before chapter 17: the common case's
/// test stays one compare.
#[repr(u8)]
pub(crate) enum Target {
    /// invokestatic, or a call that selects nothing (invokespecial,
    /// invokevirtual of a private or final method): this method, and
    /// whether it has a `this`.
    Direct(MethodRef, bool),
    /// invokevirtual: the method at this index in the vtable of the class
    /// of `this` (JVMS 5.4.6).
    Virtual(usize),
    /// invokeinterface (chapter 17's optimized code): the resolved
    /// method, the interface the instruction names, its itable index.
    Interface(MethodRef, ClassId, Option<usize>),
}

impl CallSite {
    pub(crate) fn new(pc: usize, args: usize, target: Target) -> CallSite {
        CallSite { pc, args, target }
    }
}

/// What the compiler thread is asked to do with a method.
#[derive(Clone, Copy)]
enum Tier {
    Template,
    /// Chapter 17: the optimizing JIT, for the method's entry or for
    /// on-stack replacement at a loop header.
    Opt,
    Osr(u32),
}

/// The JIT's state that every thread shares (`Shared::jit`).
#[derive(Default)]
pub(crate) struct Jit {
    /// `-Xjit`: compile hot methods. Off by default (the interpreter of
    /// chapters 4 to 15).
    pub on: bool,
    /// Calls before a method is compiled (`-Xjit:threshold=N`); the
    /// backward branches count against ten times as many.
    pub threshold: u32,
    /// `-Xjit:sync`: the thread that finds a method hot compiles it
    /// itself and runs the code at once (HotSpot's -Xbatch), instead of
    /// asking the compiler thread and going on interpreted.
    pub sync: bool,
    /// `-Xjit:dump`: write each method's code to jit-dump/.
    pub dump: bool,
    cache: Mutex<Option<CodeCache>>,
    /// Methods waiting for the compiler thread (HotSpot's CompileQueue),
    /// and whether that thread has started.
    queue: Mutex<(VecDeque<(MethodRef, Tier)>, bool)>,
    wake: Condvar,
    /// The cache filled up: no more compiling.
    full: AtomicBool,
    compiled: AtomicUsize,
    failed: AtomicUsize,
    bails: AtomicU64,
    /// Bail-outs by the opcode they stopped at, for `-Xtrace:jit`.
    bailed_at: Mutex<Vec<u64>>,
    /// When the VM started, for `-Xtrace:jit`'s times.
    start: OnceLock<Instant>,
    /// Where `-Xjit:perfmap` writes "address size name" lines.
    perf_map: Mutex<Option<std::fs::File>>,
}

/// The JIT's state that belongs to one thread (`Vm::jit_thread`).
#[derive(Default)]
pub(crate) struct JitThread {
    /// An exception thrown under compiled code, on its way out.
    pub pending: Option<Abort>,
    /// The lowest stack address compiled code may run at, on this
    /// thread; 0 until the thread first enters compiled code.
    pub stack_limit: u64,
}

/// The length of the invoke instruction `opcode`.
/// Writes `-Xtrace:jit` output, whole lines, to stderr in one call.
/// Rust's stderr is unbuffered, so `eprintln!` with arguments writes
/// each piece on its own, and the program's output, from another thread
/// to the same file or terminal, could land between them.
pub fn trace_jit(mut lines: String) {
    use std::io::Write;
    if !lines.ends_with('\n') {
        lines.push('\n');
    }
    let _ = std::io::stderr().write_all(lines.as_bytes());
}

pub(crate) fn invoke_len(opcode: u8) -> usize {
    match opcode {
        op::INVOKEINTERFACE | op::INVOKEDYNAMIC => 5,
        _ => 3,
    }
}

fn u2(code: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([code[at], code[at + 1]])
}

pub(crate) fn kind_of(k: Kind) -> jit::Kind {
    match k {
        Kind::Boolean => jit::Kind::Boolean,
        Kind::Byte => jit::Kind::Byte,
        Kind::Char => jit::Kind::Char,
        Kind::Short => jit::Kind::Short,
        Kind::Int => jit::Kind::Int,
        Kind::Float => jit::Kind::Float,
        Kind::Long => jit::Kind::Long,
        Kind::Double => jit::Kind::Double,
        Kind::Ref => jit::Kind::Ref,
    }
}

/// What the compiler learns about the method's class. It reads only what
/// is settled (resolved entries, initialized classes) and never the heap,
/// so the compiler thread may ask while Java threads run and collect.
struct VmEnv<'a> {
    vm: &'a Shared,
    class: ClassRef,
    method: MethodRef,
}

impl VmEnv<'_> {
    fn call_site(
        &self,
        opcode: u8,
        pc: usize,
        depth: usize,
    ) -> Option<Box<CallSite>> {
        if !matches!(
            opcode,
            op::INVOKESTATIC | op::INVOKESPECIAL | op::INVOKEVIRTUAL
        ) {
            return None;
        }
        let index = usize::from(u2(&self.method.code, pc + 1));
        // invokespecial has a cache of its own: the same Methodref may be
        // an invokevirtual's too, which selects another method.
        if opcode == op::INVOKESPECIAL {
            let m = *self.class.special[index].get()?;
            if m.intrinsic.is_some() {
                return None;
            }
            let args = self.method.max_locals + depth - m.arg_slots;
            let target = Target::Direct(m, true);
            return Some(Box::new(CallSite { pc, args, target }));
        }
        let (mr, target) = match self.class.cache[index].get()? {
            Entry::Method(m) => {
                let this = opcode != op::INVOKESTATIC;
                (*m, Target::Direct(m, this))
            }
            Entry::Virtual(m, i) => (*m, Target::Virtual(*i)),
            _ => return None,
        };
        if mr.intrinsic.is_some() {
            return None;
        }
        let args = self.method.max_locals + depth - mr.arg_slots;
        Some(Box::new(CallSite { pc, args, target }))
    }
}

impl jit::Env for VmEnv<'_> {
    fn call_slots(&self, opcode: u8, index: u16) -> Option<(usize, usize)> {
        let pool = self.class.pool();
        let desc = if opcode == op::INVOKEDYNAMIC {
            let Some(Constant::InvokeDynamic { name_and_type, .. }) =
                pool.get(index)
            else {
                return None;
            };
            pool.name_and_type(*name_and_type)?.1
        } else {
            self.class.member_ref(index)?.2
        };
        let d = descriptor::method(desc)?;
        Some((d.param_slots(), d.ret.as_ref().map_or(0, |r| r.slots())))
    }

    fn field_slots(&self, index: u16) -> Option<usize> {
        let desc = self.class.member_ref(index)?.2;
        Some(descriptor::field(desc)?.slots())
    }

    fn constant(&self, index: u16) -> Option<jit::Const> {
        match self.class.pool().get(index)? {
            Constant::Integer(v) => Some(jit::Const::Int(*v)),
            Constant::Float(v) => Some(jit::Const::Float(*v)),
            Constant::Long(v) => Some(jit::Const::Long(*v)),
            Constant::Double(v) => Some(jit::Const::Double(*v)),
            _ => None,
        }
    }

    /// Only what the interpreter has resolved and cached: a static field
    /// is cached once its class is initialized, so compiled code never
    /// needs to check. A volatile store gets its fence, unless
    /// `-Xjmm:release` asked for none (chapter 15).
    fn field(&self, opcode: u8, index: u16) -> Option<jit::Field> {
        let is_static = matches!(opcode, op::GETSTATIC | op::PUTSTATIC);
        let Some(Entry::Field(f)) = self.class.cache[usize::from(index)].get()
        else {
            return None;
        };
        if f.is_static != is_static {
            return None;
        }
        let statics = if is_static {
            let c = &self.vm.classes[f.class];
            if c.state.get() != crate::class::State::Initialized {
                return None;
            }
            // The word lives as long as the class, which is forever. The
            // block it names never moves (statics are old, chapter 14).
            Some(c.statics.addr())
        } else {
            None
        };
        let weak = crate::heap::WEAK_VOLATILE.load(Relaxed);
        Some(jit::Field {
            offset: i32::try_from(f.offset).ok()?,
            kind: kind_of(f.kind),
            statics,
            volatile: f.volatile && !weak,
        })
    }

    fn boolean_array(&self) -> Option<u32> {
        let key = (Loader::Boot, "[Z".to_string());
        let id = *self.vm.by_name.lock().expect("by_name").get(&key)?;
        Some(id as u32)
    }

    /// A call the interpreter has resolved goes to `jit_rt::call` with
    /// its CallSite; the other instructions `jit_slow` knows, to `slow`;
    /// the rest bail out at once.
    fn helper(&mut self, pc: usize, depth: usize) -> Option<Helper> {
        let code = &self.method.code;
        let opcode = code[pc];
        if let Some(site) = self.call_site(opcode, pc, depth) {
            // Leaked: it lives as long as the code that points to it,
            // which is never freed, and no one owns it, so a helper can
            // read it while it holds the VM mutably.
            let p: *const CallSite = Box::leak(site);
            return Some(Helper {
                f: crate::jit_rt::call_address(),
                arg: p as u64,
            });
        }
        match opcode {
            op::INVOKEVIRTUAL..=op::INVOKEDYNAMIC
            | op::NEW
            | op::NEWARRAY
            | op::ANEWARRAY
            | op::CHECKCAST
            | op::INSTANCEOF
            | op::AASTORE
            | op::LDC
            | op::LDC_W
            | op::MONITORENTER
            | op::MONITOREXIT
            | op::GETSTATIC..=op::PUTFIELD => Some(Helper {
                f: crate::jit_rt::slow_address(),
                arg: ((pc as u64) << 32) | depth as u64,
            }),
            _ => None,
        }
    }

    fn safepoint(&self) -> usize {
        crate::jit_rt::poll_address()
    }
}

/// `-Xjit:threshold=N,sync,perfmap,dump`.
#[derive(Debug, Clone, Copy)]
pub struct JitOptions {
    /// Calls before a method is compiled; 0 compiles every method at its
    /// first call.
    pub threshold: u32,
    /// Compile on the thread that asks, and wait (HotSpot's -Xbatch).
    pub sync: bool,
    /// Write /tmp/perf-PID.map, which tells `perf report` the names of
    /// compiled methods (HotSpot: -XX:+DumpPerfMapAtExit).
    pub perf_map: bool,
    /// Write each method's machine code to jit-dump/N-Class.method.bin,
    /// for `objdump -b binary -m i386:x86-64 -D`.
    pub dump: bool,
    /// Chapter 17: `opt` compiles hot methods again with the optimizing
    /// JIT, at 25 times the template threshold (HotSpot's tier 4 at 5000
    /// calls against tier 3's 200), or at `opt=N` calls; `noinline` turns
    /// its inlining off, `noosr` its on-stack replacement. Chapter 18:
    /// `nopasses` its check elimination, `noregs` its registers.
    pub opt: bool,
    pub opt_threshold: Option<u32>,
    pub inline: bool,
    pub osr: bool,
    pub passes: bool,
    pub registers: bool,
}

impl Default for JitOptions {
    fn default() -> JitOptions {
        JitOptions {
            threshold: INVOCATIONS,
            sync: false,
            perf_map: false,
            dump: false,
            opt: false,
            opt_threshold: None,
            inline: true,
            osr: true,
            passes: true,
            registers: true,
        }
    }
}

impl JitOptions {
    pub fn parse(s: &str) -> Option<JitOptions> {
        let mut o = JitOptions::default();
        for what in s.split(',') {
            match what.split_once('=') {
                Some(("threshold", n)) => o.threshold = n.parse().ok()?,
                Some(("opt", n)) => {
                    o.opt = true;
                    o.opt_threshold = Some(n.parse().ok()?);
                }
                None if what == "opt" => o.opt = true,
                None if what == "noinline" => o.inline = false,
                None if what == "noosr" => o.osr = false,
                None if what == "nopasses" => o.passes = false,
                None if what == "noregs" => o.registers = false,
                None if what == "sync" => o.sync = true,
                None if what == "perfmap" => o.perf_map = true,
                None if what == "dump" => o.dump = true,
                _ => return None,
            }
        }
        Some(o)
    }
}

impl Jit {
    /// Whether a method called `calls` times, with `backedges` backward
    /// branches, is hot (HotSpot's tier 3 predicate, scaled).
    fn hot(&self, calls: u32, backedges: u32) -> bool {
        let n = self.threshold;
        calls > n || (calls > n / 2 && calls.saturating_add(backedges) > 10 * n)
    }

    pub(crate) fn ms(&self, at: Instant) -> f64 {
        let start = *self.start.get_or_init(Instant::now);
        at.saturating_duration_since(start).as_secs_f64() * 1e3
    }
}

impl Vm {
    /// `-Xjit` with its options, or `-Xint` (None). Before the boot.
    pub fn set_jit(&mut self, options: Option<JitOptions>) {
        let j = &mut self.shared_mut().jit;
        j.on = options.is_some();
        let o = options.unwrap_or_default();
        j.threshold = o.threshold;
        j.sync = o.sync;
        j.dump = o.dump;
        let _ = j.start.set(Instant::now());
        if o.perf_map {
            let path = format!("/tmp/perf-{}.map", std::process::id());
            *j.perf_map.get_mut().expect("perf map") =
                std::fs::File::create(path).ok();
        }
        let on = j.on;
        let p = &mut self.shared_mut().opt;
        p.on = on && o.opt;
        p.threshold = o.opt_threshold.unwrap_or(o.threshold.saturating_mul(25));
        p.inline = o.inline;
        p.osr = p.on && o.osr;
        p.optimize = o.passes;
        p.registers = o.registers;
    }

    /// The compiled code of `m`, 0 if it has none. Counts the call, and
    /// asks for the method to be compiled when it has become hot: on
    /// this thread with `-Xjit:sync`, else by the compiler thread, while
    /// this one goes on interpreting.
    pub(crate) fn jit_entry(&mut self, m: MethodRef) -> usize {
        let j = &m.jit;
        let e = j.entry();
        // Chapter 17: a method with template code keeps counting until
        // the optimizing JIT takes it.
        let opt = self.opt.on && j.opt_state.load(Relaxed) == crate::opt::NONE;
        if !opt && (e != 0 || j.state.load(Relaxed) != INTERPRETED) {
            return e;
        }
        let calls = bump(&j.calls);
        let backedges = j.backedges.load(Relaxed);
        if opt
            && self.hot_opt(calls, backedges)
            && j.opt_state
                .compare_exchange(
                    crate::opt::NONE,
                    crate::opt::QUEUED,
                    Relaxed,
                    Relaxed,
                )
                .is_ok()
        {
            if !self.jit.sync {
                request(&self.shared, m, Tier::Opt);
                return e;
            }
            let o = crate::opt::compile_opt(&self.shared, m, None);
            if o != 0 {
                return o;
            }
        }
        if e != 0
            || !self.jit.hot(calls, backedges)
            || j.state
                .compare_exchange(INTERPRETED, QUEUED, Relaxed, Relaxed)
                .is_err()
        {
            return e;
        }
        if self.jit.sync {
            compile(&self.shared, m);
            return j.entry();
        }
        request(&self.shared, m, Tier::Template);
        0
    }

    /// The slots from local 0 that the code at `m`'s entry may need: its
    /// largest optimized frame, or the interpreter's. Read after the
    /// entry (acquire), it covers that entry's code.
    #[inline(always)]
    pub(crate) fn frame_slots(m: MethodRef) -> usize {
        m.jit.frame.load(Acquire).max(m.max_locals + m.max_stack)
    }

    /// Chapter 16's hook in the interpreter's `invoke!`: the callee's
    /// frame is on top, at pc 0, its monitor (if synchronized) taken. If
    /// the callee has machine code, run it: on return, pop the frame and
    /// move the caller on, as `ret!` does; if the code stopped, leave the
    /// frame where it stopped, for the interpreter to go on with. An
    /// exception comes back as the error.
    pub(crate) fn jit_call(&mut self, t: &mut Thread) -> Result<(), Abort> {
        let m = t.frames.last().expect("the callee's frame").method;
        let entry = self.jit_entry(m);
        if entry == 0 {
            return Ok(());
        }
        let k = t.frames.len() - 1;
        if t.frames[k].lp + Self::frame_slots(m) > t.stack.len() {
            return Ok(()); // the interpreter throws StackOverflowError
        }
        let (status, pc, depth) = self.enter_compiled(t, entry);
        match status {
            // Chapter 17: optimized code left; the interpreter takes the
            // frames deoptimization rebuilt, and throws if a call threw.
            DEOPT => match self.jit_thread.pending.take() {
                Some(e) => Err(e),
                None => Ok(()),
            },
            DONE => {
                let done = t.frames.pop().expect("the callee's frame");
                let caller = t.frames.last_mut().expect("the caller");
                caller.sp = done.lp + m.ret_slots;
                caller.pc += invoke_len(caller.method.code[caller.pc]);
                if done.monitor != 0 {
                    // JVMS 2.11.10, as the interpreter's return does.
                    self.monitor_exit(done.monitor)?;
                }
                Ok(())
            }
            BAIL => {
                self.stopped(t, k, m, pc, depth);
                Ok(())
            }
            _ => {
                if t.frames.len() == k + 1 {
                    t.frames[k].pc = pc as usize;
                }
                Err(self.jit_thread.pending.take().expect("an exception"))
            }
        }
    }

    /// Compiled code of `m`, frame `k`, stopped before the instruction
    /// at `pc` with `depth` slots on its operand stack: the interpreter
    /// takes the frame from there.
    fn stopped(
        &mut self,
        t: &mut Thread,
        k: usize,
        m: MethodRef,
        pc: u32,
        depth: u32,
    ) {
        let f = &mut t.frames[k];
        f.pc = pc as usize;
        f.sp = f.lp + m.max_locals + depth as usize;
        self.jit.bails.fetch_add(1, Relaxed);
        if self.trace.jit {
            let mut b = self.jit.bailed_at.lock().expect("bails");
            b.resize(256, 0);
            b[usize::from(m.code[pc as usize])] += 1;
        }
        bump(&m.jit.bails);
    }

    /// The safepoint helper (jit_rt.rs `poll`): compiled code found the
    /// flag set before the instruction at `pc`, `depth` deep. The frame
    /// is written back, as the interpreter's polls write theirs, and the
    /// thread stops until the collection is over.
    pub(crate) fn jit_poll(
        &mut self,
        t: &mut Thread,
        pc: usize,
        depth: usize,
    ) -> u64 {
        let f = t.frames.last_mut().expect("the compiled method's frame");
        f.pc = pc;
        f.sp = f.lp + f.method.max_locals + depth;
        self.poll(t);
        DONE
    }

    /// The helper compiled code calls for an instruction it leaves to
    /// the VM (jit_rt.rs `slow`): the instruction at `pc` of the top
    /// frame, with `depth` slots on the operand stack. It either does
    /// the whole instruction and returns DONE, or does nothing and
    /// returns BAIL, so the interpreter can do it (and throw what it
    /// throws); THROW if a method it called threw.
    pub(crate) fn jit_slow(
        &mut self,
        t: &mut Thread,
        pc: usize,
        depth: usize,
    ) -> u64 {
        let f = t.frames.last_mut().expect("the compiled method's frame");
        let (m, cls) = (f.method, f.class);
        let sb = f.lp + m.max_locals; // operand stack slot 0
        // The frame record says where the code is, as the interpreter's
        // does at a GC point: a collection here (an allocation, another
        // thread's safepoint) or Java code run from here (a class loader)
        // sees the frame whole, and starts above it.
        f.pc = pc;
        f.sp = sb + depth;
        let code = &m.code;
        let opcode = code[pc];
        // Only for the instructions that have a u2 operand: aastore may be
        // the last byte of the code.
        let index = || u2(code, pc + 1);
        let entry = || cls.cache[usize::from(index())].get();
        match opcode {
            op::INVOKESTATIC => {
                let Some(&Entry::Method(callee)) = entry() else {
                    return BAIL;
                };
                let base = sb + depth - callee.arg_slots;
                self.jit_invoke(t, pc, base, callee)
            }
            op::INVOKESPECIAL => {
                let Some(&callee) = cls.special[usize::from(index())].get()
                else {
                    return BAIL;
                };
                let base = sb + depth - callee.arg_slots;
                let this = t.stack[base] as Ref;
                if this == 0 {
                    return BAIL;
                }
                let rc = self.heap.get::<u32>(this, object::CLASS) as usize;
                if self.not_callable(callee, callee, rc).is_some() {
                    return BAIL;
                }
                self.jit_invoke(t, pc, base, callee)
            }
            op::INVOKEVIRTUAL | op::INVOKEINTERFACE => {
                let Some(e) = entry() else {
                    return BAIL;
                };
                let (Entry::Method(mr)
                | Entry::Virtual(mr, _)
                | Entry::Interface(mr, ..)) = e
                else {
                    return BAIL; // a signature polymorphic call
                };
                let mr = *mr;
                let base = sb + depth - mr.arg_slots;
                let this = t.stack[base] as Ref;
                if this == 0 {
                    return BAIL;
                }
                let rc = self.heap.get::<u32>(this, object::CLASS);
                let rc = self.classes[rc as usize];
                let callee = match e {
                    Entry::Virtual(_, i) => rc.vtable()[*i],
                    Entry::Interface(_, named, at) => {
                        let ok = *named == mr.class
                            || rc.all_interfaces.contains(named);
                        let mut parts = rc.itable().iter();
                        let part = parts.find(|p| p.interface == mr.class);
                        match (part, at) {
                            (Some(p), Some(i)) if ok => p.methods[*i],
                            (Some(_), None) if ok => mr,
                            _ => return BAIL,
                        }
                    }
                    _ => mr,
                };
                if self.not_callable(callee, mr, rc.id).is_some() {
                    return BAIL;
                }
                self.jit_invoke(t, pc, base, callee)
            }
            // JVMS 6.5 invokedynamic, once the interpreter has linked the
            // call site: the invoker the JDK chose, with the appendix after
            // the arguments, as interp.rs does it.
            op::INVOKEDYNAMIC => {
                let key = (
                    std::ptr::from_ref::<crate::class::Method>(m) as usize,
                    pc,
                );
                let found = self.call_sites.read().unwrap().get(&key).cloned();
                let Some(l) = found else {
                    return BAIL;
                };
                t.stack[sb + depth] = u64::from(l.appendix.get());
                let base = sb + depth + 1 - l.invoker.arg_slots;
                self.jit_invoke(t, pc, base, l.invoker)
            }
            op::NEW => {
                let Some(&Entry::Class(id)) = entry() else {
                    return BAIL;
                };
                if !self.class_usable(id) {
                    return BAIL;
                }
                self.gc_point(t, self.classes[id].instance_size);
                match self.new_object(id) {
                    Ok(r) => {
                        t.stack[sb + depth] = u64::from(r);
                        DONE
                    }
                    Err(_) => BAIL,
                }
            }
            op::NEWARRAY | op::ANEWARRAY => {
                let (name, kind) = if opcode == op::NEWARRAY {
                    let Some(k) = Kind::from_atype(code[pc + 1]) else {
                        return BAIL;
                    };
                    ((Loader::Boot, format!("[{}", k.letter())), k)
                } else {
                    let c = cls.pool().class_name(index()).unwrap_or("");
                    let n = if c.starts_with('[') {
                        format!("[{c}")
                    } else {
                        format!("[L{c};")
                    };
                    ((cls.loader, n), Kind::Ref)
                };
                let Ok(class) = self.array_class(name.0, &name.1) else {
                    return BAIL;
                };
                let len = t.stack[sb + depth - 1] as i32;
                if len < 0 {
                    return BAIL; // NegativeArraySizeException
                }
                let bytes =
                    object::array_base(kind) + len as usize * kind.size();
                self.gc_point(t, bytes);
                match self.new_array(class, len) {
                    Ok(a) => {
                        t.stack[sb + depth - 1] = u64::from(a);
                        DONE
                    }
                    Err(_) => BAIL,
                }
            }
            op::CHECKCAST | op::INSTANCEOF => {
                let at = sb + depth - 1;
                if t.stack[at] == 0 {
                    return DONE; // null passes checkcast, fails instanceof
                }
                let Ok(to) = self.resolve_type(cls, index()) else {
                    return BAIL;
                };
                // Read after resolving, which may have run Java code.
                let v = t.stack[at] as Ref;
                let s = self.heap.get::<u32>(v, object::CLASS) as usize;
                let ok = self.is_subtype(s, to);
                if opcode == op::INSTANCEOF {
                    t.stack[at] = u64::from(ok);
                    DONE
                } else if ok {
                    DONE
                } else {
                    BAIL
                }
            }
            op::AASTORE => {
                let a = t.stack[sb + depth - 3] as Ref;
                let i = t.stack[sb + depth - 2] as i32;
                let v = t.stack[sb + depth - 1] as Ref;
                if a == 0 {
                    return BAIL;
                }
                let len = self.heap.get::<i32>(a, object::LENGTH);
                if i < 0 || i >= len || !self.may_store(a, v) {
                    return BAIL;
                }
                let base = object::array_base(Kind::Ref);
                self.heap.put_ref(a, base + 4 * i as usize, v);
                DONE
            }
            op::LDC | op::LDC_W => {
                let index = if opcode == op::LDC {
                    u16::from(code[pc + 1])
                } else {
                    index()
                };
                let v = match cls.cache[usize::from(index)].get() {
                    Some(Entry::Ref(v)) => v.get(),
                    // A class literal whose class `new` or a cast resolved.
                    Some(&Entry::Class(id)) => match self.mirror(id) {
                        Ok(v) => v,
                        Err(_) => return BAIL,
                    },
                    _ => return BAIL,
                };
                t.stack[sb + depth] = u64::from(v);
                DONE
            }
            // monitorenter: the thin lock, if it is free or this thread's
            // already; any other case may block, and blocking is the
            // interpreter's to do, outside the instruction.
            op::MONITORENTER => {
                let o = t.stack[sb + depth - 1] as Ref;
                if o != 0 && self.try_enter(o) {
                    DONE
                } else {
                    BAIL
                }
            }
            op::MONITOREXIT => {
                let o = t.stack[sb + depth - 1] as Ref;
                if o != 0 && self.monitor_exit(o).is_ok() {
                    DONE
                } else {
                    BAIL
                }
            }
            op::GETSTATIC | op::PUTSTATIC | op::GETFIELD | op::PUTFIELD => {
                let is_static = matches!(opcode, op::GETSTATIC | op::PUTSTATIC);
                let Some(&Entry::Field(f)) = entry() else {
                    return BAIL;
                };
                if f.is_static != is_static {
                    return BAIL;
                }
                let n = f.kind.slots();
                let base = match opcode {
                    op::GETSTATIC | op::PUTSTATIC => {
                        self.classes[f.class].statics.get()
                    }
                    op::GETFIELD => t.stack[sb + depth - 1] as Ref,
                    _ => t.stack[sb + depth - 1 - n] as Ref,
                };
                if base == 0 {
                    return BAIL;
                }
                let h = &self.heap;
                match opcode {
                    op::GETSTATIC | op::GETFIELD => {
                        let v = if f.volatile {
                            object::load_volatile(h, base, f.offset, f.kind)
                        } else {
                            object::load(h, base, f.offset, f.kind)
                        };
                        let at = if opcode == op::GETFIELD {
                            sb + depth - 1
                        } else {
                            sb + depth
                        };
                        t.stack[at] = v;
                    }
                    _ => {
                        let v = t.stack[sb + depth - n];
                        if f.volatile {
                            object::store_volatile(
                                h, base, f.offset, f.kind, v,
                            );
                        } else {
                            object::store(h, base, f.offset, f.kind, v);
                        }
                    }
                }
                DONE
            }
            _ => BAIL,
        }
    }

    /// A GC point in a helper, before it allocates `bytes`: the frame
    /// record is written back (jit_slow did that), and the compiled code
    /// keeps no reference anywhere but in its slots.
    fn gc_point(&mut self, t: &mut Thread, bytes: usize) {
        if self.gc_wanted(bytes) {
            self.collect(t, &mut [], &[], gc::ALLOCATION, bytes);
        }
    }

    /// JVMS 6.5 aastore: whether `v` fits the component type of `a`.
    pub(crate) fn may_store(&self, a: Ref, v: Ref) -> bool {
        if v == 0 {
            return true;
        }
        let array = self.heap.get::<u32>(a, object::CLASS) as usize;
        let Some(to) = self.classes[array].array.and_then(|a| a.component)
        else {
            return false;
        };
        let from = self.heap.get::<u32>(v, object::CLASS) as usize;
        self.is_subtype(from, to)
    }

    /// A call through a CallSite (jit_rt.rs `call`).
    pub(crate) fn jit_call_site(
        &mut self,
        t: &mut Thread,
        s: &CallSite,
    ) -> u64 {
        let base = t.frames.last().expect("the caller").lp + s.args;
        // The common case first, as short as it can be: a static call of
        // a method that has code and takes no lock (chapter 17: and is
        // not still counting calls for the optimizing JIT, which
        // jit_invoke does).
        if let Target::Direct(m, false) = s.target
            && !m.is_synchronized()
        {
            let e = m.jit.entry();
            let counting = m.jit.opt_state.load(Relaxed) == crate::opt::NONE;
            if e != 0 && !counting {
                // Read after the entry: big enough for its frame.
                let top = base + Self::frame_slots(m);
                if top <= t.stack.len()
                    && t.frames.len() < MAX_FRAMES
                    && !self.trace.call
                {
                    t.frames.last_mut().expect("the caller").pc = s.pc;
                    return self.call_compiled(t, base, m, 0, e);
                }
            }
        }
        self.jit_call_other(t, s, base)
    }

    /// Every other call through a CallSite: select the method, then
    /// jit_invoke. Apart, so that the common path above stays short.
    #[inline(never)]
    fn jit_call_other(
        &mut self,
        t: &mut Thread,
        s: &CallSite,
        base: usize,
    ) -> u64 {
        let callee = match s.target {
            Target::Direct(m, false) => m,
            Target::Direct(m, true) => {
                if t.stack[base] == 0 || not_callable_fast(m) {
                    return BAIL;
                }
                m
            }
            Target::Virtual(i) => {
                let this = t.stack[base] as Ref;
                if this == 0 {
                    return BAIL;
                }
                let c = self.heap.get::<u32>(this, object::CLASS);
                let m = self.classes[c as usize].vtable()[i];
                if not_callable_fast(m) {
                    return BAIL;
                }
                m
            }
            Target::Interface(mr, named, at) => {
                match self.select_interface(t, base, mr, named, at) {
                    Some(m) => m,
                    None => return BAIL,
                }
            }
        };
        self.jit_invoke(t, s.pc, base, callee)
    }

    /// Chapter 17: invokeinterface from optimized code, selected as the
    /// interpreter selects (JVMS 5.4.6); None if it would throw.
    fn select_interface(
        &self,
        t: &Thread,
        base: usize,
        mr: MethodRef,
        named: ClassId,
        at: Option<usize>,
    ) -> Option<MethodRef> {
        let this = t.stack[base] as Ref;
        if this == 0 {
            return None;
        }
        let rc = self.heap.get::<u32>(this, object::CLASS);
        let rc = self.classes[rc as usize];
        let ok = named == mr.class || rc.all_interfaces.contains(&named);
        let mut parts = rc.itable().iter();
        let part = parts.find(|p| p.interface == mr.class);
        let callee = match (part, at) {
            (Some(p), Some(i)) if ok => p.methods[i],
            (Some(_), None) if ok => mr,
            _ => return None,
        };
        if self.not_callable(callee, mr, rc.id).is_some() {
            return None;
        }
        Some(callee)
    }

    /// A call from compiled code at `pc` of the top frame: `callee`, its
    /// arguments the slots from `base` on. It runs to its end here, as
    /// machine code or interpreted, and its result is left at `base`,
    /// where the caller's code reads it. A stack too deep, or a
    /// synchronized callee whose lock another thread holds, is the
    /// interpreter's to call (BAIL).
    fn jit_invoke(
        &mut self,
        t: &mut Thread,
        pc: usize,
        base: usize,
        callee: MethodRef,
    ) -> u64 {
        // A method handle intrinsic is not a method to run: it names,
        // from its arguments, the method to run, as in the interpreter's
        // invoke! (invoke.rs). A dropped MemberName is the last slot.
        let mut callee = callee;
        while let Some(kind) = callee.intrinsic {
            let args = &t.stack[base..base + callee.arg_slots];
            match self.select_intrinsic(kind, args) {
                Ok((target, _)) => callee = target,
                Err(_) => return BAIL,
            }
        }
        if callee.is_native() {
            return self.jit_native(t, pc, base, callee);
        }
        // Chapter 17: the entry first, then the frame it needs.
        let entry = self.jit_entry(callee);
        let top = base + Self::frame_slots(callee);
        if top > t.stack.len() || t.frames.len() >= MAX_FRAMES {
            return BAIL; // the interpreter throws StackOverflowError
        }
        // JVMS 2.11.10: a synchronized method locks its receiver, or its
        // class's Class object, before it runs.
        let mut monitor = 0;
        if callee.is_synchronized() {
            monitor = if callee.is_static() {
                match self.mirror(callee.class) {
                    Ok(o) => o,
                    Err(_) => return BAIL,
                }
            } else {
                t.stack[base] as Ref
            };
            if !self.try_enter(monitor) {
                return BAIL;
            }
        }
        if self.trace.call {
            let indent = 2 * t.frames.len();
            eprintln!("[call] {:indent$}{}", "", callee.full_name());
        }
        if entry != 0 {
            t.frames.last_mut().expect("the caller").pc = pc;
            return self.call_compiled(t, base, callee, monitor, entry);
        }
        self.push_frame(t, pc, base, callee, monitor);
        let k = t.frames.len() - 1;
        self.finish_interpreted(t, base, callee, k)
    }

    /// The callee's frame on top of the caller's, which waits at `pc`.
    #[inline(always)]
    fn push_frame(
        &self,
        t: &mut Thread,
        pc: usize,
        base: usize,
        callee: MethodRef,
        monitor: Ref,
    ) {
        t.frames.last_mut().expect("the caller").pc = pc;
        self.push_callee(t, base, callee, monitor);
    }

    /// The same, the caller's pc written already.
    #[inline(always)]
    fn push_callee(
        &self,
        t: &mut Thread,
        base: usize,
        callee: MethodRef,
        monitor: Ref,
    ) {
        let class = self.classes[callee.class];
        t.frames.push(Frame {
            pc: 0,
            lp: base,
            sp: base + callee.max_locals,
            method: callee,
            class,
            monitor,
        });
    }

    /// A call of a method that has code at `entry`, whose frame the
    /// caller made sure fits: push its frame, run the code, pop the
    /// frame. If the code stops, the interpreter finishes it. The caller
    /// has written its own record's pc (chapter 17: six arguments, so
    /// that the call above can be a jump).
    fn call_compiled(
        &mut self,
        t: &mut Thread,
        base: usize,
        callee: MethodRef,
        monitor: Ref,
        entry: usize,
    ) -> u64 {
        self.push_callee(t, base, callee, monitor);
        let k = t.frames.len() - 1;
        let (status, pc, depth) = self.enter_compiled(t, entry);
        if status == DONE {
            let done = t.frames.pop().expect("the callee's frame");
            if done.monitor != 0
                && let Err(e) = self.monitor_exit(done.monitor)
            {
                self.jit_thread.pending = Some(e);
                return THROW;
            }
            return DONE;
        }
        self.stopped_in_call(t, base, callee, (status, pc, depth), k)
    }

    /// The callee's code (frame `k`) stopped at `pc` (BAIL), or a method
    /// it called threw (THROW): the exception is thrown from there, and
    /// what is left of the callee runs in the interpreter. Chapter 17:
    /// optimized code left (DEOPT), with the frames of the methods it
    /// inlined rebuilt above frame `k`.
    #[cold]
    fn stopped_in_call(
        &mut self,
        t: &mut Thread,
        base: usize,
        callee: MethodRef,
        stop: (u64, u32, u32),
        k: usize,
    ) -> u64 {
        let (status, pc, depth) = stop;
        if status == DEOPT {
            if let Some(e) = self.jit_thread.pending.take()
                && let Err(e) = self.throw(t, e, k)
            {
                self.jit_thread.pending = Some(e);
                return THROW;
            }
        } else if status == BAIL {
            self.stopped(t, k, callee, pc, depth);
        } else {
            t.frames[k].pc = pc as usize;
            let e = self.jit_thread.pending.take().expect("an exception");
            if let Err(e) = self.throw(t, e, k) {
                self.jit_thread.pending = Some(e);
                return THROW;
            }
        }
        self.finish_interpreted(t, base, callee, k)
    }

    /// Runs the callee's frame `k`, and any above it, in the interpreter
    /// to its end; its result goes where its arguments were.
    fn finish_interpreted(
        &mut self,
        t: &mut Thread,
        base: usize,
        callee: MethodRef,
        k: usize,
    ) -> u64 {
        match self.run(t, k) {
            Ok(v) => {
                if callee.ret_slots > 0 {
                    t.stack[base] = v;
                }
                DONE
            }
            Err(e) => {
                self.jit_thread.pending = Some(e);
                THROW
            }
        }
    }

    /// A native method called from compiled code, as the interpreter's
    /// `invoke!` calls one: the arguments copied out (and rewritten by a
    /// collection at the GC point before the call), an exception thrown
    /// from a frame of the native's own, for the stack trace.
    fn jit_native(
        &mut self,
        t: &mut Thread,
        pc: usize,
        base: usize,
        callee: MethodRef,
    ) -> u64 {
        if self.trace.call {
            let indent = 2 * t.frames.len();
            eprintln!("[call] {:indent$}{}", "", callee.full_name());
        }
        let mut args = t.stack[base..base + callee.arg_slots].to_vec();
        let f = t.frames.last_mut().expect("the caller");
        f.pc = pc;
        f.sp = base;
        if self.gc_wanted(0) {
            self.native_gc_point(t, callee, &mut args);
        }
        match self.call_native(callee, t, &args) {
            Ok(v) => {
                if callee.ret_slots > 0 {
                    t.stack[base] = v;
                }
                DONE
            }
            Err(e) => {
                let k = t.frames.len();
                match self.throw_from_native(t, &callee, e, k) {
                    Ok(()) => unreachable!("a native frame has no handler"),
                    Err(e) => {
                        self.jit_thread.pending = Some(e);
                        THROW
                    }
                }
            }
        }
    }

    /// Methods compiled and bail-outs so far (the tests).
    #[cfg(test)]
    pub(crate) fn jit_counts(&self) -> (usize, u64) {
        (
            self.jit.compiled.load(Relaxed),
            self.jit.bails.load(Relaxed),
        )
    }

    /// What `-Xtrace:jit` says at the end.
    pub fn jit_report(&self) -> String {
        let j = &self.jit;
        let used = j
            .cache
            .lock()
            .expect("cache")
            .as_ref()
            .map_or(0, |c| c.used());
        let b = j.bailed_at.lock().expect("bails");
        let mut at: Vec<(u64, usize)> = b
            .iter()
            .enumerate()
            .filter(|(_, n)| **n > 0)
            .map(|(o, n)| (*n, o))
            .collect();
        at.sort_unstable_by(|a, b| b.cmp(a));
        let at: Vec<String> = at
            .iter()
            .map(|(n, o)| {
                let name = classfile::bytecode::mnemonic(*o as u8);
                format!("{} {n}", name.unwrap_or("?"))
            })
            .collect();
        let mut r = format!(
            "[jit] {} methods compiled, {} not, {} bytes of code, {} \
             bail-outs to the interpreter{}{}",
            j.compiled.load(Relaxed),
            j.failed.load(Relaxed),
            used,
            j.bails.load(Relaxed),
            if at.is_empty() { "" } else { ": " },
            at.join(", ")
        );
        if self.opt.on {
            r.push('\n');
            r.push_str(&self.opt_report());
        }
        r
    }
}

/// Whether `not_callable` would refuse `m`, which it does only for a
/// conflict or an abstract method; the interpreter then throws.
fn not_callable_fast(m: MethodRef) -> bool {
    m.conflict.is_some() || m.is_abstract()
}

/// Puts `m` on the compile queue, starting the compiler thread the first
/// time. HotSpot has one or more such threads (CICompilerCount) and a
/// queue per compiler; a Java thread that asks goes on interpreting.
fn request(shared: &Arc<Shared>, m: MethodRef, tier: Tier) {
    let j = &shared.jit;
    let mut q = j.queue.lock().expect("compile queue");
    q.0.push_back((m, tier));
    if !q.1 {
        q.1 = true;
        let shared = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("cortado JIT".into())
            .spawn(move || compiler_thread(&shared));
        if spawned.is_err() {
            // No thread, no background compiling: the method stays
            // interpreted, as if the queue were long.
            q.0.clear();
        }
    }
    j.wake.notify_one();
}

/// The compiler thread: takes methods off the queue, oldest first, and
/// compiles them. It runs no Java code and touches no heap memory, so it
/// is not one of the threads a collection stops.
fn compiler_thread(shared: &Shared) {
    let j = &shared.jit;
    loop {
        let m = {
            let mut q = j.queue.lock().expect("compile queue");
            loop {
                if let Some(m) = q.0.pop_front() {
                    break m;
                }
                q = j.wake.wait(q).expect("compile queue");
            }
        };
        match m {
            (m, Tier::Template) => compile(shared, m),
            (m, Tier::Opt) => {
                crate::opt::compile_opt(shared, m, None);
            }
            (m, Tier::Osr(pc)) => {
                crate::opt::compile_opt(shared, m, Some(pc));
            }
        }
    }
}

/// Chapter 17: asks the compiler thread for OSR code of `m` at the loop
/// header `pc`, once.
pub(crate) fn request_osr(shared: &Arc<Shared>, m: MethodRef, pc: u32) {
    {
        let mut osr = m.jit.osr.lock().expect("osr");
        if osr.iter().any(|o| o.0 == pc) {
            return;
        }
        osr.push((pc, OSR_QUEUED));
    }
    request(shared, m, Tier::Osr(pc));
}

impl Vm {
    /// Chapter 19's JIT fuzzer: compiles every method of class `id` that
    /// has bytecode, as the compiler thread would, but installs and runs
    /// nothing; with the template JIT, then with the optimizing JIT.
    /// Returns how many compilations worked, and why the others did not.
    pub fn compile_class(&self, id: usize) -> (usize, Vec<String>) {
        let shared: &Shared = &self.shared;
        let class = shared.classes[id];
        let (mut done, mut refused) = (0, Vec::new());
        for &m in &class.methods {
            if m.code.is_empty() || m.intrinsic.is_some() {
                continue;
            }
            let mut env = VmEnv {
                vm: shared,
                class,
                method: m,
            };
            let method = jit::compile::Method {
                code: &m.code,
                max_locals: m.max_locals,
                max_stack: m.max_stack,
            };
            match jit::compile(&method, &mut env) {
                Ok(_) => done += 1,
                Err(why) => refused.push(why),
            }
            match crate::opt::compile_only(shared, m) {
                Ok(()) => done += 1,
                Err(why) => refused.push(format!("opt: {why}")),
            }
        }
        (done, refused)
    }
}

/// Compiles `m` and installs its code; afterwards its state is COMPILED
/// with an entry, or FAILED.
fn compile(shared: &Shared, m: MethodRef) {
    let j = &shared.jit;
    let start = Instant::now();
    let r = if j.full.load(Relaxed) {
        Err("the code cache is full".to_string())
    } else if m.code.is_empty() || m.intrinsic.is_some() {
        Err("no bytecode".to_string())
    } else {
        let mut env = VmEnv {
            vm: shared,
            class: shared.classes[m.class],
            method: m,
        };
        let method = jit::compile::Method {
            code: &m.code,
            max_locals: m.max_locals,
            max_stack: m.max_stack,
        };
        jit::compile(&method, &mut env)
    };
    let entry = match r {
        Ok(c) => install(shared, m, &c, start),
        Err(why) => {
            j.failed.fetch_add(1, Relaxed);
            if shared.trace.jit {
                trace_jit(format!(
                    "[jit] not compiled: {}.{}{}: {why}",
                    m.class_name.replace('/', "."),
                    m.name,
                    m.descriptor
                ));
            }
            0
        }
    };
    if entry != 0 {
        // Chapter 17: optimized code, if it got there first, keeps the
        // entry; the template code waits in `template` for the day it is
        // thrown away.
        m.jit.template.store(entry, Release);
        let _ = m.jit.entry.compare_exchange(0, entry, AcqRel, Acquire);
        if !shared.opt.on {
            // Nothing will count its calls for the optimizing JIT.
            m.jit.opt_state.store(crate::opt::FAILED, Relaxed);
        }
        m.jit.state.store(COMPILED, Release);
    } else {
        m.jit.state.store(FAILED, Release);
    }
}

/// Copies code into the cache, made on first use. A full cache stops the
/// compiler, as HotSpot's does ("CodeCache is full. Compiler has been
/// disabled."). Both tiers install here (chapter 17).
pub(crate) fn cache_install(shared: &Shared, code: &[u8]) -> Option<usize> {
    let j = &shared.jit;
    let mut cache = j.cache.lock().expect("code cache");
    if cache.is_none() {
        *cache = Some(CodeCache::new(CACHE_SIZE).expect("a code cache"));
    }
    let cache = cache.as_mut().expect("a code cache");
    let e = cache.install(code);
    if e.is_none() && !j.full.swap(true, Relaxed) {
        eprintln!("cortado: the code cache is full");
    }
    e
}

/// A line of `-Xjit:perfmap`'s file, for perf.
pub(crate) fn perf_map(
    shared: &Shared,
    entry: usize,
    len: usize,
    m: MethodRef,
    tier: &str,
) {
    if let Some(f) = &mut *shared.jit.perf_map.lock().expect("perf map") {
        use std::io::Write;
        let _ = writeln!(f, "{entry:x} {len:x} {}{tier}", m.full_name());
    }
}

/// Copies the code into the cache and says so. Returns the entry, 0 if
/// none.
fn install(
    shared: &Shared,
    m: MethodRef,
    c: &jit::Compiled,
    start: Instant,
) -> usize {
    let j = &shared.jit;
    let Some(entry) = cache_install(shared, &c.code) else {
        return 0;
    };
    let n = j.compiled.fetch_add(1, Ordering::Relaxed) + 1;
    perf_map(shared, entry, c.code.len(), m, "");
    if j.dump {
        let name = format!(
            "jit-dump/{n}-{}.{}.bin",
            m.class_name.replace('/', "."),
            m.name.replace(['<', '>'], "_")
        );
        let _ = std::fs::create_dir_all("jit-dump");
        let _ = std::fs::write(name, &c.code);
    }
    if shared.trace.jit {
        let left: Vec<String> = c
            .left
            .iter()
            .map(|(o, n)| {
                let name = classfile::bytecode::mnemonic(*o);
                format!("{}x{n}", name.unwrap_or("?"))
            })
            .collect();
        let (calls, loops) =
            (m.jit.calls.load(Relaxed), m.jit.backedges.load(Relaxed));
        trace_jit(format!(
            "[jit] {:8.3} {n:5} {}::{} ({} bytes) after {calls} calls \
             and {loops} back edges: {} bytes of code in {} us, {} helper \
             calls, {} polls{}{}",
            j.ms(start),
            m.class_name.replace('/', "."),
            m.name,
            m.code.len(),
            c.code.len(),
            start.elapsed().as_micros(),
            c.helpers,
            c.polls,
            if left.is_empty() { "" } else { ", left: " },
            left.join(" "),
        ));
    }
    entry
}
