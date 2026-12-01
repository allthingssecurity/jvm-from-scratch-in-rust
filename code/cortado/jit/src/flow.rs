//! The operand stack depth at every instruction, which is what lets a
//! template address its operands as fixed slots. JVMS 4.10.1 and 4.10.2
//! guarantee one depth per instruction, whichever path reaches it; a
//! method where two paths disagree, or that has jsr or ret (gone since
//! class file version 51, JVMS 4.9.1), is not compiled.
//!
//! Only the paths from pc 0 count. Code that only an exception handler
//! reaches never runs compiled: an exception always goes back to the
//! interpreter, which runs the handler.
use crate::Env;
use crate::op;
use classfile::bytecode::{Instruction, Operand, decode};

/// One instruction the compiler will emit, with the depth before it.
#[derive(Debug)]
pub struct Step {
    pub ins: Instruction,
    pub depth: usize,
}

/// The reachable instructions in pc order, and which pcs are branch
/// targets (they need a label).
#[derive(Debug)]
pub struct Flow {
    pub steps: Vec<Step>,
    pub targets: Vec<bool>,
}

/// Slots an instruction pops and pushes; None if the constant pool
/// cannot tell (a bad index).
fn effect(i: &Instruction, env: &dyn Env) -> Option<(usize, usize)> {
    let cp = |i: &Instruction| match i.operand {
        Operand::Cp(x) | Operand::CpByte(x, _) => Some(x),
        _ => None,
    };
    Some(match i.opcode {
        op::NOP | op::IINC | op::GOTO | op::GOTO_W | op::RETURN => (0, 0),
        op::ACONST_NULL..=op::ICONST_5 => (0, 1),
        op::LCONST_0 | op::LCONST_1 => (0, 2),
        op::FCONST_0..=op::FCONST_2 => (0, 1),
        op::DCONST_0 | op::DCONST_1 => (0, 2),
        op::BIPUSH | op::SIPUSH | op::LDC | op::LDC_W => (0, 1),
        op::LDC2_W => (0, 2),
        op::ILOAD | op::FLOAD | op::ALOAD => (0, 1),
        op::LLOAD | op::DLOAD => (0, 2),
        op::ILOAD_0..=op::ILOAD_3 => (0, 1),
        op::LLOAD_0..=op::LLOAD_3 => (0, 2),
        op::FLOAD_0..=op::FLOAD_3 => (0, 1),
        op::DLOAD_0..=op::DLOAD_3 => (0, 2),
        op::ALOAD_0..=op::ALOAD_3 => (0, 1),
        op::LALOAD | op::DALOAD => (2, 2),
        op::IALOAD..=op::SALOAD => (2, 1),
        op::ISTORE | op::FSTORE | op::ASTORE => (1, 0),
        op::LSTORE | op::DSTORE => (2, 0),
        op::ISTORE_0..=op::ISTORE_3 => (1, 0),
        op::LSTORE_0..=op::LSTORE_3 => (2, 0),
        op::FSTORE_0..=op::FSTORE_3 => (1, 0),
        op::DSTORE_0..=op::DSTORE_3 => (2, 0),
        op::ASTORE_0..=op::ASTORE_3 => (1, 0),
        op::LASTORE | op::DASTORE => (4, 0),
        op::IASTORE..=op::SASTORE => (3, 0),
        op::POP => (1, 0),
        op::POP2 => (2, 0),
        op::DUP => (1, 2),
        op::DUP_X1 => (2, 3),
        op::DUP_X2 => (3, 4),
        op::DUP2 => (2, 4),
        op::DUP2_X1 => (3, 5),
        op::DUP2_X2 => (4, 6),
        op::SWAP => (2, 2),
        op::IADD | op::ISUB | op::IMUL | op::IDIV | op::IREM => (2, 1),
        op::IAND | op::IOR | op::IXOR | op::ISHL | op::ISHR => (2, 1),
        op::IUSHR | op::FADD | op::FSUB | op::FMUL | op::FDIV => (2, 1),
        op::FREM => (2, 1),
        op::LADD | op::LSUB | op::LMUL | op::LDIV | op::LREM => (4, 2),
        op::LAND | op::LOR | op::LXOR => (4, 2),
        op::DADD | op::DSUB | op::DMUL | op::DDIV | op::DREM => (4, 2),
        op::LSHL | op::LSHR | op::LUSHR => (3, 2),
        op::INEG | op::FNEG => (1, 1),
        op::LNEG | op::DNEG => (2, 2),
        op::I2L | op::I2D | op::F2L | op::F2D => (1, 2),
        op::I2F | op::F2I | op::I2B | op::I2C | op::I2S => (1, 1),
        op::L2I | op::L2F | op::D2I | op::D2F => (2, 1),
        op::L2D | op::D2L => (2, 2),
        op::LCMP | op::DCMPL | op::DCMPG => (4, 1),
        op::FCMPL | op::FCMPG => (2, 1),
        op::IFEQ..=op::IFLE | op::IFNULL | op::IFNONNULL => (1, 0),
        op::IF_ICMPEQ..=op::IF_ACMPNE => (2, 0),
        op::TABLESWITCH | op::LOOKUPSWITCH => (1, 0),
        op::IRETURN | op::FRETURN | op::ARETURN | op::ATHROW => (1, 0),
        op::LRETURN | op::DRETURN => (2, 0),
        op::GETSTATIC => (0, env.field_slots(cp(i)?)?),
        op::PUTSTATIC => (env.field_slots(cp(i)?)?, 0),
        op::GETFIELD => (1, env.field_slots(cp(i)?)?),
        op::PUTFIELD => (1 + env.field_slots(cp(i)?)?, 0),
        op::INVOKEVIRTUAL..=op::INVOKEDYNAMIC => {
            let (args, ret) = env.call_slots(i.opcode, cp(i)?)?;
            let this = usize::from(
                i.opcode != op::INVOKESTATIC && i.opcode != op::INVOKEDYNAMIC,
            );
            (args + this, ret)
        }
        op::NEW => (0, 1),
        op::NEWARRAY | op::ANEWARRAY | op::ARRAYLENGTH => (1, 1),
        op::CHECKCAST | op::INSTANCEOF => (1, 1),
        op::MONITORENTER | op::MONITOREXIT => (1, 0),
        op::MULTIANEWARRAY => match i.operand {
            Operand::CpByte(_, dims) => (usize::from(dims), 1),
            _ => return None,
        },
        _ => return None, // jsr, ret, and the reserved opcodes
    })
}

/// Whether control can go on to the next instruction.
fn falls_through(opcode: u8) -> bool {
    !matches!(
        opcode,
        op::GOTO
            | op::GOTO_W
            | op::TABLESWITCH
            | op::LOOKUPSWITCH
            | op::IRETURN
            | op::LRETURN
            | op::FRETURN
            | op::DRETURN
            | op::ARETURN
            | op::RETURN
            | op::ATHROW
    )
}

/// The pcs an instruction may jump to.
pub fn targets(i: &Instruction) -> Vec<usize> {
    let at = |off: i32| i.pc.wrapping_add_signed(off as isize);
    match &i.operand {
        Operand::Branch(off) => vec![at(*off)],
        Operand::TableSwitch {
            default, offsets, ..
        } => std::iter::once(*default)
            .chain(offsets.iter().copied())
            .map(at)
            .collect(),
        Operand::LookupSwitch { default, pairs } => std::iter::once(*default)
            .chain(pairs.iter().map(|p| p.1))
            .map(at)
            .collect(),
        _ => Vec::new(),
    }
}

/// Walks every path from pc 0, recording the depth before each
/// instruction. `max_stack` bounds the depth, as the verifier would.
pub fn analyze(
    code: &[u8],
    max_stack: usize,
    env: &dyn Env,
) -> Result<Flow, String> {
    let mut depth: Vec<Option<usize>> = vec![None; code.len()];
    let mut found: Vec<Option<Instruction>> = vec![None; code.len()];
    let mut targets_at = vec![false; code.len()];
    let mut work = vec![(0usize, 0usize)];
    while let Some((pc, d)) = work.pop() {
        if pc >= code.len() {
            return Err(format!("control falls off the code at {pc}"));
        }
        match depth[pc] {
            Some(seen) if seen == d => continue,
            Some(seen) => {
                return Err(format!("pc {pc}: stack depth {seen} or {d}"));
            }
            None => depth[pc] = Some(d),
        }
        let i = decode(code, pc).map_err(|e| format!("pc {pc}: {e:?}"))?;
        let (pop, push) = effect(&i, env)
            .ok_or_else(|| format!("pc {pc}: opcode {:#04x}", i.opcode))?;
        if pop > d || d - pop + push > max_stack {
            return Err(format!("pc {pc}: stack {d} - {pop} + {push}"));
        }
        let next = d - pop + push;
        for t in targets(&i) {
            if t < code.len() {
                targets_at[t] = true;
            }
            work.push((t, next));
        }
        if falls_through(i.opcode) {
            work.push((pc + i.len, next));
        }
        found[pc] = Some(i);
    }
    let steps = found
        .into_iter()
        .zip(depth)
        .filter_map(|(i, d)| Some(Step { ins: i?, depth: d? }))
        .collect();
    Ok(Flow {
        steps,
        targets: targets_at,
    })
}
