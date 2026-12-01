//! The optimizing JIT's side of the VM (chapter 17): what the compiler
//! is told (`VmOpt`, the jit crate's `OptEnv`), what is kept of each
//! compiled method (`OptCode`), and the three things the VM does for
//! code that no longer keeps the interpreter's frame:
//!
//! - **Deoptimization** (Hölzle, Chambers and Ungar, PLDI 1992). When a
//!   check fails, a call comes back with an exception, or the code is
//!   invalidated under a running activation, `opt_deopt` rebuilds the
//!   interpreter frames that the compiled frame stands for (one per
//!   inlined method) from the site's description, and the interpreter
//!   finishes the work. Compiled code never throws.
//! - **Class hierarchy analysis.** A virtual call whose receiver class has
//!   one implementation among the loaded classes is called directly or
//!   inlined, and the assumption is recorded. Linking a class that
//!   breaks it (`opt_class_linked`) makes the code not entrant: no new
//!   call enters it. Activations running it leave at their next call
//!   return or safepoint poll, and before the new class is initialized
//!   (before any object of it can exist) a safepoint makes every thread
//!   reach one (`opt_handshake`).
//! - **Oop maps** for the collector (`opt_ref_slots`): a compiled frame's
//!   references are in the slots its site lists.
//!
//! While compiled code calls out, its frame's record carries `OPT_TAG`
//! and the site in its pc, so the collector and stack traces (`expand`)
//! know what the frame holds and which methods it stands for.
//!
//! What threads share: the codes and the dependencies (`Opt`, in
//! `Shared`), each method's optimized state (atomics in `MethodJit`).
//! Compiling happens on chapter 16's compiler thread (or, with
//! `-Xjit:sync`, on the thread that asks); deoptimizing on the thread
//! whose frame it is.
use crate::class::{ClassId, ClassRef, Entry, Loader, MethodRef, State};
use crate::heap::Ref;
use crate::interp::{Frame, Thread};
use crate::jit::{CallSite, Target as SiteTarget};
use crate::object;
use crate::op;
use crate::runtime::{Shared, Vm};
use classfile::Constant as PoolConstant;
use classfile::access;
use classfile::descriptor::{self, FieldType};
use jit::ir::{CallKind, Intr, MethodId, Ty};
use jit::opt::{
    CallReq, Constant, Helpers, Invoke, Loc, MethodInfo, OptEnv, Options,
    SiteKind, Target,
};
use jit::{BAIL, DEOPT, DONE};
use std::cell::RefCell;
use std::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Instant;

/// A frame record's pc with this bit set is not a pc: it names a site
/// of optimized code, `code << 32 | site`.
pub(crate) const OPT_TAG: usize = 1 << 63;

/// Times a compiled method may leave for the interpreter before it is
/// thrown away and compiled again, with what the interpreter resolved
/// meanwhile (HotSpot's PerMethodTrapLimit is 100; ours is lower, since
/// our traps are mostly "not resolved yet").
const TRAP_LIMIT: u32 = 10;
/// Recompilations before a method stays with the template JIT
/// (HotSpot: PerMethodRecompilationCutoff).
const RECOMPILE_LIMIT: u32 = 4;

/// A method's way through the optimizing tier (`MethodJit::opt_state`).
pub(crate) const NONE: u8 = 0;
pub(crate) const QUEUED: u8 = 1;
pub(crate) const COMPILED: u8 = 2;
pub(crate) const FAILED: u8 = 3;

/// One interpreter frame a site stands for, with the VM's methods.
pub(crate) struct VmScope {
    pub method: MethodRef,
    pub pc: u32,
    pub locals: Vec<Loc>,
    pub stack: Vec<Loc>,
}

pub(crate) struct VmSite {
    pub kind: SiteKind,
    pub scopes: Vec<VmScope>,
    pub refs: Vec<u16>,
}

/// A method's optimized code, kept as long as the VM: code is never
/// freed, and activations may still be running it after it is
/// invalidated.
pub(crate) struct OptCode {
    pub id: u32,
    pub method: MethodRef,
    pub entry: usize,
    pub frame_slots: usize,
    /// The loop header of an OSR compilation.
    pub osr: Option<u32>,
    pub sites: Vec<VmSite>,
    /// Not zero once invalidated: compiled code reads it after calls.
    pub invalid: &'static AtomicU8,
    pub traps: AtomicU32,
}

/// An assumption of class hierarchy analysis: every linked class that
/// is a subclass of `class` selects `method` at vtable slot `index`.
struct Dep {
    class: ClassId,
    index: usize,
    method: MethodRef,
    codes: Vec<u32>,
}

/// The optimizing JIT's state that every thread shares (`Shared::opt`).
#[derive(Default)]
pub(crate) struct Opt {
    /// `-Xjit:opt`.
    pub on: bool,
    /// Calls before a method is compiled by this tier.
    pub threshold: u32,
    /// `-Xjit:noinline` turns inlining off.
    pub inline: bool,
    /// `-Xjit:noosr` turns on-stack replacement off.
    pub osr: bool,
    /// Chapter 18: `-Xjit:nopasses` turns off the check elimination,
    /// `noregs` the register allocator (chapter 17's slots instead).
    pub optimize: bool,
    pub registers: bool,
    /// Every compilation, by its number; None while it is compiled, and
    /// for one that failed.
    codes: RwLock<Vec<Option<&'static OptCode>>>,
    deps: Mutex<Vec<Dep>>,
    /// Code was invalidated by a class being linked: a safepoint is owed
    /// before the next class is initialized.
    handshake: AtomicBool,
    pub compiled: AtomicUsize,
    pub failed: AtomicUsize,
    pub deopts: AtomicU64,
    pub invalidated: AtomicUsize,
    pub bytes: AtomicUsize,
    pub polls: AtomicU64,
}

impl Opt {
    /// The code numbered `id` (a frame record's tag names it).
    pub(crate) fn code(&self, id: usize) -> &'static OptCode {
        self.codes.read().expect("codes")[id].expect("installed code")
    }

    /// A number for a compilation about to start: the code embeds it.
    fn reserve(&self) -> u32 {
        let mut c = self.codes.write().expect("codes");
        c.push(None);
        (c.len() - 1) as u32
    }
}

fn ty_of(t: &FieldType) -> Ty {
    match t {
        FieldType::Long => Ty::J,
        FieldType::Float => Ty::F,
        FieldType::Double => Ty::D,
        FieldType::Object(_) | FieldType::Array(_) => Ty::A,
        _ => Ty::I,
    }
}

fn u2(code: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([code[at], code[at + 1]])
}

/// The methods the compiler replaces with its own code (chapter 18).
fn intrinsic(m: MethodRef) -> Option<Intr> {
    Some(
        match (&*m.class_name, m.name.as_str(), m.descriptor.as_str()) {
            ("java/lang/Math", "min", "(II)I") => Intr::MinI,
            ("java/lang/Math", "max", "(II)I") => Intr::MaxI,
            ("java/lang/Math", "abs", "(I)I") => Intr::AbsI,
            ("java/lang/Math", "min", "(JJ)J") => Intr::MinJ,
            ("java/lang/Math", "max", "(JJ)J") => Intr::MaxJ,
            ("java/lang/Math", "abs", "(J)J") => Intr::AbsJ,
            ("java/lang/Math", "abs", "(D)D") => Intr::AbsD,
            ("java/lang/Math" | "java/lang/StrictMath", "sqrt", "(D)D") => {
                Intr::Sqrt
            }
            ("java/lang/StringLatin1", "equals", "([B[B)Z") => Intr::BytesEqual,
            ("java/lang/System", "arraycopy", _) => Intr::ArrayCopy,
            _ => return None,
        },
    )
}

/// Whether `sub` is `sup` or a subclass of it.
fn extends(vm: &Shared, sub: ClassId, sup: ClassId) -> bool {
    let mut c = Some(sub);
    while let Some(k) = c {
        if k == sup {
            return true;
        }
        c = vm.classes[k].super_class;
    }
    false
}

/// Class hierarchy analysis: the one method every linked concrete class
/// that is `class` or a subclass of it selects at vtable slot `index`,
/// if there is one. HotSpot keeps subclass lists for this; we walk the
/// class table.
fn unique(vm: &Shared, class: ClassId, index: usize) -> Option<MethodRef> {
    let mut found: Option<MethodRef> = None;
    for c in vm.classes.iter() {
        if c.state.get() == State::Loaded
            || c.is_interface()
            || c.is_abstract()
            || c.array.is_some()
            || !extends(vm, c.id, class)
        {
            continue;
        }
        let m = *c.vtable().get(index)?;
        match found {
            None => found = Some(m),
            Some(f) if std::ptr::eq(f, m) => {}
            Some(_) => return None,
        }
    }
    found.filter(|m| !m.is_abstract())
}

/// What the compiler learns from the VM, for one compilation. It reads
/// only what is settled (resolved entries, linked classes) and never the
/// heap, so the compiler thread may ask while Java threads run.
struct VmOpt<'a> {
    vm: &'a Shared,
    /// The compiler's MethodIds are indexes here.
    methods: RefCell<Vec<MethodRef>>,
    /// Assumptions made, by the compiler's dependency numbers.
    deps: RefCell<Vec<(ClassId, usize, MethodRef)>>,
    code_id: u32,
    invalid: usize,
}

impl VmOpt<'_> {
    fn id(&self, m: MethodRef) -> MethodId {
        let mut ms = self.methods.borrow_mut();
        if let Some(i) = ms.iter().position(|x| std::ptr::eq(*x, m)) {
            return i;
        }
        ms.push(m);
        ms.len() - 1
    }

    fn get(&self, m: MethodId) -> MethodRef {
        self.methods.borrow()[m]
    }

    fn class_of(&self, m: MethodRef) -> ClassRef {
        self.vm.classes[m.class]
    }

    fn array_class(&self, loader: Loader, name: String) -> Option<ClassId> {
        self.vm
            .by_name
            .lock()
            .expect("by_name")
            .get(&(loader, name))
            .copied()
    }
}

impl OptEnv for VmOpt<'_> {
    fn method(&self, id: MethodId) -> MethodInfo {
        let m = self.get(id);
        let d = descriptor::method(&m.descriptor);
        let mut params = Vec::new();
        if !m.is_static() {
            params.push(Ty::A);
        }
        let ret = match &d {
            Some(d) => {
                params.extend(d.params.iter().map(ty_of));
                d.ret.as_ref().map_or(Ty::V, ty_of)
            }
            None => Ty::V,
        };
        // Methods whose frames the VM looks for on the stack are never
        // inlined: they must keep frames of their own. Nor are
        // synchronized ones: the call takes their lock.
        let inline = !m.code.is_empty()
            && !m.is_native()
            && !m.is_abstract()
            && !m.is_synchronized()
            && !m.caller_sensitive
            && m.intrinsic.is_none()
            && &*m.class_name != "java/security/AccessController";
        MethodInfo {
            name: format!(
                "{}.{}{}",
                m.class_name.replace('/', "."),
                m.name,
                m.descriptor
            ),
            code: m.code.to_vec(),
            max_locals: m.max_locals,
            max_stack: m.max_stack,
            params,
            ret,
            is_static: m.is_static(),
            inline: inline && self.vm.opt.inline,
        }
    }

    fn invoke(&mut self, id: MethodId, pc: usize) -> Option<Invoke> {
        let m = self.get(id);
        let class = self.class_of(m);
        let opcode = m.code[pc];
        let index = usize::from(u2(&m.code, pc + 1));
        // A method a call names directly; invokestatic's are cached once
        // their class is initialized (chapter 8), so no check is needed.
        let direct = |t: MethodRef| t.intrinsic.is_none() && !t.is_abstract();
        let (resolved, target) = if opcode == op::INVOKESPECIAL {
            // invokespecial's own cache (chapter 16).
            let t = *class.special[index].get()?;
            if !direct(t) {
                return None;
            }
            (t, Target::Special(self.id(t)))
        } else {
            match *class.cache[index].get()? {
                // Chapter 18: a few library methods are instructions.
                Entry::Method(t)
                    if opcode == op::INVOKESTATIC && intrinsic(t).is_some() =>
                {
                    let x = intrinsic(t).expect("an intrinsic");
                    (t, Target::Intrinsic(x))
                }
                Entry::Method(t) if direct(t) => {
                    if opcode == op::INVOKESTATIC {
                        (t, Target::Static(self.id(t)))
                    } else {
                        (t, Target::Special(self.id(t)))
                    }
                }
                Entry::Virtual(t, i) if t.intrinsic.is_none() => {
                    let final_ = t.access & access::FINAL != 0
                        || self.class_of(t).access() & access::FINAL != 0;
                    if final_ && !t.is_abstract() {
                        (t, Target::Special(self.id(t)))
                    } else {
                        let u = unique(self.vm, t.class, i).map(|u| {
                            let mut deps = self.deps.borrow_mut();
                            deps.push((t.class, i, u));
                            (u, (deps.len() - 1) as u64)
                        });
                        let unique = u.map(|(u, d)| (self.id(u), d));
                        let index = i as u32;
                        (t, Target::Virtual { index, unique })
                    }
                }
                Entry::Interface(t, ..) => (t, Target::Interface),
                _ => return None,
            }
        };
        let d = descriptor::method(&resolved.descriptor)?;
        let mut args = Vec::new();
        if opcode != op::INVOKESTATIC {
            args.push(Ty::A);
        }
        args.extend(d.params.iter().map(ty_of));
        let ret = d.ret.as_ref().map_or(Ty::V, ty_of);
        Some(Invoke { args, ret, target })
    }

    fn field(&self, id: MethodId, pc: usize) -> Option<jit::Field> {
        let m = self.get(id);
        let class = self.class_of(m);
        let opcode = m.code[pc];
        let index = u2(&m.code, pc + 1);
        let is_static = matches!(opcode, op::GETSTATIC | op::PUTSTATIC);
        let Some(Entry::Field(f)) = class.cache[usize::from(index)].get()
        else {
            return None;
        };
        if f.is_static != is_static {
            return None;
        }
        let statics = if is_static {
            let c = &self.vm.classes[f.class];
            if c.state.get() != State::Initialized {
                return None;
            }
            Some(c.statics.addr())
        } else {
            None
        };
        let weak = crate::heap::WEAK_VOLATILE.load(Relaxed);
        Some(jit::Field {
            offset: i32::try_from(f.offset).ok()?,
            kind: crate::jit::kind_of(f.kind),
            statics,
            volatile: f.volatile && !weak,
        })
    }

    fn constant(&self, id: MethodId, pc: usize) -> Option<Constant> {
        let m = self.get(id);
        let class = self.class_of(m);
        let index = if m.code[pc] == op::LDC {
            u16::from(m.code[pc + 1])
        } else {
            u2(&m.code, pc + 1)
        };
        Some(match class.pool().get(index)? {
            PoolConstant::Integer(v) => Constant::Int(*v),
            PoolConstant::Float(v) => Constant::Float(*v),
            PoolConstant::Long(v) => Constant::Long(*v),
            PoolConstant::Double(v) => Constant::Double(*v),
            PoolConstant::String { .. } | PoolConstant::Class { .. } => {
                match class.cache[usize::from(index)].get()? {
                    // The cell lives as long as the class.
                    Entry::Ref(cell) => Constant::Cell(cell.addr()),
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    fn class(&self, id: MethodId, pc: usize) -> Option<u32> {
        let m = self.get(id);
        let class = self.class_of(m);
        let opcode = m.code[pc];
        let vm = self.vm;
        let cached = |index: u16| match class.cache[usize::from(index)].get() {
            Some(Entry::Class(c)) => Some(*c),
            _ => None,
        };
        let id = match opcode {
            op::NEW => {
                let c = cached(u2(&m.code, pc + 1))?;
                if vm.classes[c].state.get() != State::Initialized {
                    return None;
                }
                c
            }
            op::NEWARRAY => {
                let k = object::Kind::from_atype(m.code[pc + 1])?;
                self.array_class(Loader::Boot, format!("[{}", k.letter()))?
            }
            op::ANEWARRAY => {
                let c = class.pool().class_name(u2(&m.code, pc + 1))?;
                let name = if c.starts_with('[') {
                    format!("[{c}")
                } else {
                    format!("[L{c};")
                };
                self.array_class(class.loader, name)?
            }
            _ => cached(u2(&m.code, pc + 1))?,
        };
        Some(id as u32)
    }

    fn boolean_array(&self) -> Option<u32> {
        let id = self.array_class(Loader::Boot, "[Z".to_string())?;
        Some(id as u32)
    }

    fn call_site(&mut self, req: &CallReq) -> u64 {
        let m = self.get(req.method);
        let class = self.class_of(m);
        let target = match &req.kind {
            CallKind::Direct(t) => {
                let t = self.get(*t);
                SiteTarget::Direct(t, !t.is_static())
            }
            CallKind::Virtual(i) => SiteTarget::Virtual(*i as usize),
            CallKind::Interface => {
                let index = u2(&m.code, req.pc as usize + 1);
                match class.cache[usize::from(index)].get() {
                    Some(&Entry::Interface(mr, named, at)) => {
                        SiteTarget::Interface(mr, named, at)
                    }
                    _ => unreachable!("an interface call is resolved"),
                }
            }
        };
        let tag = OPT_TAG | (self.code_id as usize) << 32 | req.site as usize;
        let site = CallSite::new(tag, req.args, target);
        // Leaked, as the template JIT's are: it lives as long as the
        // code that points to it.
        let p: *const CallSite = Box::leak(Box::new(site));
        p as u64
    }

    fn helpers(&self) -> Helpers {
        crate::jit_rt::opt_helpers()
    }

    fn code_id(&self) -> u32 {
        self.code_id
    }

    fn invalid_flag(&self) -> usize {
        self.invalid
    }
}

/// Masks a value read from a register or slot to what an interpreter
/// slot holds for its type.
fn slot_bits(v: u64, ty: Ty) -> u64 {
    match ty {
        Ty::I | Ty::A | Ty::F => v & 0xffff_ffff,
        _ => v,
    }
}

/// Compiles `m` with the optimizing JIT and installs the code; its
/// entry, 0 if it could not be compiled. `osr`: an OSR compilation at
/// that loop header. Runs on the compiler thread (or, with -Xjit:sync,
/// on the thread that asked).
pub(crate) fn compile_opt(
    shared: &Shared,
    m: MethodRef,
    osr: Option<u32>,
) -> usize {
    let start = Instant::now();
    let o = &shared.opt;
    let id = o.reserve();
    let invalid: &'static AtomicU8 = Box::leak(Box::new(AtomicU8::new(0)));
    let options = Options {
        osr_pc: osr.map(|p| p as usize),
        print_ir: shared.trace.ir,
        optimize: o.optimize,
        registers: o.registers,
        ..Options::default()
    };
    let mut env = VmOpt {
        vm: shared,
        methods: RefCell::new(Vec::new()),
        deps: RefCell::new(Vec::new()),
        code_id: id,
        invalid: invalid.as_ptr() as usize,
    };
    let me = env.id(m);
    let r = if m.code.is_empty() || m.intrinsic.is_some() {
        Err("no bytecode".to_string())
    } else {
        jit::opt::compile_opt(&mut env, me, options)
    };
    let methods = env.methods.into_inner();
    let assumed = env.deps.into_inner();
    let c = match r {
        Ok(c) => c,
        Err(why) => return opt_failed(shared, m, osr, &why),
    };
    let scopes = |s: &jit::opt::Site| {
        s.scopes
            .iter()
            .map(|f| VmScope {
                method: methods[f.method],
                pc: f.pc,
                locals: f.locals.clone(),
                stack: f.stack.clone(),
            })
            .collect()
    };
    let sites = c
        .sites
        .iter()
        .map(|s| VmSite {
            kind: s.kind.clone(),
            refs: s.refs.clone(),
            scopes: scopes(s),
        })
        .collect();
    // The assumptions are checked again under the lock that linking
    // takes too (opt_class_linked), so a class linked while this method
    // was compiled is seen either here or there (HotSpot validates its
    // dependencies when it installs code, under the Compile_lock).
    let mut deps = o.deps.lock().expect("deps");
    for d in &c.deps {
        let (class, index, method) = assumed[*d as usize];
        if unique(shared, class, index).is_none_or(|u| !std::ptr::eq(u, method))
        {
            drop(deps);
            let why = "a class hierarchy assumption broke while compiling";
            return opt_failed(shared, m, osr, why);
        }
    }
    let Some(entry) = crate::jit::cache_install(shared, &c.code) else {
        drop(deps);
        return opt_failed(shared, m, osr, "the code cache is full");
    };
    let code: &'static OptCode = Box::leak(Box::new(OptCode {
        id,
        method: m,
        entry,
        frame_slots: c.frame_slots,
        osr,
        sites,
        invalid,
        traps: AtomicU32::new(0),
    }));
    o.codes.write().expect("codes")[id as usize] = Some(code);
    for d in &c.deps {
        let (class, index, method) = assumed[*d as usize];
        let at = deps.iter().position(|x| {
            x.class == class
                && x.index == index
                && std::ptr::eq(x.method, method)
        });
        let at = at.unwrap_or_else(|| {
            deps.push(Dep {
                class,
                index,
                method,
                codes: Vec::new(),
            });
            deps.len() - 1
        });
        deps[at].codes.push(id);
    }
    // The frame's size first, then the entry, with release: a thread
    // that sees the entry sees a frame size large enough for it. It
    // only ever grows.
    let j = &m.jit;
    match osr {
        None => {
            j.frame.fetch_max(c.frame_slots, Release);
            j.entry.store(entry, Release);
            j.opt_state.store(COMPILED, Release);
        }
        Some(pc) => {
            let mut osr = j.osr.lock().expect("osr");
            osr.retain(|o| o.0 != pc);
            osr.push((pc, id));
        }
    }
    drop(deps);
    o.compiled.fetch_add(1, Relaxed);
    o.bytes.fetch_add(c.code.len(), Relaxed);
    crate::jit::perf_map(shared, entry, c.code.len(), m, " [opt]");
    if shared.jit.dump {
        // Chapter 18: -Xjit:dump writes optimized code too.
        let name = format!(
            "jit-dump/{id}-opt-{}.{}.bin",
            m.class_name.replace('/', "."),
            m.name.replace(['<', '>'], "_")
        );
        let _ = std::fs::create_dir_all("jit-dump");
        let _ = std::fs::write(name, &c.code);
    }
    if shared.trace.jit {
        let (calls, loops) = (j.calls.load(Relaxed), j.backedges.load(Relaxed));
        let mut lines = format!(
            "[jit] {:8.3} {:5} opt {}::{}{} ({} bytes) after {calls} calls \
             and {loops} back edges: {} bytes of code in {} us, frame {} \
             slots, {} sites; checks removed: {} null, {} range",
            shared.jit.ms(start),
            id,
            m.class_name.replace('/', "."),
            m.name,
            osr.map_or(String::new(), |p| format!(" OSR @ {p}")),
            m.code.len(),
            c.code.len(),
            start.elapsed().as_micros(),
            c.frame_slots,
            c.sites.len(),
            c.stats.null_checks,
            c.stats.range_checks,
        );
        for n in &c.notes {
            lines.push_str(&format!("\n[jit]   {n}"));
        }
        crate::jit::trace_jit(lines);
    }
    if let Some(ir) = &c.ir {
        eprintln!("[ir] {}", m.full_name());
        eprint!("{ir}");
    }
    entry
}

/// Chapter 19's JIT fuzzer: runs the optimizing compiler on `m`, with
/// every pass and the register allocator, and throws the code away. No
/// number is reserved, no dependency recorded, nothing installed.
pub(crate) fn compile_only(
    shared: &Shared,
    m: MethodRef,
) -> Result<(), String> {
    let mut env = VmOpt {
        vm: shared,
        methods: RefCell::new(Vec::new()),
        deps: RefCell::new(Vec::new()),
        code_id: 0,
        invalid: 0,
    };
    let me = env.id(m);
    jit::opt::compile_opt(&mut env, me, Options::default()).map(|_| ())
}

/// A compilation that did not work out: the method stays with what it
/// has (an OSR request is not repeated for that loop).
fn opt_failed(
    shared: &Shared,
    m: MethodRef,
    osr: Option<u32>,
    why: &str,
) -> usize {
    shared.opt.failed.fetch_add(1, Relaxed);
    match osr {
        None => m.jit.opt_state.store(FAILED, Release),
        Some(pc) => {
            let mut o = m.jit.osr.lock().expect("osr");
            o.retain(|o| o.0 != pc);
            o.push((pc, u32::MAX));
        }
    }
    if shared.trace.jit {
        crate::jit::trace_jit(format!(
            "[jit] opt: not compiled: {}: {why}",
            m.full_name()
        ));
    }
    0
}

/// Throws code away: no new call enters it (HotSpot: "made not
/// entrant"); activations running it leave at their next call return or
/// safepoint poll, where they read `invalid`.
fn invalidate(shared: &Shared, code: &OptCode, why: &str) {
    if code.invalid.swap(1, AcqRel) != 0 {
        return;
    }
    let m = code.method;
    let j = &m.jit;
    let n = j.recompiles.fetch_add(1, Relaxed) + 1;
    match code.osr {
        None => {
            // New calls go to the template code, or the interpreter.
            let template = j.template.load(Acquire);
            let _ = j
                .entry
                .compare_exchange(code.entry, template, AcqRel, Acquire);
            j.calls.store(0, Relaxed);
            let next = if n >= RECOMPILE_LIMIT { FAILED } else { NONE };
            j.opt_state.store(next, Release);
        }
        Some(_) => j.osr.lock().expect("osr").retain(|o| o.1 != code.id),
    }
    shared.opt.invalidated.fetch_add(1, Relaxed);
    if shared.trace.jit {
        crate::jit::trace_jit(format!(
            "[jit] made not entrant: {} ({why})",
            m.full_name()
        ));
    }
}

impl Vm {
    /// Whether a method called `calls` times, with `backedges` backward
    /// branches, is hot enough for this tier: HotSpot's tier 4
    /// predicate (i > 5000, or i > 600 and i + b > 15000), scaled.
    pub(crate) fn hot_opt(&self, calls: u32, backedges: u32) -> bool {
        let n = self.opt.threshold;
        calls > n
            || (calls > n * 3 / 25 && calls.saturating_add(backedges) > 3 * n)
    }

    /// Chapter 17's hook in linking (loader.rs): class `id` was just
    /// linked, and may break what class hierarchy analysis assumed.
    pub(crate) fn opt_class_linked(&self, id: ClassId) {
        let o = &self.opt;
        if !o.on {
            return;
        }
        let c = self.classes[id];
        if c.is_interface() || c.is_abstract() {
            return;
        }
        let mut broken = Vec::new();
        {
            let mut deps = o.deps.lock().expect("deps");
            for d in deps.iter_mut() {
                if d.codes.is_empty() || !extends(&self.shared, id, d.class) {
                    continue;
                }
                let same = c
                    .vtable()
                    .get(d.index)
                    .is_some_and(|m| std::ptr::eq(*m, d.method));
                if !same {
                    broken.push((std::mem::take(&mut d.codes), d.method));
                }
            }
        }
        for (codes, m) in broken {
            let why = format!(
                "{} overrides {}",
                c.name.replace('/', "."),
                m.full_name()
            );
            for code in codes {
                invalidate(&self.shared, o.code(code as usize), &why);
            }
            o.handshake.store(true, Release);
        }
    }

    /// Chapter 17's hook in initialization (init.rs), before a class's
    /// initializer runs: if linking invalidated code, every thread is
    /// brought to a safepoint first. A thread running that code stops at
    /// a poll and leaves it there (`opt_safepoint`); one waiting in a
    /// call leaves when the call returns. So no compiled code that
    /// assumed the class did not exist runs once an object of it can
    /// exist. HotSpot deoptimizes at a safepoint (or handshake) too:
    /// Deoptimization::deoptimize_all_marked.
    pub(crate) fn opt_handshake(&mut self, t: &mut Thread) {
        // A safepoint the collector of another thread runs meanwhile
        // does not count: it does not stop threads inside Java code that
        // Rust called. Three tries, then the polls alone.
        for _ in 0..3 {
            if !self.opt.handshake.load(Acquire) {
                return;
            }
            if let Some(w) = self.stop_the_world(t) {
                self.opt.handshake.store(false, Release);
                self.resume_the_world_after(w, "Deoptimize");
                return;
            }
        }
    }

    /// The deopt helper (jit_rt.rs): compiled code `code` stopped at
    /// `site`, its registers saved in `regs`; `status` says why: BAIL
    /// (run the instruction in the interpreter), THROW (a call threw; the
    /// exception is pending) or DONE (a call returned, but the code was
    /// invalidated). Rebuilds the interpreter's frames in place of the
    /// compiled one.
    pub(crate) fn opt_deopt(
        &mut self,
        t: &mut Thread,
        regs: &[u64; 32],
        code: u32,
        site: u32,
        status: u64,
    ) -> u64 {
        let oc = self.opt.code(code as usize);
        let s = &oc.sites[site as usize];
        let k = t.frames.len() - 1;
        let lp = t.frames[k].lp;
        let read = |t: &Thread, l: &Loc| -> Option<u64> {
            Some(match *l {
                Loc::Top => 0,
                Loc::Hi => return None,
                Loc::Const(c) => c,
                Loc::Reg(r, ty) => slot_bits(regs[usize::from(r)], ty),
                Loc::Xmm(x, ty) => slot_bits(regs[16 + usize::from(x)], ty),
                Loc::Slot(n, ty) => slot_bits(t.stack[lp + usize::from(n)], ty),
            })
        };
        // Every value first: the frames are rebuilt over the slots the
        // values are read from.
        type Rebuilt = (MethodRef, usize, Vec<Option<u64>>, Vec<Option<u64>>);
        let mut frames: Vec<Rebuilt> = s
            .scopes
            .iter()
            .map(|sc| {
                let locals = sc.locals.iter().map(|l| read(t, l)).collect();
                let stack = sc.stack.iter().map(|l| read(t, l)).collect();
                (sc.method, sc.pc as usize, locals, stack)
            })
            .collect();
        let reason = match (&s.kind, status) {
            (
                SiteKind::Call {
                    out,
                    arg_slots,
                    ret,
                },
                DONE,
            ) => {
                // After the call: its arguments are gone, its result is
                // on the stack, and the invoke is done.
                let (m, pc, _, stack) = frames.last_mut().expect("a scope");
                let keep = stack.len() - arg_slots;
                stack.truncate(keep);
                if *ret != Ty::V {
                    stack.push(Some(t.stack[lp + out]));
                    if ret.slots() == 2 {
                        stack.push(None);
                    }
                }
                *pc += crate::jit::invoke_len(m.code[*pc]);
                "invalidated during a call"
            }
            (SiteKind::Call { .. }, jit::THROW) => "a call threw",
            (SiteKind::Call { .. }, _) => "the interpreter makes this call",
            (SiteKind::Leave, _) => "not compiled: the interpreter runs it",
            (SiteKind::Gc, _) if oc.invalid.load(Acquire) != 0 => {
                "invalidated at a GC point"
            }
            (SiteKind::Gc, _) => "the VM left it to the interpreter",
            (SiteKind::Poll, _) => "invalidated at a safepoint",
            (SiteKind::Lock, _) => "the interpreter takes the lock",
            _ => "a check failed",
        };
        let mut at = lp;
        let n = frames.len();
        for (j, (m, pc, locals, stack)) in frames.into_iter().enumerate() {
            for (i, v) in locals.iter().enumerate() {
                if let Some(v) = v {
                    t.stack[at + i] = *v;
                }
            }
            let sb = at + m.max_locals;
            for (i, v) in stack.iter().enumerate() {
                if let Some(v) = v {
                    t.stack[sb + i] = *v;
                }
            }
            let sp = sb + stack.len();
            if j == 0 {
                let f = &mut t.frames[k];
                f.pc = pc;
                f.sp = sp;
            } else {
                t.frames.push(Frame {
                    method: m,
                    class: self.classes[m.class],
                    pc,
                    lp: at,
                    sp,
                    monitor: 0,
                });
            }
            at = sp;
        }
        self.opt.deopts.fetch_add(1, Relaxed);
        if self.trace.jit {
            let inner = &s.scopes[n - 1];
            crate::jit::trace_jit(format!(
                "[jit] deopt {} at pc {} ({reason}): {n} interpreter \
                 frame{}",
                inner.method.full_name(),
                inner.pc,
                if n == 1 { "" } else { "s" }
            ));
        }
        let counted =
            matches!(s.kind, SiteKind::Trap | SiteKind::Leave | SiteKind::Gc);
        if counted && oc.invalid.load(Acquire) == 0 {
            let traps = oc.traps.fetch_add(1, Relaxed) + 1;
            if traps >= TRAP_LIMIT {
                invalidate(&self.shared, oc, "too many traps");
            }
        }
        DEOPT
    }

    /// Whether the interpreter, at a backward branch of `m`, should look
    /// for OSR code: after HotSpot's Tier4BackEdgeThreshold (40000, eight
    /// times the tier's call threshold), every 256th branch.
    #[inline(always)]
    pub(crate) fn osr_wanted(&self, m: MethodRef) -> bool {
        let b = m.jit.backedges();
        self.opt.osr
            && b.is_multiple_of(256)
            && b >= self.opt.threshold.saturating_mul(8)
    }

    /// On-stack replacement: the top frame, interpreted, is at the loop
    /// header `pc` with its operand stack empty; optimized code compiled
    /// for that header reads its locals and runs the rest of the method.
    /// Some(v): the frame at `base` returned v. None: carry on with the
    /// top frame. Without code yet, it asks for it (the compiler thread
    /// compiles it, unless -Xjit:sync) and carries on interpreting.
    pub(crate) fn jit_osr(
        &mut self,
        t: &mut Thread,
        base: usize,
        pc: usize,
    ) -> Result<Option<u64>, crate::abort::Abort> {
        let k = t.frames.len() - 1;
        let m = t.frames[k].method;
        if t.frames[k].sp != t.frames[k].lp + m.max_locals {
            return Ok(None); // javac's loops start with an empty stack
        }
        let found = {
            let osr = m.jit.osr.lock().expect("osr");
            osr.iter().find(|o| o.0 == pc as u32).copied()
        };
        let id = match found {
            Some((_, u32::MAX | crate::jit::OSR_QUEUED)) => return Ok(None),
            Some((_, id)) => id,
            None if m.jit.recompiles.load(Relaxed) >= RECOMPILE_LIMIT => {
                return Ok(None);
            }
            None => {
                if !self.jit.sync {
                    crate::jit::request_osr(&self.shared, m, pc as u32);
                    return Ok(None);
                }
                if compile_opt(&self.shared, m, Some(pc as u32)) == 0 {
                    return Ok(None);
                }
                let osr = m.jit.osr.lock().expect("osr");
                match osr.iter().find(|o| o.0 == pc as u32) {
                    Some(&(_, id)) => id,
                    None => return Ok(None),
                }
            }
        };
        let code = self.opt.code(id as usize);
        if code.invalid.load(Acquire) != 0
            || t.frames[k].lp + code.frame_slots > t.stack.len()
        {
            return Ok(None);
        }
        let (status, at, depth) = self.enter_compiled(t, code.entry);
        match status {
            DONE => {
                let done = t.frames.pop().expect("the OSR frame");
                let v = t.stack[done.lp];
                if done.monitor != 0 {
                    self.monitor_exit(done.monitor)?;
                }
                if t.frames.len() == base {
                    return Ok(Some(v));
                }
                let caller = t.frames.last_mut().expect("the caller");
                caller.sp = done.lp + m.ret_slots;
                caller.pc +=
                    crate::jit::invoke_len(caller.method.code[caller.pc]);
                Ok(None)
            }
            BAIL => {
                let f = &mut t.frames[k];
                f.pc = at as usize;
                f.sp = f.lp + m.max_locals + depth as usize;
                Ok(None)
            }
            _ => match self.jit_thread.pending.take() {
                Some(e) => Err(e),
                None => Ok(None),
            },
        }
    }

    /// The reference slots of a compiled frame stopped at a site, for the
    /// collector (gc.rs).
    pub(crate) fn opt_ref_slots(
        &self,
        f: &Frame,
        out: &mut Vec<usize>,
        t: &Thread,
    ) {
        let (code, site) = ((f.pc & !OPT_TAG) >> 32, f.pc & 0xffff_ffff);
        let s = &self.opt.code(code).sites[site];
        for &r in &s.refs {
            let at = f.lp + usize::from(r);
            if t.stack[at] != 0 {
                out.push(at);
            }
        }
    }

    /// The frames as Java sees them: a compiled frame stopped at a site
    /// becomes one frame per method inlined there (HotSpot's vframes).
    pub(crate) fn expand(&self, frames: &[Frame]) -> Vec<Frame> {
        let mut out = Vec::new();
        for f in frames {
            if f.pc & OPT_TAG == 0 {
                out.push(Frame { ..*f });
                continue;
            }
            let (code, site) = ((f.pc & !OPT_TAG) >> 32, f.pc & 0xffff_ffff);
            for sc in &self.opt.code(code).sites[site].scopes {
                out.push(Frame {
                    method: sc.method,
                    class: self.classes[sc.method.class],
                    pc: sc.pc as usize,
                    lp: f.lp,
                    sp: f.sp,
                    monitor: 0,
                });
            }
        }
        out
    }

    /// Whether any frame is a compiled one stopped at a site.
    pub(crate) fn has_opt_frames(frames: &[Frame]) -> bool {
        frames.iter().any(|f| f.pc & OPT_TAG != 0)
    }

    /// The compiled frame on top stops at site `tag` for a helper that
    /// may collect or run Java code: its record names the site (for the
    /// oop map and stack traces) and covers the whole frame, since Java
    /// code the VM calls from Rust starts its frame at the top record's
    /// `sp` (call.rs) and would otherwise overwrite the frame's slots.
    fn opt_stop(&self, t: &mut Thread, tag: u64) -> &'static OptCode {
        let code = self.opt.code((tag >> 32) as usize);
        let f = t.frames.last_mut().expect("the compiled frame");
        f.pc = OPT_TAG | tag as usize;
        f.sp = f.lp + code.frame_slots;
        code
    }

    /// `new` from compiled code: a GC point (the frame's record names
    /// the site, whose oop map the collector reads). 0 if the
    /// interpreter should do it (and throw what it throws), or if the
    /// code was invalidated while this thread was stopped here.
    pub(crate) fn opt_new_object(
        &mut self,
        t: &mut Thread,
        tag: u64,
        class: u64,
    ) -> u64 {
        let id = class as ClassId;
        let size = self.classes[id].instance_size;
        let code = self.opt_stop(t, tag);
        if self.gc_wanted(size) {
            self.collect(t, &mut [], &[], crate::gc::ALLOCATION, size);
        }
        if code.invalid.load(Acquire) != 0 {
            return 0;
        }
        self.new_object(id).map_or(0, u64::from)
    }

    pub(crate) fn opt_new_array(
        &mut self,
        t: &mut Thread,
        tag: u64,
        class: u64,
        len: u64,
    ) -> u64 {
        let len = len as u32 as i32;
        if len < 0 {
            return 0;
        }
        let id = class as ClassId;
        let elem = self.classes[id].array.expect("an array class").elem;
        let bytes = object::array_base(elem) + len as usize * elem.size();
        let code = self.opt_stop(t, tag);
        if self.gc_wanted(bytes) {
            self.collect(t, &mut [], &[], crate::gc::ALLOCATION, bytes);
        }
        if code.invalid.load(Acquire) != 0 {
            return 0;
        }
        self.new_array(id, len).map_or(0, u64::from)
    }

    pub(crate) fn opt_subtype(&self, r: u64, class: u64) -> u64 {
        let c = self.heap.get::<u32>(r as Ref, object::CLASS) as ClassId;
        u64::from(self.is_subtype(c, class as ClassId))
    }

    pub(crate) fn opt_may_store(&self, a: u64, v: u64) -> u64 {
        u64::from(self.may_store(a as Ref, v as Ref))
    }

    /// monitorenter (`enter` 1) or monitorexit (0) of a non-null object
    /// from compiled code: 0 if done, 1 if the interpreter should do it
    /// (the lock is another thread's: the interpreter waits, as a safe
    /// thread; or the exit is illegal: it throws).
    pub(crate) fn opt_monitor(&mut self, obj: u64, enter: u64) -> u64 {
        let o = obj as Ref;
        let done = if enter != 0 {
            self.try_enter(o)
        } else {
            self.monitor_exit(o).is_ok()
        };
        u64::from(!done)
    }

    /// A safepoint poll that found the flag set: the thread stops if a
    /// collection (or a deoptimization) wants it, then leaves the code if
    /// it was invalidated meanwhile. `-Xgc:stress` makes every poll come
    /// here, and every 4096th collect, which tests the polls' oop maps.
    pub(crate) fn opt_safepoint(&mut self, t: &mut Thread, tag: u64) -> u64 {
        let code = self.opt_stop(t, tag);
        let n = self.opt.polls.fetch_add(1, Relaxed) + 1;
        self.poll(t);
        if self.gc_config.stress && n.is_multiple_of(4096) && self.gc_wanted(0)
        {
            self.collect(t, &mut [], &[], crate::gc::ALLOCATION, 0);
        }
        if code.invalid.load(Acquire) != 0 {
            return BAIL;
        }
        DONE
    }

    /// System.arraycopy from compiled code (chapter 18): its five
    /// arguments are in the frame's slots from `out`. 1 sends it to the
    /// interpreter, which throws with HotSpot's messages.
    pub(crate) fn opt_arraycopy(&mut self, t: &mut Thread, out: u64) -> u64 {
        let lp = t.frames.last().expect("the compiled frame").lp;
        let a = |i: usize| t.stack[lp + out as usize + i];
        let (src, sp, dst, dp, len) = (a(0), a(1), a(2), a(3), a(4));
        let r = self.arraycopy(
            src as Ref,
            sp as u32 as i32,
            dst as Ref,
            dp as u32 as i32,
            len as u32 as i32,
        );
        u64::from(r.is_err())
    }

    /// What `-Xtrace:jit` says about this tier at the end.
    pub(crate) fn opt_report(&self) -> String {
        let o = &self.opt;
        format!(
            "[jit] opt: {} compiled, {} not, {} bytes of code, {} deopts, \
             {} invalidated, {} safepoint polls taken",
            o.compiled.load(Relaxed),
            o.failed.load(Relaxed),
            o.bytes.load(Relaxed),
            o.deopts.load(Relaxed),
            o.invalidated.load(Relaxed),
            o.polls.load(Ordering::Relaxed)
        )
    }
}
