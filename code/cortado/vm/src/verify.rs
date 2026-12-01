//! The verifier (JVMS 4.10.1): type checking with StackMapTable.
//!
//! Before a class's methods run, its linking proves, one method at a
//! time, that no instruction can pop a value of the wrong type, read a
//! local that holds nothing, overflow or underflow the operand stack,
//! jump into the middle of an instruction, fall off the end of the code,
//! or use an object before its constructor ran. javac writes the types at
//! every branch target into the StackMapTable attribute, so one pass from
//! the first instruction to the last is enough: at a branch, the types
//! must fit the target's frame; after a goto, the next frame is read, not
//! inferred.
//!
//! The order of the checks and the messages follow HotSpot's
//! ClassVerifier (verifier.cpp at jdk-21+35), so that a VerifyError says
//! the same on both JVMs.
use crate::abort::Abort;
use crate::class::{Class, ClassId, ClassRef, Loader, MethodRef, same_method};
use crate::gc::Slots;
use crate::op;
use crate::runtime::Vm;
use crate::vtype::{Fail, Frame, Origin, Reason, VType, hex_dump};
use classfile::attribute::{Attribute, Code};
use classfile::bytecode::{self, Instruction, Operand, mnemonic};
use classfile::stackmap::{self as sm, FrameKind};
use classfile::{ClassFile, Constant, Member, access, descriptor};
use std::collections::HashMap;
use std::fmt::Write;

/// Why checking a method stopped: a verification failure, or something
/// else Java can see (a class that assignability needed did not load).
enum Stop {
    Fail(Box<Fail>),
    Abort(Abort),
}

impl From<Box<Fail>> for Stop {
    fn from(f: Box<Fail>) -> Stop {
        Stop::Fail(f)
    }
}

impl From<Abort> for Stop {
    fn from(a: Abort) -> Stop {
        Stop::Abort(a)
    }
}

type V<T> = Result<T, Stop>;

/// A failure with another headline, for checks shared by several
/// callers (frame against stack map frame).
fn titled(e: Stop, message: String) -> Stop {
    match e {
        Stop::Fail(mut f) => {
            f.message = message;
            Stop::Fail(f)
        }
        a => a,
    }
}

/// The method being checked.
struct Cx<'a> {
    class: &'a ClassRef,
    pool: &'a classfile::ConstantPool,
    name: &'a str,
    code: &'a Code,
    /// The type of `this`, and of the class's superclass.
    this: VType,
    ret: Option<VType>,
    maps: Vec<Frame>,
    major: u16,
}

const OBJECT: &str = "java/lang/Object";
const THROWABLE: &str = "java/lang/Throwable";

fn object() -> VType {
    VType::class(OBJECT)
}

/// `(ILjava/lang/String;)V` as its parameter descriptors and its return
/// descriptor. The parser checked the grammar (JVMS 4.3.3); chapter 19:
/// the parameters end where the grammar says, not at the first `)`.
fn split_method(desc: &str) -> (Vec<&str>, &str) {
    let mut params = Vec::new();
    let (inside, ret) = descriptor::split(desc).unwrap_or(("", "V"));
    let b = inside.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        while b[i] == b'[' {
            i += 1;
        }
        if b[i] == b'L' {
            while b[i] != b';' {
                i += 1;
            }
        }
        i += 1;
        params.push(&inside[start..i]);
    }
    (params, ret)
}

fn is_store(opcode: u8) -> bool {
    matches!(opcode, op::ISTORE..=op::ASTORE | op::ISTORE_0..=op::ASTORE_3)
}

impl Vm {
    /// JVMS 4.10: verify every method of class `id` that has code. A
    /// failure is a VerifyError (or a ClassFormatError, for an exception
    /// table that points between instructions), with HotSpot's message.
    pub(crate) fn verify(&mut self, id: ClassId) -> Result<(), Abort> {
        let c = self.classes[id];
        // A hidden class names itself by a name no loader knows.
        self.verifying_hidden = c.hidden.clone().map(|n| (n, id));
        let r = self.verify_class(&c);
        self.verifying_hidden = None;
        r
    }

    /// Which slots of method `m`'s frames hold references, at every
    /// instruction (gc.rs): the type checker of this chapter run over the
    /// method, trusting it, recording its frame at each instruction.
    /// None if the method does not type-check that way.
    pub(crate) fn compute_ref_maps(
        &mut self,
        m: &MethodRef,
    ) -> Option<HashMap<usize, Slots>> {
        let c = self.classes[m.class];
        let file = c.file.as_ref()?;
        let i = c.methods.iter().position(|x| same_method(x, m))?;
        let member = &file.methods[i];
        let code = member.attributes.iter().find_map(|a| match a {
            Attribute::Code(c) => Some(c),
            _ => None,
        })?;
        self.verifying_hidden = c.hidden.clone().map(|n| (n, c.id));
        self.trusting = true;
        self.recording = Some(HashMap::new());
        let r = self.verify_method(&c, file, member, code);
        self.trusting = false;
        self.verifying_hidden = None;
        let maps = self.recording.take();
        r.ok().and(maps)
    }

    /// A class the verifier needs to look at, by the name the code
    /// being verified uses.
    fn load_verified(
        &mut self,
        loader: Loader,
        name: &str,
    ) -> Result<ClassId, Abort> {
        if let Some((n, id)) = &self.verifying_hidden
            && n == name
        {
            return Ok(*id);
        }
        self.load_with(loader, name)
    }

    fn verify_class(&mut self, c: &ClassRef) -> Result<(), Abort> {
        let Some(file) = c.file.as_ref() else {
            return Ok(());
        };
        if file.major < 50 {
            // JVMS 4.10.2: older class files need verification by type
            // inference, which cortado does not have.
            let e = format!(
                "verifying {}, a class file of version {} (type inference)",
                c.name, file.major
            );
            return Err(Abort::unsupported(e, 0));
        }
        format_checks(c, file)?;
        if self.trace.init {
            eprintln!("[class,init] Start class verification for: {}", c.name);
        }
        let mut result = Ok(());
        for m in &file.methods {
            let code = m.attributes.iter().find_map(|a| match a {
                Attribute::Code(c) => Some(c),
                _ => None,
            });
            let Some(code) = code else { continue };
            match self.verify_method(c, file, m, code) {
                Ok(()) => continue,
                Err(Stop::Abort(a)) => result = Err(a),
                Err(Stop::Fail(f)) => {
                    result = Err(report(c, file, m, code, &f))
                }
            }
            break;
        }
        // HotSpot logs the end whether the class passed or not.
        if self.trace.init {
            eprintln!("[class,init] End class verification for: {}", c.name);
        }
        result
    }

    fn verify_method(
        &mut self,
        c: &ClassRef,
        file: &ClassFile,
        m: &Member,
        code: &Code,
    ) -> V<()> {
        let name = file.pool.utf8(m.name).unwrap_or("");
        let desc = file.pool.utf8(m.descriptor).unwrap_or("");
        let len = code.code.len();
        // Where instructions start; an opcode that does not exist, or one
        // cut short, is "Bad instruction" (generate_code_data).
        let mut starts = vec![false; len];
        let mut insns = Vec::new();
        let mut pc = 0;
        while pc < len {
            let Some(i) = bytecode::decode(&code.code, pc)
                .ok()
                .or_else(|| internal_instruction(&code.code, pc))
            else {
                return Err(
                    Fail::new("Bad instruction", pc, Reason::Bytecode).into()
                );
            };
            starts[pc] = true;
            pc += i.len;
            insns.push(i);
        }
        let this = VType::class(c.file_name());
        let (ex_min, ex_max) =
            self.handler_table(c, &file.pool, code, &starts)?;
        // The frame at pc 0: `this` (uninitialized in a constructor), then
        // the parameters (JVMS 4.10.1.6).
        let mut locals = Vec::new();
        if m.access & access::STATIC == 0 {
            if name == "<init>" && c.file_name() != OBJECT {
                locals.push(VType::UninitThis);
            } else {
                locals.push(this.clone());
            }
        }
        let (params, ret) = split_method(desc);
        for p in params {
            let t = VType::of(p);
            let second = t.is_cat2();
            locals.push(t);
            if second {
                locals.push(if p == "J" {
                    VType::Long2
                } else {
                    VType::Double2
                });
            }
        }
        let (max_locals, max_stack) =
            (usize::from(code.max_locals), usize::from(code.max_stack));
        if locals.len() > max_locals {
            // format_checks refuses such a class before it is verified;
            // the collector's stack maps (compute_ref_maps) come here
            // without it.
            let mut f =
                Fail::new("Arguments can't fit into locals", 0, Reason::None);
            f.format = true;
            return Err(f.into());
        }
        let mut cur = Frame::new(locals, max_locals, max_stack);
        let maps = stack_maps(c, &file.pool, code, &cur, &starts)?;
        let mut cx = Cx {
            class: c,
            pool: &file.pool,
            name,
            code,
            this,
            ret: (ret != "V").then(|| VType::of(ret)),
            maps,
            major: file.major,
        };
        // One pass, in order (verify_method).
        let mut next_map = 0;
        let mut no_flow = false;
        for ins in &insns {
            let pc = ins.pc;
            cur.offset = pc;
            cur.mark = cur.sp;
            if let Some(map) = cx.maps.get(next_map) {
                if no_flow && map.offset > pc {
                    let e = Fail::new(
                        "Expecting a stack map frame",
                        pc,
                        Reason::MissingMap,
                    );
                    return Err(e.into());
                }
                if map.offset == pc {
                    let map = map.clone();
                    if !no_flow {
                        let m = "Instruction type does not match stack map";
                        self.fits(&cx, &cur, &map)
                            .map_err(|e| titled(e, m.to_string()))?;
                    }
                    cur = map;
                    cur.mark = cur.sp;
                    next_map += 1;
                }
            } else if no_flow {
                let e = Fail::new(
                    "Expecting a stack map frame",
                    pc,
                    Reason::Bytecode,
                );
                return Err(e.into());
            }
            // The collector's map (gc.rs): which slots hold references
            // when this instruction starts.
            if let Some(rec) = &mut self.recording {
                rec.insert(pc, slots_of(&cur));
            }
            // An instruction that stores into a local is checked against
            // its handlers before the store (JVMS: the incoming frame).
            let in_try = pc >= ex_min && pc < ex_max;
            let early = is_store(ins.opcode) && in_try;
            if early {
                self.handlers(&cx, &cur, pc, false)?;
            }
            if internal_name(ins.opcode).is_some() {
                // verify_method's default case.
                let msg = format!("Bad instruction: {:02x}", ins.opcode);
                return Err(Fail::new(msg, pc, Reason::Bytecode).into());
            }
            let mut this_uninit = false;
            no_flow =
                self.step(&mut cx, &mut cur, ins, in_try, &mut this_uninit)?;
            if !early && in_try {
                self.handlers(&cx, &cur, pc, this_uninit)?;
            }
        }
        if !no_flow {
            let e = Fail::new(
                "Control flow falls through code end",
                len,
                Reason::Bytecode,
            );
            return Err(e.into());
        }
        Ok(())
    }

    /// The exception table's pcs must be instruction starts, and each
    /// catch type a Throwable. Returns the range the handlers cover.
    fn handler_table(
        &mut self,
        c: &ClassRef,
        pool: &classfile::ConstantPool,
        code: &Code,
        starts: &[bool],
    ) -> V<(usize, usize)> {
        let len = code.code.len();
        let at = |pc: usize| pc < len && starts[pc];
        let (mut min, mut max) = (len, 0);
        for h in &code.handlers {
            let (s, e, hp) = (
                usize::from(h.start_pc),
                usize::from(h.end_pc),
                usize::from(h.handler_pc),
            );
            let bad = if !at(s) {
                Some(format!("Illegal exception table start_pc {s}"))
            } else if e != len && !at(e) {
                Some(format!("Illegal exception table end_pc {e}"))
            } else if !at(hp) {
                Some(format!("Illegal exception table handler_pc {hp}"))
            } else {
                None
            };
            if let Some(msg) = bad {
                let mut f = Fail::new(msg, s, Reason::None);
                f.format = true;
                return Err(f.into());
            }
            if h.catch_type != 0 {
                let name = pool.class_name(h.catch_type).unwrap_or("");
                let t = VType::class(name);
                if !self.assignable(c.loader, &t, &VType::class(THROWABLE))? {
                    let e = Fail::new(
                        format!(
                            "Catch type is not a subclass of Throwable in \
                             exception handler {hp}"
                        ),
                        hp,
                        Reason::WrongType(
                            t,
                            Origin::Pool(h.catch_type),
                            Some((format!("'{THROWABLE}'"), Origin::Implicit)),
                        ),
                    );
                    return Err(e.into());
                }
            }
            min = min.min(s);
            max = max.max(e);
        }
        Ok((min, max))
    }

    /// Can `cur` flow into stack map frame `map` (JVMS 4.10.1.4,
    /// frameIsAssignable)? The same stack height, each local and stack
    /// slot assignable, and no flag the map does not have.
    fn fits(&mut self, cx: &Cx, cur: &Frame, map: &Frame) -> V<()> {
        let fail = |reason| {
            let f = Fail::new("", map.offset, reason);
            Stop::Fail(f.with(cur).with_map(map))
        };
        if cur.sp != map.sp {
            let f = Fail::new("", cur.offset, Reason::StackSize);
            return Err(Stop::Fail(f.with(cur).with_map(map)));
        }
        let loader = cx.class.loader;
        for i in 0..map.locals_size {
            let (a, b) = (&cur.locals[i], &map.locals[i]);
            if !self.assignable(loader, a, b)? {
                let o = Some((b.to_string(), Origin::MapLocal(i)));
                return Err(fail(Reason::WrongType(
                    a.clone(),
                    Origin::Local(i),
                    o,
                )));
            }
        }
        for i in 0..cur.sp {
            let (a, b) = (&cur.stack[i], &map.stack[i]);
            if !self.assignable(loader, a, b)? {
                let o = Some((b.to_string(), Origin::MapStack(i)));
                return Err(fail(Reason::WrongType(
                    a.clone(),
                    Origin::Stack(i),
                    o,
                )));
            }
        }
        if cur.this_uninit && !map.this_uninit {
            return Err(fail(Reason::Flags));
        }
        Ok(())
    }

    /// A branch to `target`: there must be a stack map frame there, and
    /// the current frame must fit it (StackMapTable::check_jump_target).
    fn jump(&mut self, cx: &Cx, cur: &Frame, target: i64) -> V<()> {
        let map = cx.maps.iter().find(|m| m.offset as i64 == target).cloned();
        let Some(map) = map else {
            let e = Fail::new(
                format!("Expecting a stackmap frame at branch target {target}"),
                cur.offset,
                Reason::MissingMap,
            );
            return Err(e.into());
        };
        let m =
            format!("Inconsistent stackmap frames at branch target {target}");
        self.fits(cx, cur, &map).map_err(|e| titled(e, m))
    }

    /// Each handler whose range holds `pc` is a branch target too, with
    /// the locals as they are, the exception alone on the stack, and the
    /// flags (verify_exception_handler_targets).
    fn handlers(
        &mut self,
        cx: &Cx,
        cur: &Frame,
        pc: usize,
        this_uninit: bool,
    ) -> V<()> {
        for h in &cx.code.handlers {
            let range = usize::from(h.start_pc)..usize::from(h.end_pc);
            if !range.contains(&pc) {
                continue;
            }
            let mut f = cur.clone();
            f.sp = 0;
            f.this_uninit |= this_uninit;
            let catch = match h.catch_type {
                0 => THROWABLE,
                i => cx.pool.class_name(i).unwrap_or(THROWABLE),
            };
            f.push(VType::class(catch))?;
            f.mark = f.sp;
            let hp = usize::from(h.handler_pc);
            let Some(map) = cx.maps.iter().find(|m| m.offset == hp).cloned()
            else {
                let e = Fail::new(
                    format!("Expecting a stackmap frame at branch target {hp}"),
                    f.offset,
                    Reason::MissingMap,
                );
                return Err(e.into());
            };
            let m = format!(
                "Stack map does not match the one at exception handler {hp}"
            );
            self.fits(cx, &f, &map).map_err(|e| titled(e, m))?;
        }
        Ok(())
    }

    /// JVMS 4.10.1.2's isAssignable, for the verifier's types.
    fn assignable(
        &mut self,
        loader: Loader,
        from: &VType,
        to: &VType,
    ) -> V<bool> {
        // For the collector's maps (gc.rs) the class is trusted: no
        // check, so no class is loaded and nothing allocated.
        if self.trusting || from == to || *to == VType::Top {
            return Ok(true);
        }
        match (from, to) {
            (VType::Null, VType::Ref(_)) => Ok(true),
            (VType::Ref(f), VType::Ref(t)) => self.ref_assignable(loader, f, t),
            _ => Ok(false),
        }
    }

    /// isJavaAssignable: a class to its superclasses; anything to an
    /// interface, which the type checker treats as Object; an array to
    /// Object, Cloneable, Serializable, or an array of a supertype. The
    /// classes are loaded to find out, as HotSpot loads them.
    fn ref_assignable(
        &mut self,
        loader: Loader,
        from: &str,
        to: &str,
    ) -> V<bool> {
        if from == to || to == OBJECT {
            return Ok(true);
        }
        let from_array = from.starts_with('[');
        if let Some(tc) = to.strip_prefix('[') {
            let Some(fc) = from.strip_prefix('[') else {
                return Ok(false);
            };
            let refname = |d: &str| match d.as_bytes()[0] {
                b'L' => Some(d[1..d.len() - 1].to_string()),
                b'[' => Some(d.to_string()),
                _ => None,
            };
            return match (refname(fc), refname(tc)) {
                (Some(f), Some(t)) => self.ref_assignable(loader, &f, &t),
                _ => Ok(fc == tc),
            };
        }
        let t = self.load_verified(loader, to)?;
        if self.classes[t].is_interface() {
            return Ok(!from_array
                || to == "java/lang/Cloneable"
                || to == "java/io/Serializable");
        }
        if from_array {
            return Ok(false);
        }
        let f = self.load_verified(loader, from)?;
        let mut k = Some(f);
        while let Some(id) = k {
            if id == t {
                return Ok(true);
            }
            k = self.classes[id].super_class;
        }
        Ok(false)
    }

    /// Pops a value assignable to `want` (StackMapFrame::pop_stack).
    fn pop(&mut self, cx: &Cx, f: &mut Frame, want: &VType) -> V<VType> {
        if f.sp > 0 {
            let top = f.stack[f.sp - 1].clone();
            if self.assignable(cx.class.loader, &top, want)? {
                f.sp -= 1;
                return Ok(top);
            }
        }
        let top = f.pop_any()?;
        let r = Reason::WrongType(
            top,
            f.top_origin(),
            Some((want.to_string(), Origin::Implicit)),
        );
        Err(Fail::new("Bad type on operand stack", f.offset, r)
            .with(f)
            .into())
    }

    /// Pops a long or double, second slot first.
    fn pop2(&mut self, cx: &Cx, f: &mut Frame, t: VType) -> V<()> {
        let second = if t == VType::Long {
            VType::Long2
        } else {
            VType::Double2
        };
        if f.sp >= 2 {
            let (a, b) = (f.stack[f.sp - 1].clone(), f.stack[f.sp - 2].clone());
            if self.assignable(cx.class.loader, &a, &second)?
                && self.assignable(cx.class.loader, &b, &t)?
            {
                f.sp -= 2;
                return Ok(());
            }
        }
        // HotSpot's pop_stack_2 pops twice with no check in between: its
        // verify_error records a message and returns, so when both pops
        // fail, the second message is the one reported.
        let first = self.pop(cx, f, &second);
        if let Err(Stop::Abort(a)) = first {
            return Err(Stop::Abort(a));
        }
        match self.pop(cx, f, &t) {
            Err(e) => Err(e),
            Ok(_) => first.map(|_| ()),
        }
    }

    /// Pops a value of the kind HotSpot names `what` ("reference type",
    /// "category1 type", "category2 type").
    fn pop_kind(
        &mut self,
        f: &mut Frame,
        ok: fn(&VType) -> bool,
        what: &str,
    ) -> V<VType> {
        let top = f.pop_any()?;
        if ok(&top) {
            return Ok(top);
        }
        let r = Reason::WrongType(
            top,
            f.top_origin(),
            Some((what.to_string(), Origin::Implicit)),
        );
        Err(Fail::new("Bad type on operand stack", f.offset, r)
            .with(f)
            .into())
    }

    fn pop_ref(&mut self, f: &mut Frame) -> V<VType> {
        self.pop_kind(f, VType::is_reference, "reference type")
    }

    fn pop_cat1(&mut self, f: &mut Frame) -> V<VType> {
        self.pop_kind(f, VType::is_cat1, "category1 type")
    }

    fn pop_cat2(&mut self, f: &mut Frame) -> V<VType> {
        self.pop_kind(f, VType::is_cat2, "category2 type")
    }

    /// Reads local `i`, which must be assignable to `want`
    /// (StackMapFrame::get_local); `want` None is any reference.
    fn get_local(
        &mut self,
        cx: &Cx,
        f: &mut Frame,
        i: usize,
        want: Option<VType>,
    ) -> V<VType> {
        let t = f.local(i)?.clone();
        let ok = match &want {
            Some(w) => self.assignable(cx.class.loader, &t, w)?,
            None => t.is_reference(),
        };
        if !ok {
            let w =
                want.map_or("reference type".to_string(), |w| w.to_string());
            let r = Reason::WrongType(
                t,
                Origin::Local(i),
                Some((w, Origin::Implicit)),
            );
            return Err(Fail::new("Bad local variable type", f.offset, r)
                .with(f)
                .into());
        }
        f.locals_size = f.locals_size.max(i + 1);
        Ok(t)
    }

    /// Reads a long or double from locals `i` and `i + 1`.
    fn get_local2(&mut self, f: &mut Frame, i: usize, t: VType) -> V<()> {
        if i + 1 >= f.locals_size {
            let e = Fail::new(
                "get long/double overflows locals",
                f.offset,
                Reason::BadLocal(i),
            );
            return Err(e.into());
        }
        let second = if t == VType::Long {
            VType::Long2
        } else {
            VType::Double2
        };
        for (k, want) in [(i, t), (i + 1, second)] {
            if f.locals[k] != want {
                let r = Reason::WrongType(
                    f.locals[k].clone(),
                    Origin::Local(k),
                    Some((want.to_string(), Origin::Implicit)),
                );
                return Err(Fail::new("Bad local variable type", f.offset, r)
                    .with(f)
                    .into());
            }
        }
        Ok(())
    }

    /// A Constant of one of the kinds `ok` accepts, or HotSpot's
    /// verify_cp_type error.
    fn cp_check(
        &self,
        cx: &Cx,
        pc: usize,
        i: u16,
        ok: fn(&Constant) -> bool,
    ) -> V<()> {
        if cx.pool.get(i).is_some_and(ok) {
            return Ok(());
        }
        // verify_cp_index first: an index outside the pool has its own
        // message; an entry of the wrong kind (or the unusable slot after
        // a long) is verify_cp_type's.
        let what = if i == 0 || usize::from(i) >= cx.pool.count() {
            "Illegal constant pool index"
        } else {
            "Illegal type at constant pool entry"
        };
        let msg =
            format!("{what} {i} in class {}", cx.class.name.replace('/', "."));
        Err(Fail::new(msg, pc, Reason::BadCp(i)).into())
    }

    /// The type a Class constant names.
    fn cp_class(&self, cx: &Cx, pc: usize, i: u16) -> V<VType> {
        self.cp_check(cx, pc, i, |c| matches!(c, Constant::Class { .. }))?;
        Ok(VType::class(cx.pool.class_name(i).unwrap_or(OBJECT)))
    }

    /// Whether `name` is a proper superclass of the current class.
    fn in_supers(&self, cx: &Cx, name: &str) -> bool {
        let mut k = cx.class.super_class;
        while let Some(id) = k {
            if self.classes[id].name == name {
                return true;
            }
            k = self.classes[id].super_class;
        }
        false
    }

    /// JVMS 4.10.1.8: is `name desc`, as found from superclass `target`,
    /// a protected member declared in another run-time package?
    fn protected(
        &mut self,
        cx: &Cx,
        target: &str,
        name: &str,
        desc: &str,
        method: bool,
    ) -> V<bool> {
        if self.trusting {
            return Ok(false);
        }
        let id = self.load_verified(cx.class.loader, target)?;
        let owner = if method {
            self.find_method(id, name, desc)
                .map(|m| (m.class, m.access))
        } else {
            self.find_field(id, name, desc).map(|(k, f)| (k, f.access))
        };
        Ok(match owner {
            Some((k, acc)) => {
                acc & access::PROTECTED != 0
                    && self.classes[k].package() != cx.class.package()
            }
            None => false,
        })
    }

    /// One instruction's types (verify_method's switch). Returns whether
    /// control cannot fall through to the next instruction.
    fn step(
        &mut self,
        cx: &mut Cx,
        f: &mut Frame,
        ins: &Instruction,
        in_try: bool,
        this_uninit: &mut bool,
    ) -> V<bool> {
        let pc = ins.pc;
        let local = |n: u8, base: u8| usize::from(n - base);
        let index = match ins.operand {
            Operand::Local(i) | Operand::LocalConst(i, _) => usize::from(i),
            _ => 0,
        };
        let cp = match ins.operand {
            Operand::Cp(i) | Operand::CpByte(i, _) => i,
            _ => 0,
        };
        let (int, float) = (VType::Int, VType::Float);
        let o = ins.opcode;
        match o {
            op::NOP => {}
            op::ACONST_NULL => f.push(VType::Null)?,
            op::ICONST_M1..=op::ICONST_5 | op::BIPUSH | op::SIPUSH => {
                f.push(int)?
            }
            op::LCONST_0 | op::LCONST_1 => f.push_value(VType::Long)?,
            op::FCONST_0..=op::FCONST_2 => f.push(float)?,
            op::DCONST_0 | op::DCONST_1 => f.push_value(VType::Double)?,
            op::LDC | op::LDC_W | op::LDC2_W => {
                self.ldc(cx, f, pc, cp, o == op::LDC2_W)?
            }
            op::ILOAD
            | op::ILOAD_0..=op::ILOAD_3
            | op::FLOAD
            | op::FLOAD_0..=op::FLOAD_3 => {
                let (i, t) = match o {
                    op::ILOAD => (index, int),
                    op::FLOAD => (index, float),
                    op::ILOAD_0..=op::ILOAD_3 => (local(o, op::ILOAD_0), int),
                    _ => (local(o, op::FLOAD_0), float),
                };
                let t = self.get_local(cx, f, i, Some(t))?;
                f.push(t)?;
            }
            op::LLOAD
            | op::LLOAD_0..=op::LLOAD_3
            | op::DLOAD
            | op::DLOAD_0..=op::DLOAD_3 => {
                let (i, t) = match o {
                    op::LLOAD => (index, VType::Long),
                    op::DLOAD => (index, VType::Double),
                    op::LLOAD_0..=op::LLOAD_3 => {
                        (local(o, op::LLOAD_0), VType::Long)
                    }
                    _ => (local(o, op::DLOAD_0), VType::Double),
                };
                self.get_local2(f, i, t.clone())?;
                f.push_value(t)?;
            }
            op::ALOAD | op::ALOAD_0..=op::ALOAD_3 => {
                let i = if o == op::ALOAD {
                    index
                } else {
                    local(o, op::ALOAD_0)
                };
                let t = self.get_local(cx, f, i, None)?;
                f.push(t)?;
            }
            op::ISTORE
            | op::ISTORE_0..=op::ISTORE_3
            | op::FSTORE
            | op::FSTORE_0..=op::FSTORE_3 => {
                let (i, t) = match o {
                    op::ISTORE => (index, int),
                    op::FSTORE => (index, float),
                    op::ISTORE_0..=op::ISTORE_3 => {
                        (local(o, op::ISTORE_0), int)
                    }
                    _ => (local(o, op::FSTORE_0), float),
                };
                self.pop(cx, f, &t)?;
                f.set_local(i, t)?;
            }
            op::LSTORE
            | op::LSTORE_0..=op::LSTORE_3
            | op::DSTORE
            | op::DSTORE_0..=op::DSTORE_3 => {
                let (i, t) = match o {
                    op::LSTORE => (index, VType::Long),
                    op::DSTORE => (index, VType::Double),
                    op::LSTORE_0..=op::LSTORE_3 => {
                        (local(o, op::LSTORE_0), VType::Long)
                    }
                    _ => (local(o, op::DSTORE_0), VType::Double),
                };
                self.pop2(cx, f, t.clone())?;
                if i + 1 >= f.locals.len() {
                    let e = Fail::new(
                        "Local variable table overflow",
                        pc,
                        Reason::BadLocal(i),
                    );
                    return Err(e.into());
                }
                f.set_local(i, t)?;
            }
            op::ASTORE | op::ASTORE_0..=op::ASTORE_3 => {
                let i = if o == op::ASTORE {
                    index
                } else {
                    local(o, op::ASTORE_0)
                };
                let t = self.pop_ref(f)?;
                f.set_local(i, t)?;
            }
            op::IALOAD..=op::SALOAD => {
                self.pop(cx, f, &int)?;
                let a = self.pop_ref(f)?;
                let (letter, push) = match o {
                    op::IALOAD => ("I", Some(int)),
                    op::LALOAD => ("J", Some(VType::Long)),
                    op::FALOAD => ("F", Some(float)),
                    op::DALOAD => ("D", Some(VType::Double)),
                    op::AALOAD => ("L", None),
                    op::BALOAD => ("B", Some(int)),
                    op::CALOAD => ("C", Some(int)),
                    _ => ("S", Some(int)),
                };
                self.array_check(f, &a, letter, o)?;
                match push {
                    Some(t) => f.push_value(t)?,
                    None if a == VType::Null => f.push(VType::Null)?,
                    None => f.push(a.component().unwrap_or(VType::Null))?,
                }
            }
            op::IASTORE..=op::SASTORE => {
                let letter = match o {
                    op::IASTORE => "I",
                    op::LASTORE => "J",
                    op::FASTORE => "F",
                    op::DASTORE => "D",
                    op::AASTORE => "L",
                    op::BASTORE => "B",
                    op::CASTORE => "C",
                    _ => "S",
                };
                match o {
                    op::LASTORE => self.pop2(cx, f, VType::Long)?,
                    op::DASTORE => self.pop2(cx, f, VType::Double)?,
                    op::FASTORE => drop(self.pop(cx, f, &float)?),
                    op::AASTORE => drop(self.pop(cx, f, &object())?),
                    _ => drop(self.pop(cx, f, &int)?),
                }
                self.pop(cx, f, &int)?;
                let a = self.pop_ref(f)?;
                self.array_check(f, &a, letter, o)?;
            }
            op::POP => drop(self.pop_cat1(f)?),
            op::POP2 => {
                let t = f.pop_any()?;
                if t.is_cat1() {
                    self.pop_cat1(f)?;
                } else if t.is_cat2_2nd() {
                    self.pop_cat2(f)?;
                } else {
                    return Err(self.bad_type_in(f, t, "pop2"));
                }
            }
            op::DUP => {
                let t = self.pop_cat1(f)?;
                f.push(t.clone())?;
                f.push(t)?;
            }
            op::DUP_X1 => {
                let t = self.pop_cat1(f)?;
                let t2 = self.pop_cat1(f)?;
                for x in [&t, &t2, &t] {
                    f.push(x.clone())?;
                }
            }
            op::DUP_X2 => {
                let t = self.pop_cat1(f)?;
                let t2 = f.pop_any()?;
                let t3 = if t2.is_cat1() {
                    self.pop_cat1(f)?
                } else if t2.is_cat2_2nd() {
                    self.pop_cat2(f)?
                } else {
                    return Err(self.bad_type_in(f, t2, "dup_x2"));
                };
                for x in [&t, &t3, &t2, &t] {
                    f.push(x.clone())?;
                }
            }
            op::DUP2 | op::DUP2_X1 | op::DUP2_X2 => {
                let name = mnemonic(o).unwrap_or("dup2");
                let t = f.pop_any()?;
                let t2 = if t.is_cat1() {
                    self.pop_cat1(f)?
                } else if t.is_cat2_2nd() {
                    self.pop_cat2(f)?
                } else {
                    return Err(self.bad_type_in(f, t, name));
                };
                let under: Vec<VType> = match o {
                    op::DUP2 => Vec::new(),
                    op::DUP2_X1 => vec![self.pop_cat1(f)?],
                    _ => {
                        let t3 = f.pop_any()?;
                        let t4 = if t3.is_cat1() {
                            self.pop_cat1(f)?
                        } else if t3.is_cat2_2nd() {
                            self.pop_cat2(f)?
                        } else {
                            return Err(self.bad_type_in(f, t3, name));
                        };
                        vec![t4, t3]
                    }
                };
                f.push(t2.clone())?;
                f.push(t.clone())?;
                for x in under {
                    f.push(x)?;
                }
                f.push(t2)?;
                f.push(t)?;
            }
            op::SWAP => {
                let t = self.pop_cat1(f)?;
                let t2 = self.pop_cat1(f)?;
                f.push(t)?;
                f.push(t2)?;
            }
            // Arithmetic: two operands, or one for neg, all of one type;
            // the opcodes go int, long, float, double (and for the bit
            // operations int, long).
            op::IADD..=op::DNEG | op::IAND..=op::LXOR => {
                let types = [int, VType::Long, float, VType::Double];
                let t = if o >= op::IAND {
                    types[usize::from((o - op::IAND) % 2)].clone()
                } else {
                    types[usize::from((o - op::IADD) % 4)].clone()
                };
                let n = if (op::INEG..=op::DNEG).contains(&o) {
                    1
                } else {
                    2
                };
                for _ in 0..n {
                    self.pop_value(cx, f, &t)?;
                }
                f.push_value(t)?;
            }
            op::ISHL..=op::LUSHR => {
                self.pop(cx, f, &int)?;
                let t = if (o - op::ISHL).is_multiple_of(2) {
                    int.clone()
                } else {
                    VType::Long
                };
                self.pop_value(cx, f, &t)?;
                f.push_value(t)?;
            }
            op::IINC => {
                let t = self.get_local(cx, f, index, Some(int))?;
                f.set_local(index, t)?;
            }
            op::I2L..=op::I2S => {
                let (from, to) = match o {
                    op::I2L => (int.clone(), VType::Long),
                    op::I2F => (int.clone(), float.clone()),
                    op::I2D => (int.clone(), VType::Double),
                    op::L2I => (VType::Long, int.clone()),
                    op::L2F => (VType::Long, float.clone()),
                    op::L2D => (VType::Long, VType::Double),
                    op::F2I => (float.clone(), int.clone()),
                    op::F2L => (float.clone(), VType::Long),
                    op::F2D => (float.clone(), VType::Double),
                    op::D2I => (VType::Double, int.clone()),
                    op::D2L => (VType::Double, VType::Long),
                    op::D2F => (VType::Double, float.clone()),
                    _ => (int.clone(), int.clone()),
                };
                self.pop_value(cx, f, &from)?;
                f.push_value(to)?;
            }
            op::LCMP | op::FCMPL | op::FCMPG | op::DCMPL | op::DCMPG => {
                let t = match o {
                    op::LCMP => VType::Long,
                    op::FCMPL | op::FCMPG => float.clone(),
                    _ => VType::Double,
                };
                self.pop_value(cx, f, &t)?;
                self.pop_value(cx, f, &t)?;
                f.push(int)?;
            }
            op::IFEQ..=op::IF_ACMPNE | op::IFNULL | op::IFNONNULL => {
                match o {
                    op::IF_ICMPEQ..=op::IF_ICMPLE => {
                        self.pop(cx, f, &int)?;
                        self.pop(cx, f, &int)?;
                    }
                    op::IFEQ..=op::IFLE => drop(self.pop(cx, f, &int)?),
                    op::IF_ACMPEQ | op::IF_ACMPNE => {
                        self.pop_ref(f)?;
                        self.pop_ref(f)?;
                    }
                    _ => drop(self.pop_ref(f)?),
                }
                self.jump(cx, f, target(ins))?;
            }
            op::GOTO | op::GOTO_W => {
                self.jump(cx, f, target(ins))?;
                return Ok(true);
            }
            op::TABLESWITCH | op::LOOKUPSWITCH => {
                self.pop(cx, f, &int)?;
                let (default, targets) = match &ins.operand {
                    Operand::TableSwitch {
                        default, offsets, ..
                    } => (*default, offsets.clone()),
                    Operand::LookupSwitch { default, pairs } => {
                        if pairs.windows(2).any(|w| w[0].0 >= w[1].0) {
                            let e = Fail::new(
                                "Bad lookupswitch instruction",
                                pc,
                                Reason::Bytecode,
                            );
                            return Err(e.into());
                        }
                        (*default, pairs.iter().map(|p| p.1).collect())
                    }
                    _ => (0, Vec::new()),
                };
                for off in std::iter::once(default).chain(targets) {
                    self.jump(cx, f, pc as i64 + i64::from(off))?;
                }
                return Ok(true);
            }
            op::IRETURN..=op::ARETURN => {
                let t = match o {
                    op::IRETURN => self.pop(cx, f, &int)?,
                    op::LRETURN => {
                        self.pop_each(cx, f, &VType::Long)?;
                        VType::Long
                    }
                    op::FRETURN => self.pop(cx, f, &float)?,
                    op::DRETURN => {
                        self.pop_each(cx, f, &VType::Double)?;
                        VType::Double
                    }
                    _ => self.pop_ref(f)?,
                };
                self.return_value(cx, f, t)?;
                return Ok(true);
            }
            op::RETURN => {
                if cx.ret.is_some() {
                    let e = Fail::new(
                        "Method expects a return value",
                        pc,
                        Reason::Bytecode,
                    );
                    return Err(e.into());
                }
                if cx.name == "<init>" && f.this_uninit {
                    let e = Fail::new(
                        "Constructor must call super() or this() before return",
                        pc,
                        Reason::Bytecode,
                    );
                    return Err(e.into());
                }
                return Ok(true);
            }
            op::GETSTATIC..=op::PUTFIELD => self.field(cx, f, pc, cp, o)?,
            op::INVOKEVIRTUAL..=op::INVOKEDYNAMIC => {
                self.invoke(cx, f, ins, cp, in_try, this_uninit)?
            }
            op::NEW => {
                let t = self.cp_class(cx, pc, cp)?;
                if t.array().is_some() {
                    let r = Reason::WrongType(t, Origin::Pool(cp), None);
                    return Err(
                        Fail::new("Illegal new instruction", pc, r).into()
                    );
                }
                f.push(VType::Uninit(pc as u16))?;
            }
            op::NEWARRAY => {
                let Operand::ArrayType(a) = ins.operand else {
                    unreachable!()
                };
                let names = ["[Z", "[C", "[F", "[D", "[B", "[S", "[I", "[J"];
                let Some(name) = names.get(usize::from(a).wrapping_sub(4))
                else {
                    let e = Fail::new(
                        "Illegal newarray instruction",
                        pc,
                        Reason::Bytecode,
                    );
                    return Err(e.into());
                };
                self.pop(cx, f, &int)?;
                f.push(VType::class(name))?;
            }
            op::ANEWARRAY => {
                let c = self.cp_class(cx, pc, cp)?;
                self.pop(cx, f, &int)?;
                let VType::Ref(n) = c else { unreachable!() };
                let name = if n.starts_with('[') {
                    format!("[{n}")
                } else {
                    format!("[L{n};")
                };
                if name.bytes().take_while(|&b| b == b'[').count() > 255 {
                    let e = Fail::new(
                        "Illegal anewarray instruction, array has more than 255 dimensions",
                        pc,
                        Reason::Bytecode,
                    );
                    return Err(e.into());
                }
                f.push(VType::class(&name))?;
            }
            op::ARRAYLENGTH => {
                let t = self.pop_ref(f)?;
                if !(t == VType::Null || t.array().is_some()) {
                    return Err(self.bad_type_in(f, t, "arraylength"));
                }
                f.push(int)?;
            }
            op::ATHROW => {
                self.pop(cx, f, &VType::class(THROWABLE))?;
                return Ok(true);
            }
            op::CHECKCAST | op::INSTANCEOF => {
                let t = self.cp_class(cx, pc, cp)?;
                self.pop(cx, f, &object())?;
                f.push(if o == op::CHECKCAST { t } else { int })?;
            }
            op::MONITORENTER | op::MONITOREXIT => drop(self.pop_ref(f)?),
            op::MULTIANEWARRAY => {
                let Operand::CpByte(_, dims) = ins.operand else {
                    unreachable!()
                };
                let t = self.cp_class(cx, pc, cp)?;
                let Some(name) = t.array() else {
                    let r =
                        Reason::WrongType(t.clone(), Origin::Pool(cp), None);
                    let e = Fail::new(
                        "Illegal constant pool index in multianewarray instruction",
                        pc,
                        r,
                    );
                    return Err(e.into());
                };
                let have = name.bytes().take_while(|&b| b == b'[').count();
                if dims < 1 || have < usize::from(dims) {
                    let e = Fail::new(
                        format!(
                            "Illegal dimension in multianewarray instruction: {dims}"
                        ),
                        pc,
                        Reason::Bytecode,
                    );
                    return Err(e.into());
                }
                for _ in 0..dims {
                    self.pop(cx, f, &int)?;
                }
                f.push(t)?;
            }
            // jsr, ret, and anything else: not in a class file of
            // version 51 or later (JVMS 4.9.1).
            _ => {
                let e = Fail::new(
                    format!("Bad instruction: {o:02x}"),
                    pc,
                    Reason::Bytecode,
                );
                return Err(e.into());
            }
        }
        Ok(false)
    }

    /// Pops one value of type `t`: two slots for a long or double.
    fn pop_value(&mut self, cx: &Cx, f: &mut Frame, t: &VType) -> V<()> {
        if t.is_cat2() {
            self.pop2(cx, f, t.clone())
        } else {
            self.pop(cx, f, t).map(|_| ())
        }
    }

    /// Pops one value of type `t` slot by slot, stopping at the first
    /// slot that does not fit: what HotSpot does for arguments, fields
    /// and return values (pop_stack for each verification type), where
    /// arithmetic and stores use pop_stack_2 (pop2).
    fn pop_each(&mut self, cx: &Cx, f: &mut Frame, t: &VType) -> V<()> {
        if t.is_cat2() {
            let second = if *t == VType::Long {
                VType::Long2
            } else {
                VType::Double2
            };
            self.pop(cx, f, &second)?;
        }
        self.pop(cx, f, t).map(|_| ())
    }

    /// "Bad type on operand stack in X", with the value just popped.
    fn bad_type_in(&self, f: &Frame, t: VType, what: &str) -> Stop {
        let r = Reason::WrongType(t, f.top_origin(), None);
        let e = Fail::new(
            format!("Bad type on operand stack in {what}"),
            f.offset,
            r,
        );
        e.with(f).into()
    }

    /// An array load or store needs an array of `letter` (or null): `L`
    /// stands for any array of references, `B` for byte or boolean.
    fn array_check(&self, f: &Frame, a: &VType, letter: &str, o: u8) -> V<()> {
        let ok = match (a, a.array()) {
            (VType::Null, _) => true,
            (_, Some(n)) => match letter {
                "L" => n[1..].starts_with(['L', '[']),
                "B" => &n[1..] == "B" || &n[1..] == "Z",
                l => &n[1..] == l,
            },
            _ => false,
        };
        if ok {
            return Ok(());
        }
        let what = mnemonic(o).unwrap_or("?");
        let expected = match letter {
            "L" => Some("reference type".to_string()),
            "B" => None,
            l => Some(format!("'[{l}'")),
        };
        let r = Reason::WrongType(
            a.clone(),
            f.top_origin(),
            expected.map(|e| (e, Origin::Implicit)),
        );
        let e = Fail::new(
            format!("Bad type on operand stack in {what}"),
            f.offset,
            r,
        );
        Err(e.with(f).into())
    }

    /// The value an xreturn returns must fit the method's return type.
    fn return_value(&mut self, cx: &Cx, f: &Frame, t: VType) -> V<()> {
        let Some(ret) = cx.ret.clone() else {
            let r = Reason::WrongType(
                t,
                f.top_origin(),
                Some(("top".into(), Origin::Sig)),
            );
            let e =
                Fail::new("Method does not expect a return value", f.offset, r);
            return Err(e.with(f).into());
        };
        if self.assignable(cx.class.loader, &t, &ret)? {
            return Ok(());
        }
        let r = Reason::WrongType(
            t,
            f.top_origin(),
            Some((ret.to_string(), Origin::Sig)),
        );
        Err(Fail::new("Bad return type", f.offset, r).with(f).into())
    }

    /// ldc, ldc_w, ldc2_w (verify_ldc).
    fn ldc(
        &mut self,
        cx: &Cx,
        f: &mut Frame,
        pc: usize,
        i: u16,
        wide2: bool,
    ) -> V<()> {
        let t = match cx.pool.get(i) {
            Some(Constant::Integer(_)) if !wide2 => VType::Int,
            Some(Constant::Float(_)) if !wide2 => VType::Float,
            Some(Constant::String { .. }) if !wide2 => {
                VType::class("java/lang/String")
            }
            Some(Constant::Class { .. }) if !wide2 => {
                VType::class("java/lang/Class")
            }
            Some(Constant::MethodHandle { .. }) if !wide2 => {
                VType::class("java/lang/invoke/MethodHandle")
            }
            Some(Constant::MethodType { .. }) if !wide2 => {
                VType::class("java/lang/invoke/MethodType")
            }
            Some(Constant::Long(_)) if wide2 => VType::Long,
            Some(Constant::Double(_)) if wide2 => VType::Double,
            Some(Constant::Dynamic { name_and_type, .. }) => {
                let desc =
                    cx.pool.name_and_type(*name_and_type).map_or("I", |n| n.1);
                let t = VType::of(desc);
                if t.is_cat2() != wide2 {
                    return Err(self
                        .cp_check(cx, pc, i, |_| false)
                        .unwrap_err());
                }
                t
            }
            _ => return Err(self.cp_check(cx, pc, i, |_| false).unwrap_err()),
        };
        f.push_value(t)?;
        Ok(())
    }

    /// getstatic, putstatic, getfield, putfield
    /// (verify_field_instructions).
    fn field(
        &mut self,
        cx: &Cx,
        f: &mut Frame,
        pc: usize,
        i: u16,
        o: u8,
    ) -> V<()> {
        self.cp_check(cx, pc, i, |c| matches!(c, Constant::Fieldref { .. }))?;
        let Some((class, name, desc)) = cx.class.member_ref(i) else {
            unreachable!("a Fieldref has a class and a name and type")
        };
        let owner = VType::class(class);
        let t = VType::of(desc);
        let object = match o {
            op::GETSTATIC => return Ok(f.push_value(t)?),
            op::PUTSTATIC => return self.pop_each(cx, f, &t),
            op::GETFIELD => self.pop(cx, f, &owner)?,
            _ => {
                self.pop_each(cx, f, &t)?;
                let mut obj = f.pop_any()?;
                // A constructor may set its own class's fields before it
                // calls super() (JVMS 4.10.1.9 putfield).
                if obj == VType::UninitThis
                    && owner == cx.this
                    && cx.class.field(name, desc).is_some()
                {
                    obj = cx.this.clone();
                }
                if !self.assignable(cx.class.loader, &obj, &owner)? {
                    let r = Reason::WrongType(
                        obj,
                        f.top_origin(),
                        Some((owner.to_string(), Origin::Pool(i))),
                    );
                    let e = Fail::new(
                        "Bad type on operand stack in putfield",
                        pc,
                        r,
                    );
                    return Err(e.with(f).into());
                }
                obj
            }
        };
        if object != cx.this
            && self.in_supers(cx, class)
            && self.protected(cx, class, name, desc, false)?
            && !self.assignable(cx.class.loader, &object, &cx.this)?
        {
            let what = if o == op::GETFIELD {
                "getfield"
            } else {
                "putfield"
            };
            let r = Reason::WrongType(
                object,
                f.top_origin(),
                Some((cx.this.to_string(), Origin::Implicit)),
            );
            let e = Fail::new(
                format!("Bad access to protected data in {what}"),
                pc,
                r,
            );
            return Err(e.with(f).into());
        }
        if o == op::GETFIELD {
            f.push_value(t)?;
        }
        Ok(())
    }

    /// The four invokes and invokedynamic (verify_invoke_instructions).
    fn invoke(
        &mut self,
        cx: &Cx,
        f: &mut Frame,
        ins: &Instruction,
        i: u16,
        in_try: bool,
        this_uninit: &mut bool,
    ) -> V<()> {
        let (pc, o) = (ins.pc, ins.opcode);
        let interface_ok = cx.major >= 52;
        match o {
            op::INVOKEINTERFACE => self.cp_check(cx, pc, i, |c| {
                matches!(c, Constant::InterfaceMethodref { .. })
            })?,
            op::INVOKEDYNAMIC => self.cp_check(cx, pc, i, |c| {
                matches!(c, Constant::InvokeDynamic { .. })
            })?,
            op::INVOKESPECIAL | op::INVOKESTATIC if interface_ok => self
                .cp_check(cx, pc, i, |c| {
                    matches!(
                        c,
                        Constant::Methodref { .. }
                            | Constant::InterfaceMethodref { .. }
                    )
                })?,
            _ => self.cp_check(cx, pc, i, |c| {
                matches!(c, Constant::Methodref { .. })
            })?,
        }
        let (class, name, desc) = match cx.pool.get(i) {
            Some(Constant::InvokeDynamic { name_and_type, .. }) => {
                let (n, d) = cx
                    .pool
                    .name_and_type(*name_and_type)
                    .unwrap_or(("", "()V"));
                ("", n, d)
            }
            _ => cx.class.member_ref(i).unwrap_or(("", "", "()V")),
        };
        let owner = VType::class(class);
        let (params, ret) = split_method(desc);
        let nargs: usize = params
            .iter()
            .map(|p| if VType::of(p).is_cat2() { 2 } else { 1 })
            .sum();
        let code = &cx.code.code;
        if o == op::INVOKEINTERFACE {
            if usize::from(code[pc + 3]) != nargs + 1 {
                let e = Fail::new(
                    "Inconsistent args count operand in invokeinterface",
                    pc,
                    Reason::Bytecode,
                );
                return Err(e.into());
            }
            if code[pc + 4] != 0 {
                let e = Fail::new(
                    "Fourth operand byte of invokeinterface must be zero",
                    pc,
                    Reason::Bytecode,
                );
                return Err(e.into());
            }
        }
        if o == op::INVOKEDYNAMIC && (code[pc + 3] != 0 || code[pc + 4] != 0) {
            let e = Fail::new(
                "Third and fourth operand bytes of invokedynamic must be zero",
                pc,
                Reason::Bytecode,
            );
            return Err(e.into());
        }
        if name.starts_with('<') {
            if o != op::INVOKESPECIAL || name != "<init>" {
                let e = Fail::new(
                    "Illegal call to internal method",
                    pc,
                    Reason::Bytecode,
                );
                return Err(e.into());
            }
        } else if o == op::INVOKESPECIAL && !self.same_or_direct(cx, class) {
            let this = cx.this.clone();
            if !self.assignable(cx.class.loader, &this, &owner)? {
                let e = Fail::new(
                    "Bad invokespecial instruction: current class isn't \
                     assignable to reference class.",
                    pc,
                    Reason::Bytecode,
                );
                return Err(e.into());
            }
            if matches!(
                cx.pool.get(i),
                Some(Constant::InterfaceMethodref { .. })
            ) {
                let e = Fail::new(
                    "Bad invokespecial instruction: interface method \
                     reference is in an indirect superinterface.",
                    pc,
                    Reason::Bytecode,
                );
                return Err(e.into());
            }
        }
        for p in params.iter().rev() {
            self.pop_each(cx, f, &VType::of(p))?;
        }
        if o != op::INVOKESTATIC && o != op::INVOKEDYNAMIC {
            if name == "<init>" {
                self.invoke_init(
                    cx,
                    f,
                    pc,
                    i,
                    &owner,
                    desc,
                    in_try,
                    this_uninit,
                )?;
            } else if o == op::INVOKESPECIAL {
                let this = cx.this.clone();
                self.pop(cx, f, &this)?;
            } else if o == op::INVOKEVIRTUAL {
                let obj = self.pop(cx, f, &owner)?;
                let clone_of_array =
                    class == OBJECT && obj.array().is_some() && name == "clone";
                if obj != cx.this
                    && self.in_supers(cx, class)
                    && self.protected(cx, class, name, desc, true)?
                    && !clone_of_array
                    && !self.assignable(cx.class.loader, &obj, &cx.this)?
                {
                    let r = Reason::WrongType(
                        obj,
                        f.top_origin(),
                        Some((cx.this.to_string(), Origin::Implicit)),
                    );
                    let e = Fail::new(
                        "Bad access to protected data in invokevirtual",
                        pc,
                        r,
                    );
                    return Err(e.with(f).into());
                }
            } else {
                self.pop(cx, f, &owner)?;
            }
        }
        if ret != "V" {
            f.push_value(VType::of(ret))?;
        }
        Ok(())
    }

    /// invokespecial's own target: the current class, its superclass, or
    /// one of its direct superinterfaces.
    fn same_or_direct(&self, cx: &Cx, class: &str) -> bool {
        let c = cx.class;
        class == c.file_name()
            || c.super_class.is_some_and(|s| self.classes[s].name == class)
            || c.interfaces.iter().any(|&i| self.classes[i].name == class)
    }

    /// invokespecial of a constructor (verify_invoke_init): the object
    /// must be uninitialized, and the right class's; afterwards it is
    /// initialized, everywhere in the frame.
    #[allow(clippy::too_many_arguments)]
    fn invoke_init(
        &mut self,
        cx: &Cx,
        f: &mut Frame,
        pc: usize,
        i: u16,
        owner: &VType,
        desc: &str,
        in_try: bool,
        this_uninit: &mut bool,
    ) -> V<()> {
        let t = self.pop_ref(f)?;
        match &t {
            VType::UninitThis => {
                let sup =
                    cx.class.super_class.map(|s| self.classes[s].name.clone());
                let VType::Ref(n) = owner else { unreachable!() };
                if **n != *cx.class.file_name() && Some(n.to_string()) != sup {
                    let r = Reason::WrongType(
                        owner.clone(),
                        Origin::Implicit,
                        Some((cx.this.to_string(), Origin::Implicit)),
                    );
                    return Err(
                        Fail::new("Bad <init> method call", pc, r).into()
                    );
                }
                if in_try {
                    self.handlers(cx, f, pc, true)?;
                }
                let this = cx.this.clone();
                f.replace(&t, &this);
                f.this_uninit = false;
                *this_uninit = true;
            }
            VType::Uninit(at) => {
                let at = usize::from(*at);
                let code = &cx.code.code;
                if at + 3 > code.len() || code[at] != op::NEW {
                    let e = Fail::new(
                        "Expecting new instruction",
                        at,
                        Reason::Bytecode,
                    );
                    return Err(e.into());
                }
                let ni = u16::from_be_bytes([code[at + 1], code[at + 2]]);
                let new_type = self.cp_class(cx, pc, ni)?;
                if new_type != *owner {
                    let r = Reason::WrongType(
                        new_type,
                        Origin::Pool(ni),
                        Some((owner.to_string(), Origin::Pool(i))),
                    );
                    return Err(Fail::new(
                        "Call to wrong <init> method",
                        pc,
                        r,
                    )
                    .into());
                }
                let VType::Ref(n) = owner else { unreachable!() };
                if self.in_supers(cx, n)
                    && self.protected(cx, n, "<init>", desc, true)?
                    && !self.assignable(cx.class.loader, &new_type, &cx.this)?
                {
                    let r = Reason::WrongType(
                        new_type,
                        Origin::Pool(ni),
                        Some((cx.this.to_string(), Origin::Implicit)),
                    );
                    let e = Fail::new(
                        "Bad access to protected <init> method",
                        pc,
                        r,
                    );
                    return Err(e.into());
                }
                if in_try {
                    self.handlers(cx, f, pc, *this_uninit)?;
                }
                f.replace(&t, &new_type);
            }
            _ => {
                let r = Reason::WrongType(t.clone(), f.top_origin(), None);
                let e =
                    Fail::new("Bad operand type when invoking <init>", pc, r);
                return Err(e.with(f).into());
            }
        }
        Ok(())
    }
}

/// The target of a branch instruction.
/// The collector's view of a frame: reference or not, slot by slot.
/// HotSpot's own bytecodes (bytecodes.cpp at jdk-21+35: the "fast" and
/// "nofast" codes its interpreter rewrites to), 0xcb to 0xee, with their
/// lengths. HotSpot's verifier knows them: a class file that holds one
/// gets past generate_code_data when the instruction fits, then fails
/// with "Bad instruction: cb" when the verifier reaches it, and its
/// location names it. Found by chapter 19's verifier comparison.
const INTERNAL: [(&str, usize); 36] = [
    ("fast_agetfield", 3),
    ("fast_bgetfield", 3),
    ("fast_cgetfield", 3),
    ("fast_dgetfield", 3),
    ("fast_fgetfield", 3),
    ("fast_igetfield", 3),
    ("fast_lgetfield", 3),
    ("fast_sgetfield", 3),
    ("fast_aputfield", 3),
    ("fast_bputfield", 3),
    ("fast_zputfield", 3),
    ("fast_cputfield", 3),
    ("fast_dputfield", 3),
    ("fast_fputfield", 3),
    ("fast_iputfield", 3),
    ("fast_lputfield", 3),
    ("fast_sputfield", 3),
    ("fast_aload_0", 1),
    ("fast_iaccess_0", 4),
    ("fast_aaccess_0", 4),
    ("fast_faccess_0", 4),
    ("fast_iload", 2),
    ("fast_iload2", 4),
    ("fast_icaload", 3),
    ("fast_invokevfinal", 3),
    // The two switches have a lookupswitch's length (0 here).
    ("fast_linearswitch", 0),
    ("fast_binaryswitch", 0),
    ("fast_aldc", 2),
    ("fast_aldc_w", 3),
    ("return_register_finalizer", 1),
    ("invokehandle", 3),
    ("nofast_getfield", 3),
    ("nofast_putfield", 3),
    ("nofast_aload_0", 1),
    ("nofast_iload", 2),
    ("_shouldnotreachhere", 1),
];

fn internal_name(opcode: u8) -> Option<&'static str> {
    let i = usize::from(opcode).checked_sub(0xcb)?;
    INTERNAL.get(i).map(|e| e.0)
}

/// One of HotSpot's own bytecodes at `pc`, as an instruction of its
/// length with no operand, if it fits in the code.
fn internal_instruction(code: &[u8], pc: usize) -> Option<Instruction> {
    let opcode = code[pc];
    let i = usize::from(opcode).checked_sub(0xcb)?;
    let mut len = INTERNAL.get(i)?.1;
    if len == 0 {
        let mut c = code.to_vec();
        c[pc] = op::LOOKUPSWITCH;
        len = bytecode::decode(&c, pc).ok()?.len;
    }
    (pc + len <= code.len()).then_some(Instruction {
        pc,
        opcode,
        wide: false,
        len,
        operand: Operand::None,
    })
}

/// The checks of each method's code that HotSpot makes while it parses a
/// class file it will verify (ClassFileParser::parse_method and
/// parse_localvariable_table, when _need_verify), so before any method
/// is verified: the arguments fit into max_locals, and every
/// LocalVariableTable and LocalVariableTypeTable entry lies inside the
/// code and the locals. Found by chapter 19's verifier comparison.
fn format_checks(c: &Class, file: &ClassFile) -> Result<(), Abort> {
    let error = |msg: String| {
        let msg = format!("{msg} in class file {}", c.name);
        Err(Abort::exception("java.lang.ClassFormatError", msg))
    };
    for m in &file.methods {
        let Some(code) = m.attributes.iter().find_map(|a| match a {
            Attribute::Code(c) => Some(c),
            _ => None,
        }) else {
            continue;
        };
        let desc = file.pool.utf8(m.descriptor).unwrap_or("()V");
        let this = usize::from(m.access & access::STATIC == 0);
        let args = classfile::descriptor::method(desc)
            .map_or(0, |d| d.param_slots())
            + this;
        let max_locals = usize::from(code.max_locals);
        if args > max_locals {
            return error("Arguments can't fit into locals".to_string());
        }
        let len = code.code.len();
        for a in &code.attributes {
            let (table, name) = match a {
                Attribute::LocalVariableTable(t) => (t, "LocalVariableTable"),
                Attribute::LocalVariableTypeTable(t) => {
                    (t, "LocalVariableTypeTable")
                }
                _ => continue,
            };
            for v in table {
                let start = usize::from(v.start_pc);
                if start >= len {
                    return error(format!(
                        "Invalid start_pc {start} in {name}"
                    ));
                }
                if start + usize::from(v.length) > len {
                    let n = v.length;
                    return error(format!("Invalid length {n} in {name}"));
                }
                // A long or a double takes two slots (4894874); HotSpot
                // checks that only in LocalVariableTable.
                let sig = file.pool.utf8(v.descriptor).unwrap_or("");
                let lvt = name == "LocalVariableTable";
                let extra = usize::from(lvt && (sig == "J" || sig == "D"));
                if usize::from(v.slot) + extra >= max_locals {
                    let i = v.slot;
                    return error(format!("Invalid index {i} in {name}"));
                }
            }
        }
    }
    Ok(())
}

fn slots_of(f: &Frame) -> Slots {
    Slots {
        locals: f.locals.iter().map(VType::is_reference).collect(),
        stack: f.stack[..f.sp].iter().map(VType::is_reference).collect(),
    }
}

fn target(ins: &Instruction) -> i64 {
    match ins.operand {
        Operand::Branch(off) => ins.pc as i64 + i64::from(off),
        _ => -1,
    }
}

/// The StackMapTable's frames, made whole (StackMapReader): each frame is
/// written as a change to the one before, starting from the method's
/// first frame, at offset delta + 1 from it (the first at delta).
fn stack_maps(
    c: &Class,
    pool: &classfile::ConstantPool,
    code: &Code,
    first: &Frame,
    starts: &[bool],
) -> Result<Vec<Frame>, Box<Fail>> {
    let table = code.attributes.iter().find_map(|a| match a {
        Attribute::StackMapTable(t) => Some(t),
        _ => None,
    });
    let Some(table) = table else {
        return Ok(Vec::new());
    };
    let vtype = |t: &sm::VType| match t {
        sm::VType::Top => VType::Top,
        sm::VType::Integer => VType::Int,
        sm::VType::Float => VType::Float,
        sm::VType::Double => VType::Double,
        sm::VType::Long => VType::Long,
        sm::VType::Null => VType::Null,
        sm::VType::UninitializedThis => VType::UninitThis,
        sm::VType::Object(i) => {
            VType::class(pool.class_name(*i).unwrap_or(OBJECT))
        }
        sm::VType::Uninitialized(at) => VType::Uninit(*at),
    };
    let (max_locals, max_stack) = (first.locals.len(), first.stack.len());
    let mut maps: Vec<Frame> = Vec::new();
    let mut prev = first.clone();
    for (n, entry) in table.iter().enumerate() {
        let offset = match maps.last() {
            None => usize::from(entry.offset_delta),
            Some(m) => m.offset + usize::from(entry.offset_delta) + 1,
        };
        // The locals as a list of types; a long or double is one entry
        // here, and two slots in the frame.
        let mut locals: Vec<VType> = prev.locals[..prev.locals_size]
            .iter()
            .filter(|t| !t.is_cat2_2nd())
            .cloned()
            .collect();
        let mut stack = Vec::new();
        // StackMapReader::parse_verification_type: an Uninitialized must
        // name a `new` instruction.
        let types: Vec<&sm::VType> = match &entry.kind {
            FrameKind::SameLocals1Stack(t) => vec![t],
            FrameKind::Append(ts) => ts.iter().collect(),
            FrameKind::Full { locals, stack } => {
                locals.iter().chain(stack.iter()).collect()
            }
            _ => Vec::new(),
        };
        for t in types {
            if let sm::VType::Uninitialized(at) = t {
                let at = usize::from(*at);
                let is_new =
                    starts.get(at) == Some(&true) && code.code[at] == op::NEW;
                if !is_new {
                    let m = "StackMapTable format error: bad offset for \
                             Uninitialized";
                    return Err(format_error(m));
                }
            }
        }
        match &entry.kind {
            FrameKind::Same => {}
            FrameKind::SameLocals1Stack(t) => stack.push(vtype(t)),
            FrameKind::Chop(k) => {
                let k = usize::from(*k);
                if k > locals.len() {
                    return Err(format_error(BAD_SIZE));
                }
                locals.truncate(locals.len() - k);
            }
            FrameKind::Append(ts) => locals.extend(ts.iter().map(vtype)),
            FrameKind::Full {
                locals: l,
                stack: s,
            } => {
                locals = l.iter().map(vtype).collect();
                stack = s.iter().map(vtype).collect();
            }
        }
        let expand = |v: Vec<VType>| {
            let mut out = Vec::new();
            for t in v {
                let second = match t {
                    VType::Long => Some(VType::Long2),
                    VType::Double => Some(VType::Double2),
                    _ => None,
                };
                out.push(t);
                out.extend(second);
            }
            out
        };
        let (locals, stack) = (expand(locals), expand(stack));
        // check_verification_type_array_size: a ClassFormatError.
        if locals.len() > max_locals || stack.len() > max_stack {
            return Err(format_error(BAD_SIZE));
        }
        let mut f = Frame::new(locals, max_locals, max_stack);
        for (k, t) in stack.into_iter().enumerate() {
            f.stack[k] = t;
            f.sp = k + 1;
        }
        f.offset = offset;
        f.mark = f.sp;
        if offset >= starts.len() || !starts[offset] {
            return Err(bad_map(c, n, offset, &f));
        }
        prev = f.clone();
        maps.push(f);
    }
    Ok(maps)
}

const BAD_SIZE: &str = "StackMapTable format error: bad type array size";

/// A ClassFormatError the verifier finds (ClassVerifier::
/// class_format_error), which names the method.
fn format_error(msg: &str) -> Box<Fail> {
    let mut f = Fail::new(msg, 0, Reason::None);
    f.format = true;
    f
}

fn bad_map(_c: &Class, _n: usize, _offset: usize, f: &Frame) -> Box<Fail> {
    // ErrorContext::bad_stackmap: HotSpot's location is bci 0, whatever
    // the frame's offset.
    Fail::new("StackMapTable error: bad offset", 0, Reason::BadMap).with_map(f)
}

/// HotSpot's message for a failed method (ClassVerifier::
/// exception_message and ErrorContext::details): the headline, then
/// where, why, the frames, the bytecode, the handlers and the stack map.
fn report(
    c: &Class,
    file: &ClassFile,
    m: &Member,
    code: &Code,
    f: &Fail,
) -> Abort {
    let name = file.pool.utf8(m.name).unwrap_or("");
    let desc = file.pool.utf8(m.descriptor).unwrap_or("");
    if f.format {
        let sig = crate::class::java_signature(&c.name, name, desc);
        let msg = format!("{} in method '{sig}'", f.message);
        return Abort::exception("java.lang.ClassFormatError", msg);
    }
    let mut s = f.message.clone();
    if let Some(bci) = f.bci {
        s += "\nException Details:\n";
        // ErrorContext::location_details: the name of any opcode HotSpot
        // defines, its own internal ones included, even when the
        // instruction is cut short.
        let op = match code.code.get(bci) {
            Some(&o) => mnemonic(o)
                .or_else(|| internal_name(o))
                .unwrap_or("<illegal>"),
            None => "<invalid>",
        };
        let _ = writeln!(
            s,
            "  Location:\n    {}.{name}{desc} @{bci}: {op}",
            c.name
        );
        let _ = writeln!(s, "  Reason:\n    {}", f.reason.text());
        if let Some(fr) = &f.frame {
            s += "  Current Frame:\n";
            fr.print(&mut s, 4);
        }
        if let Some(fr) = &f.map {
            s += "  Stackmap Frame:\n";
            fr.print(&mut s, 4);
        }
        s += "  Bytecode:\n";
        hex_dump(&mut s, &code.code, 4);
        if !code.handlers.is_empty() {
            s += "  Exception Handler Table:\n";
            for h in &code.handlers {
                let _ = writeln!(
                    s,
                    "    bci [{}, {}] => handler: {}",
                    h.start_pc, h.end_pc, h.handler_pc
                );
            }
        }
        let table = code.attributes.iter().find_map(|a| match a {
            Attribute::StackMapTable(t) => Some(t),
            _ => None,
        });
        if let Some(t) = table {
            s += "  Stackmap Table:\n";
            print_table(&mut s, t);
        }
    }
    Abort::exception("java.lang.VerifyError", s)
}

/// HotSpot's stack_map_frame::print_on, one frame per line.
fn print_table(s: &mut String, table: &[sm::Frame]) {
    let item = |t: &sm::VType| match t {
        sm::VType::Top => "Top".to_string(),
        sm::VType::Integer => "Integer".to_string(),
        sm::VType::Float => "Float".to_string(),
        sm::VType::Double => "Double".to_string(),
        sm::VType::Long => "Long".to_string(),
        sm::VType::Null => "Null".to_string(),
        sm::VType::UninitializedThis => "UninitializedThis".to_string(),
        sm::VType::Uninitialized(at) => format!("Uninitialized[#{at}]"),
        sm::VType::Object(i) => format!("Object[#{i}]"),
    };
    let list =
        |v: &[sm::VType]| v.iter().map(item).collect::<Vec<_>>().join(",");
    let mut offset: i64 = -1;
    for f in table {
        offset += i64::from(f.offset_delta) + 1;
        let line = match &f.kind {
            FrameKind::Same if f.frame_type < 64 => {
                format!("same_frame(@{offset})")
            }
            FrameKind::Same => format!("same_frame_extended(@{offset})"),
            FrameKind::SameLocals1Stack(t) if f.frame_type < 128 => {
                format!("same_locals_1_stack_item_frame(@{offset},{})", item(t))
            }
            FrameKind::SameLocals1Stack(t) => {
                format!(
                    "same_locals_1_stack_item_extended(@{offset},{})",
                    item(t)
                )
            }
            FrameKind::Chop(k) => format!("chop_frame(@{offset},{k})"),
            FrameKind::Append(ts) => {
                format!("append_frame(@{offset},{})", list(ts))
            }
            FrameKind::Full { locals, stack } => {
                format!(
                    "full_frame(@{offset},{{{}}},{{{}}})",
                    list(locals),
                    list(stack)
                )
            }
        };
        let _ = writeln!(s, "    {line}");
    }
}
