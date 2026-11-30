//! Helpful NullPointerException messages (JEP 358): what the failing
//! instruction tried to do, and, found by simulating the method's operand
//! stack, which instruction pushed the null. A port of HotSpot's
//! ExceptionMessageBuilder (bytecodeUtils.cpp at jdk-21+35), so that the
//! text is HotSpot's, word for word.
use crate::class::{Class, Method};
use crate::op;
use classfile::Constant;
use classfile::bytecode::{self, Instruction, Operand};
use classfile::descriptor::{self, FieldType};

/// For each slot of a simulated operand stack, the pc of the instruction
/// that pushed it; None once two paths into an instruction disagree.
#[derive(Clone)]
struct Stack {
    slots: Vec<Option<u16>>,
    /// Locals 0 to 63 that some store has written: a local nobody wrote
    /// still holds its parameter.
    written: u64,
}

impl Stack {
    fn push(&mut self, pc: usize, size: usize) {
        for _ in 0..size {
            self.slots.push(u16::try_from(pc).ok());
        }
    }
    fn pop(&mut self, n: usize) {
        let keep = self.slots.len().saturating_sub(n);
        self.slots.truncate(keep);
    }
    /// Slot `i` counted from the top, 0 being the top.
    fn get(&self, i: usize) -> Option<u16> {
        let n = self.slots.len();
        if i < n { self.slots[n - 1 - i] } else { None }
    }
    fn write(&mut self, local: usize) {
        if local < 64 {
            self.written |= 1 << local;
        }
    }
    fn was_written(&self, local: usize) -> bool {
        local >= 64 || self.written & (1 << local) != 0
    }
    fn merge(&mut self, other: &Stack) {
        for (a, b) in self.slots.iter_mut().zip(&other.slots) {
            if a != b {
                *a = None;
            }
        }
        self.written |= other.written;
    }
}

/// Slots of a field or return type: 0 for void, 2 for long and double.
fn size(t: Option<&FieldType>) -> usize {
    t.map_or(0, |t| t.slots())
}

struct Builder<'a> {
    class: &'a Class,
    method: &'a Method,
    stacks: Vec<Option<Stack>>,
    all_processed: bool,
    added: bool,
}

/// The message HotSpot gives the NullPointerException the instruction at
/// `pc` throws, or None for an instruction that cannot throw one (and
/// for a constructor call, which HotSpot leaves without a message).
pub fn message(class: &Class, method: &Method, pc: usize) -> Option<String> {
    let code = &method.code;
    let ins = bytecode::decode(code, pc).ok()?;
    let slot = null_slot(class, &ins)?;
    let mut b = Builder {
        class,
        method,
        stacks: vec![None; code.len() + 1],
        all_processed: false,
        added: true,
    };
    b.stacks[0] = Some(Stack {
        slots: Vec::new(),
        written: 0,
    });
    // A handler starts with the exception on its stack.
    for h in method.handlers.iter() {
        let at = usize::from(h.handler_pc);
        if at < b.stacks.len() && b.stacks[at].is_none() {
            let mut s = Stack {
                slots: Vec::new(),
                written: 0,
            };
            s.push(at, 1);
            b.stacks[at] = Some(s);
        }
    }
    // HotSpot's loop: sweep the code until every instruction has a stack
    // or a sweep adds nothing, stopping early once `pc` has one.
    while !b.all_processed && b.added {
        b.all_processed = true;
        b.added = false;
        let mut i = 0;
        while i < code.len() {
            i += b.step(i);
            if i == pc && b.stacks[i].is_some() {
                b.all_processed = true;
                break;
            }
        }
    }
    let mut msg = failed_action(class, &ins);
    b.cause(&mut msg, pc, slot);
    Some(msg)
}

/// Which slot of the stack holds the reference that was null, counted
/// from the top (get_NPE_null_slot).
fn null_slot(class: &Class, ins: &Instruction) -> Option<usize> {
    let cp = match ins.operand {
        Operand::Cp(i) | Operand::CpByte(i, _) => i,
        _ => 0,
    };
    Some(match ins.opcode {
        op::GETFIELD
        | op::ARRAYLENGTH
        | op::ATHROW
        | op::MONITORENTER
        | op::MONITOREXIT => 0,
        op::IALOAD..=op::SALOAD => 1,
        op::LASTORE | op::DASTORE => 3,
        op::IASTORE..=op::SASTORE => 2,
        op::PUTFIELD => {
            let (_, _, d) = class.member_ref(cp)?;
            size(descriptor::field(d).as_ref())
        }
        op::INVOKEVIRTUAL | op::INVOKESPECIAL | op::INVOKEINTERFACE => {
            let (_, name, d) = class.member_ref(cp)?;
            // HotSpot: a constructor call on null is an NPE the program
            // made itself (new NullPointerException()); no message.
            if name == "<init>" {
                return None;
            }
            descriptor::method(d)?.param_slots()
        }
        _ => return None,
    })
}

/// The first half: what could not be done (print_NPE_failed_action).
fn failed_action(class: &Class, ins: &Instruction) -> String {
    let cp = match ins.operand {
        Operand::Cp(i) | Operand::CpByte(i, _) => i,
        _ => 0,
    };
    let kind = |o: u8| match o {
        0 => "int",
        1 => "long",
        2 => "float",
        3 => "double",
        4 => "object",
        5 => "byte/boolean",
        6 => "char",
        _ => "short",
    };
    let field = || class.member_ref(cp).map_or("", |(_, n, _)| n);
    match ins.opcode {
        o @ op::IALOAD..=op::SALOAD => {
            format!("Cannot load from {} array", kind(o - op::IALOAD))
        }
        o @ op::IASTORE..=op::SASTORE => {
            format!("Cannot store to {} array", kind(o - op::IASTORE))
        }
        op::ARRAYLENGTH => "Cannot read the array length".to_string(),
        op::ATHROW => "Cannot throw exception".to_string(),
        op::MONITORENTER => "Cannot enter synchronized block".to_string(),
        op::MONITOREXIT => "Cannot exit synchronized block".to_string(),
        op::GETFIELD => format!("Cannot read field \"{}\"", field()),
        op::PUTFIELD => format!("Cannot assign field \"{}\"", field()),
        _ => format!("Cannot invoke \"{}\"", method_name(class, cp)),
    }
}

/// `Animal.sound()`: the class named in the constant pool, java.lang.
/// dropped from Object and String, then the parameter types
/// (print_method_name).
pub fn method_name(class: &Class, cp: u16) -> String {
    let (c, n, d) = class.member_ref(cp).unwrap_or(("?", "?", "()V"));
    let params: Vec<String> = descriptor::method(d)
        .map(|d| d.params.iter().map(|t| short(&t.to_string())).collect())
        .unwrap_or_default();
    format!("{}.{n}({})", short(&c.replace('/', ".")), params.join(", "))
}

fn short(name: &str) -> String {
    match name {
        "java.lang.Object" => "Object".to_string(),
        "java.lang.String" => "String".to_string(),
        n => n.to_string(),
    }
}

impl Builder<'_> {
    fn pool_member(&self, cp: u16) -> (&str, &str, &str) {
        self.class.member_ref(cp).unwrap_or(("?", "?", "()V"))
    }

    /// Simulates the instruction at `pc` on a copy of its stack and
    /// merges the result into its successors (do_instruction). Returns
    /// its length.
    fn step(&mut self, pc: usize) -> usize {
        let Ok(ins) = bytecode::decode(&self.method.code, pc) else {
            return self.method.code.len() - pc;
        };
        let Some(mut s) = self.stacks[pc].clone() else {
            self.all_processed = false;
            return ins.len;
        };
        let target = |off: i32| pc.checked_add_signed(off as isize);
        let mut next = true;
        let mut dests: Vec<usize> = Vec::new();
        let cp = match ins.operand {
            Operand::Cp(i) | Operand::CpByte(i, _) => i,
            _ => 0,
        };
        let local = match ins.operand {
            Operand::Local(n) => usize::from(n),
            _ => 0,
        };
        match ins.opcode {
            op::NOP | op::IINC => {}
            op::ACONST_NULL..=op::DCONST_1 => {
                let two = matches!(
                    ins.opcode,
                    op::LCONST_0 | op::LCONST_1 | op::DCONST_0 | op::DCONST_1
                );
                s.push(pc, if two { 2 } else { 1 });
            }
            op::BIPUSH | op::SIPUSH | op::NEW => s.push(pc, 1),
            op::LDC | op::LDC_W | op::LDC2_W => {
                let pool = self.class.pool();
                let two = matches!(
                    pool.get(cp),
                    Some(Constant::Long(_) | Constant::Double(_))
                );
                s.push(pc, if two { 2 } else { 1 });
            }
            op::ILOAD | op::FLOAD | op::ALOAD => s.push(pc, 1),
            op::LLOAD | op::DLOAD => s.push(pc, 2),
            op::ILOAD_0..=op::ALOAD_3 => {
                let two = matches!(
                    ins.opcode,
                    op::LLOAD_0..=op::LLOAD_3 | op::DLOAD_0..=op::DLOAD_3
                );
                s.push(pc, if two { 2 } else { 1 });
            }
            o @ op::IALOAD..=op::SALOAD => {
                s.pop(2);
                let two = o == op::LALOAD || o == op::DALOAD;
                s.push(pc, if two { 2 } else { 1 });
            }
            op::ISTORE | op::FSTORE | op::ASTORE => {
                s.write(local);
                s.pop(1);
            }
            op::LSTORE | op::DSTORE => {
                s.write(local);
                s.pop(2);
            }
            o @ op::ISTORE_0..=op::ASTORE_3 => {
                let n = usize::from((o - op::ISTORE_0) % 4);
                s.write(n);
                let two = matches!(
                    o,
                    op::LSTORE_0..=op::LSTORE_3 | op::DSTORE_0..=op::DSTORE_3
                );
                s.pop(if two { 2 } else { 1 });
            }
            op::LASTORE | op::DASTORE => s.pop(4),
            op::IASTORE..=op::SASTORE => s.pop(3),
            op::POP | op::MONITORENTER | op::MONITOREXIT => s.pop(1),
            op::POP2 => s.pop(2),
            op::DUP => s.slots.push(s.get(0)),
            op::DUP_X1 => {
                let (a, b) = (s.get(0), s.get(1));
                s.pop(2);
                s.slots.extend([a, b, a]);
            }
            op::DUP_X2 => {
                let (a, b, c) = (s.get(0), s.get(1), s.get(2));
                s.pop(3);
                s.slots.extend([a, c, b, a]);
            }
            op::DUP2 => {
                let (a, b) = (s.get(0), s.get(1));
                s.slots.extend([b, a]);
            }
            op::DUP2_X1 => {
                let (a, b, c) = (s.get(0), s.get(1), s.get(2));
                s.pop(3);
                s.slots.extend([b, a, c, b, a]);
            }
            op::DUP2_X2 => {
                let (a, b, c, d) = (s.get(0), s.get(1), s.get(2), s.get(3));
                s.pop(4);
                s.slots.extend([b, a, d, c, b, a]);
            }
            op::SWAP => {
                let (a, b) = (s.get(0), s.get(1));
                s.pop(2);
                s.slots.extend([a, b]);
            }
            // Binary arithmetic: two operands of the result's size.
            o @ (op::IADD..=op::DREM | op::IAND..=op::LXOR) => {
                let n = arith_size(o).unwrap_or(1);
                s.pop(2 * n);
                s.push(pc, n);
            }
            o @ op::INEG..=op::DNEG => {
                let n = arith_size(o).unwrap_or(1);
                s.pop(n);
                s.push(pc, n);
            }
            o @ op::ISHL..=op::LUSHR => {
                let n = if (o - op::ISHL) % 2 == 1 { 2 } else { 1 };
                s.pop(1 + n);
                s.push(pc, n);
            }
            o @ op::I2L..=op::I2S => {
                let (from, to) = conversion(o);
                s.pop(from);
                s.push(pc, to);
            }
            op::LCMP | op::DCMPL | op::DCMPG => {
                s.pop(4);
                s.push(pc, 1);
            }
            op::FCMPL | op::FCMPG => {
                s.pop(2);
                s.push(pc, 1);
            }
            op::IFEQ..=op::IFLE | op::IFNULL | op::IFNONNULL => {
                s.pop(1);
                dests.extend(branch(&ins).and_then(target));
            }
            op::IF_ICMPEQ..=op::IF_ACMPNE => {
                s.pop(2);
                dests.extend(branch(&ins).and_then(target));
            }
            op::GOTO | op::GOTO_W => {
                next = false;
                dests.extend(branch(&ins).and_then(target));
            }
            op::JSR | op::JSR_W => {
                s.push(pc, 1);
                next = false;
                dests.extend(branch(&ins).and_then(target));
            }
            op::RET => next = false,
            op::TABLESWITCH | op::LOOKUPSWITCH => {
                s.pop(1);
                match &ins.operand {
                    Operand::TableSwitch {
                        default, offsets, ..
                    } => {
                        dests.extend(target(*default));
                        dests.extend(offsets.iter().filter_map(|&o| target(o)));
                    }
                    Operand::LookupSwitch { default, pairs } => {
                        dests.extend(target(*default));
                        dests.extend(
                            pairs.iter().filter_map(|&(_, o)| target(o)),
                        );
                    }
                    _ => {}
                }
            }
            op::IRETURN | op::FRETURN | op::ARETURN | op::ATHROW => {
                s.pop(1);
                next = false;
            }
            op::LRETURN | op::DRETURN => {
                s.pop(2);
                next = false;
            }
            op::RETURN => next = false,
            op::GETSTATIC | op::GETFIELD => {
                let (_, _, d) = self.pool_member(cp);
                let n = size(descriptor::field(d).as_ref());
                if ins.opcode == op::GETFIELD {
                    s.pop(1);
                }
                s.push(pc, n);
            }
            op::PUTSTATIC | op::PUTFIELD => {
                let (_, _, d) = self.pool_member(cp);
                let n = size(descriptor::field(d).as_ref());
                s.pop(n + usize::from(ins.opcode == op::PUTFIELD));
            }
            op::INVOKEVIRTUAL
            | op::INVOKESPECIAL
            | op::INVOKESTATIC
            | op::INVOKEINTERFACE
            | op::INVOKEDYNAMIC => {
                let d = if ins.opcode == op::INVOKEDYNAMIC {
                    self.indy_descriptor(cp)
                } else {
                    self.pool_member(cp).2.to_string()
                };
                let Some(d) = descriptor::method(&d) else {
                    return ins.len;
                };
                let this =
                    !matches!(ins.opcode, op::INVOKESTATIC | op::INVOKEDYNAMIC);
                s.pop(d.param_slots() + usize::from(this));
                s.push(pc, size(d.ret.as_ref()));
            }
            op::NEWARRAY | op::ANEWARRAY | op::INSTANCEOF => {
                s.pop(1);
                s.push(pc, 1);
            }
            op::ARRAYLENGTH => {
                s.pop(1);
                s.push(pc, 1);
            }
            op::CHECKCAST => {}
            op::MULTIANEWARRAY => {
                if let Operand::CpByte(_, dims) = ins.operand {
                    s.pop(usize::from(dims));
                }
                s.push(pc, 1);
            }
            _ => {
                // HotSpot gives up on what it does not know, keeping the
                // stacks it has.
                self.all_processed = false;
                self.added = false;
                return ins.len;
            }
        }
        if next {
            dests.push(pc + ins.len);
        }
        for d in dests {
            if d >= self.stacks.len() {
                continue;
            }
            match &mut self.stacks[d] {
                Some(old) => old.merge(&s),
                slot => {
                    self.added = true;
                    *slot = Some(s.clone());
                }
            }
        }
        ins.len
    }

    fn indy_descriptor(&self, cp: u16) -> String {
        let pool = self.class.pool();
        match pool.get(cp) {
            Some(Constant::InvokeDynamic { name_and_type, .. }) => pool
                .name_and_type(*name_and_type)
                .map_or("()V".to_string(), |(_, d)| d.to_string()),
            _ => "()V".to_string(),
        }
    }

    /// The second half: " because \"...\" is null" (print_NPE_cause).
    fn cause(&self, out: &mut String, pc: usize, slot: usize) {
        if self.cause0(out, pc, slot, MAX_DETAIL, false, Some(" because \"")) {
            out.push_str("\" is null");
        }
    }

    /// What pushed slot `slot` at `pc`, in words; false if it cannot say
    /// (print_NPE_cause0). `detail` limits the recursion; `inner` is set
    /// inside an array index.
    fn cause0(
        &self,
        out: &mut String,
        pc: usize,
        slot: usize,
        detail: usize,
        inner: bool,
        prefix: Option<&str>,
    ) -> bool {
        if detail == 0 {
            return false;
        }
        let Some(Some(stack)) = self.stacks.get(pc) else {
            return false;
        };
        let Some(source) = stack.get(slot) else {
            return false;
        };
        let source = usize::from(source);
        let Ok(ins) = bytecode::decode(&self.method.code, source) else {
            return false;
        };
        let is_invoke = matches!(
            ins.opcode,
            op::INVOKEVIRTUAL
                | op::INVOKESPECIAL
                | op::INVOKESTATIC
                | op::INVOKEINTERFACE
        );
        if detail == MAX_DETAIL
            && !is_invoke
            && let Some(p) = prefix
        {
            out.push_str(p);
        }
        let cp = match ins.operand {
            Operand::Cp(i) | Operand::CpByte(i, _) => i,
            _ => 0,
        };
        match ins.opcode {
            o @ (op::ILOAD_0..=op::ILOAD_3 | op::ALOAD_0..=op::ALOAD_3) => {
                let n = usize::from((o - op::ILOAD_0) % 4);
                self.local(out, source, n, !stack.was_written(n));
            }
            op::ILOAD | op::ALOAD => {
                let Operand::Local(n) = ins.operand else {
                    return false;
                };
                let n = usize::from(n);
                self.local(out, source, n, !stack.was_written(n));
            }
            op::ACONST_NULL => out.push_str("null"),
            o @ op::ICONST_M1..=op::ICONST_5 => out.push_str(
                &(i32::from(o) - i32::from(op::ICONST_0)).to_string(),
            ),
            // HotSpot prints sipush's operand as an unsigned u2.
            op::BIPUSH => {
                let Operand::Int(v) = ins.operand else {
                    return false;
                };
                out.push_str(&v.to_string());
            }
            op::SIPUSH => {
                let Operand::Int(v) = ins.operand else {
                    return false;
                };
                out.push_str(&(v as u16).to_string());
            }
            op::IALOAD | op::AALOAD => {
                if !self.cause0(out, source, 1, detail - 1, inner, None) {
                    out.push_str("<array>");
                }
                out.push('[');
                if !self.cause0(out, source, 0, detail, true, None) {
                    out.push_str("...");
                }
                out.push(']');
            }
            op::GETSTATIC => {
                let (c, n, _) = self.pool_member(cp);
                out.push_str(&format!("{}.{n}", short(&c.replace('/', "."))));
            }
            op::GETFIELD => {
                if self.cause0(out, source, 0, detail - 1, inner, None) {
                    out.push('.');
                }
                out.push_str(self.pool_member(cp).1);
            }
            op::INVOKEVIRTUAL
            | op::INVOKESPECIAL
            | op::INVOKESTATIC
            | op::INVOKEINTERFACE => {
                if detail == MAX_DETAIL && !inner {
                    out.push_str(" because the return value of \"");
                }
                out.push_str(&method_name(self.class, cp));
            }
            _ => return false,
        }
        true
    }

    /// A local variable's name: from the LocalVariableTable if javac
    /// wrote one, else `this`, `<parameterN>` for a parameter nobody
    /// overwrote, or `<localN>` (print_local_var).
    fn local(&self, out: &mut String, pc: usize, slot: usize, param: bool) {
        let m = self.method;
        for v in m.locals.iter() {
            let start = usize::from(v.start_pc);
            let end = start + usize::from(v.length);
            if (start..end).contains(&pc) && usize::from(v.slot) == slot {
                let pool = self.class.pool();
                out.push_str(pool.utf8(v.name).unwrap_or("?"));
                return;
            }
        }
        if !m.is_static() && slot == 0 && param {
            out.push_str("this");
            return;
        }
        let mut at = usize::from(!m.is_static());
        let params = descriptor::method(&m.descriptor).map(|d| d.params);
        for (i, t) in params.unwrap_or_default().iter().enumerate() {
            if (at..at + t.slots()).contains(&slot) {
                if param {
                    out.push_str(&format!("<parameter{}>", i + 1));
                    return;
                }
                break;
            }
            at += t.slots();
        }
        out.push_str(&format!("<local{slot}>"));
    }
}

/// HotSpot's _max_cause_detail: how deep a description may go.
const MAX_DETAIL: usize = 5;

/// The branch offset of a branch instruction.
fn branch(ins: &Instruction) -> Option<i32> {
    match ins.operand {
        Operand::Branch(off) => Some(off),
        _ => None,
    }
}

/// The operand size of iadd ... lxor and ineg ... dneg: the opcodes go
/// int, long, float, double in turn (JVMS 7).
fn arith_size(o: u8) -> Option<usize> {
    let base = match o {
        op::IADD..=op::DREM => op::IADD,
        op::INEG..=op::DNEG => op::INEG,
        op::IAND..=op::LXOR => {
            return Some(if (o - op::IAND) % 2 == 1 { 2 } else { 1 });
        }
        _ => return None,
    };
    Some(match (o - base) % 4 {
        1 | 3 => 2,
        _ => 1,
    })
}

/// Slots popped and pushed by the conversions i2l ... i2s.
fn conversion(o: u8) -> (usize, usize) {
    match o {
        op::I2L | op::I2D => (1, 2),
        op::I2F | op::F2I | op::I2B | op::I2C | op::I2S => (1, 1),
        op::L2I | op::L2F | op::D2I | op::D2F => (2, 1),
        op::L2D | op::D2L => (2, 2),
        op::F2L | op::F2D => (1, 2),
        _ => (1, 1),
    }
}
