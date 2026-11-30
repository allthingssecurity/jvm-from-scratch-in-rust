//! Decoding instructions (JVMS chapters 6 and 7): opcode names and the
//! operands that follow each opcode. Used by cjavap; chapter 4's
//! interpreter reads the same bytes in its own loop.

/// What follows an opcode in the code array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operand {
    None,
    /// A local variable index (iload, astore, ret; u2 after `wide`).
    Local(u16),
    /// iinc: a local and a signed constant (i16 after `wide`).
    LocalConst(u16, i16),
    /// bipush, sipush: a signed constant.
    Int(i32),
    /// A branch offset, relative to the instruction's own pc.
    Branch(i32),
    /// A constant pool index.
    Cp(u16),
    /// invokeinterface (count), invokedynamic (0), multianewarray (dims).
    CpByte(u16, u8),
    /// newarray: the element type code (JVMS Table 6.5.newarray-A).
    ArrayType(u8),
    TableSwitch {
        default: i32,
        low: i32,
        high: i32,
        offsets: Vec<i32>,
    },
    LookupSwitch {
        default: i32,
        pairs: Vec<(i32, i32)>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub pc: usize,
    pub opcode: u8,
    /// Prefixed by `wide` (opcode 0xc4), which widens the operands.
    pub wide: bool,
    /// Length in bytes, prefix and padding included.
    pub len: usize,
    pub operand: Operand,
}

/// Why the bytes at `pc` are not an instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    UnknownOpcode(u8),
    Truncated,
    BadWide(u8),
    BadSwitch,
}

#[derive(Clone, Copy)]
enum Kind {
    None,
    Local,
    Iinc,
    Byte,
    Short,
    Branch,
    BranchW,
    Cp1,
    Cp2,
    Cp2Byte,
    Cp2Zero,
    ArrayType,
    Table,
    Lookup,
}

/// Names of opcodes 0 to 201 (0xc9), in order (JVMS chapter 7).
const NAMES: [&str; 202] = [
    "nop",
    "aconst_null",
    "iconst_m1",
    "iconst_0",
    "iconst_1",
    "iconst_2",
    "iconst_3",
    "iconst_4",
    "iconst_5",
    "lconst_0",
    "lconst_1",
    "fconst_0",
    "fconst_1",
    "fconst_2",
    "dconst_0",
    "dconst_1",
    "bipush",
    "sipush",
    "ldc",
    "ldc_w",
    "ldc2_w",
    "iload",
    "lload",
    "fload",
    "dload",
    "aload",
    "iload_0",
    "iload_1",
    "iload_2",
    "iload_3",
    "lload_0",
    "lload_1",
    "lload_2",
    "lload_3",
    "fload_0",
    "fload_1",
    "fload_2",
    "fload_3",
    "dload_0",
    "dload_1",
    "dload_2",
    "dload_3",
    "aload_0",
    "aload_1",
    "aload_2",
    "aload_3",
    "iaload",
    "laload",
    "faload",
    "daload",
    "aaload",
    "baload",
    "caload",
    "saload",
    "istore",
    "lstore",
    "fstore",
    "dstore",
    "astore",
    "istore_0",
    "istore_1",
    "istore_2",
    "istore_3",
    "lstore_0",
    "lstore_1",
    "lstore_2",
    "lstore_3",
    "fstore_0",
    "fstore_1",
    "fstore_2",
    "fstore_3",
    "dstore_0",
    "dstore_1",
    "dstore_2",
    "dstore_3",
    "astore_0",
    "astore_1",
    "astore_2",
    "astore_3",
    "iastore",
    "lastore",
    "fastore",
    "dastore",
    "aastore",
    "bastore",
    "castore",
    "sastore",
    "pop",
    "pop2",
    "dup",
    "dup_x1",
    "dup_x2",
    "dup2",
    "dup2_x1",
    "dup2_x2",
    "swap",
    "iadd",
    "ladd",
    "fadd",
    "dadd",
    "isub",
    "lsub",
    "fsub",
    "dsub",
    "imul",
    "lmul",
    "fmul",
    "dmul",
    "idiv",
    "ldiv",
    "fdiv",
    "ddiv",
    "irem",
    "lrem",
    "frem",
    "drem",
    "ineg",
    "lneg",
    "fneg",
    "dneg",
    "ishl",
    "lshl",
    "ishr",
    "lshr",
    "iushr",
    "lushr",
    "iand",
    "land",
    "ior",
    "lor",
    "ixor",
    "lxor",
    "iinc",
    "i2l",
    "i2f",
    "i2d",
    "l2i",
    "l2f",
    "l2d",
    "f2i",
    "f2l",
    "f2d",
    "d2i",
    "d2l",
    "d2f",
    "i2b",
    "i2c",
    "i2s",
    "lcmp",
    "fcmpl",
    "fcmpg",
    "dcmpl",
    "dcmpg",
    "ifeq",
    "ifne",
    "iflt",
    "ifge",
    "ifgt",
    "ifle",
    "if_icmpeq",
    "if_icmpne",
    "if_icmplt",
    "if_icmpge",
    "if_icmpgt",
    "if_icmple",
    "if_acmpeq",
    "if_acmpne",
    "goto",
    "jsr",
    "ret",
    "tableswitch",
    "lookupswitch",
    "ireturn",
    "lreturn",
    "freturn",
    "dreturn",
    "areturn",
    "return",
    "getstatic",
    "putstatic",
    "getfield",
    "putfield",
    "invokevirtual",
    "invokespecial",
    "invokestatic",
    "invokeinterface",
    "invokedynamic",
    "new",
    "newarray",
    "anewarray",
    "arraylength",
    "athrow",
    "checkcast",
    "instanceof",
    "monitorenter",
    "monitorexit",
    "wide",
    "multianewarray",
    "ifnull",
    "ifnonnull",
    "goto_w",
    "jsr_w",
];

/// The mnemonic of an opcode, if the JVMS defines it.
pub fn mnemonic(opcode: u8) -> Option<&'static str> {
    NAMES.get(usize::from(opcode)).copied()
}

fn kind(op: u8) -> Kind {
    match op {
        0x10 => Kind::Byte,
        0x11 => Kind::Short,
        0x12 => Kind::Cp1,
        0x13 | 0x14 => Kind::Cp2,
        0x15..=0x19 | 0x36..=0x3a | 0xa9 => Kind::Local,
        0x84 => Kind::Iinc,
        0x99..=0xa8 | 0xc6 | 0xc7 => Kind::Branch,
        0xc8 | 0xc9 => Kind::BranchW,
        0xaa => Kind::Table,
        0xab => Kind::Lookup,
        0xb2..=0xb8 | 0xbb | 0xbd | 0xc0 | 0xc1 => Kind::Cp2,
        0xb9 | 0xba => Kind::Cp2Zero,
        0xbc => Kind::ArrayType,
        0xc5 => Kind::Cp2Byte,
        _ => Kind::None,
    }
}

/// A view of the code array that turns every out-of-range read into
/// DecodeError::Truncated.
struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn u1(&self, i: usize) -> Result<u8, DecodeError> {
        self.0.get(i).copied().ok_or(DecodeError::Truncated)
    }
    fn u2(&self, i: usize) -> Result<u16, DecodeError> {
        Ok(u16::from_be_bytes([self.u1(i)?, self.u1(i + 1)?]))
    }
    fn i4(&self, i: usize) -> Result<i32, DecodeError> {
        let b = [
            self.u1(i)?,
            self.u1(i + 1)?,
            self.u1(i + 2)?,
            self.u1(i + 3)?,
        ];
        Ok(i32::from_be_bytes(b))
    }
}

/// Decodes the instruction at `pc`.
pub fn decode(code: &[u8], pc: usize) -> Result<Instruction, DecodeError> {
    let b = Bytes(code);
    let opcode = b.u1(pc)?;
    if opcode == 0xc4 {
        return decode_wide(&b, pc);
    }
    if mnemonic(opcode).is_none() {
        return Err(DecodeError::UnknownOpcode(opcode));
    }
    let (len, operand) = match kind(opcode) {
        Kind::None => (1, Operand::None),
        Kind::Local => (2, Operand::Local(u16::from(b.u1(pc + 1)?))),
        Kind::Iinc => {
            let c = i16::from(b.u1(pc + 2)? as i8);
            (3, Operand::LocalConst(u16::from(b.u1(pc + 1)?), c))
        }
        Kind::Byte => (2, Operand::Int(i32::from(b.u1(pc + 1)? as i8))),
        Kind::Short => (3, Operand::Int(i32::from(b.u2(pc + 1)? as i16))),
        Kind::Branch => (3, Operand::Branch(i32::from(b.u2(pc + 1)? as i16))),
        Kind::BranchW => (5, Operand::Branch(b.i4(pc + 1)?)),
        Kind::Cp1 => (2, Operand::Cp(u16::from(b.u1(pc + 1)?))),
        Kind::Cp2 => (3, Operand::Cp(b.u2(pc + 1)?)),
        Kind::Cp2Byte | Kind::Cp2Zero => {
            let len = if matches!(kind(opcode), Kind::Cp2Byte) {
                4
            } else {
                5
            };
            (len, Operand::CpByte(b.u2(pc + 1)?, b.u1(pc + 3)?))
        }
        Kind::ArrayType => (2, Operand::ArrayType(b.u1(pc + 1)?)),
        Kind::Table | Kind::Lookup => return decode_switch(&b, pc, opcode),
    };
    // The last operand byte must exist even if nothing read it.
    b.u1(pc + len - 1)?;
    Ok(Instruction {
        pc,
        opcode,
        wide: false,
        len,
        operand,
    })
}

/// JVMS 6.5.wide: `wide` widens a local index to u2, and iinc's constant
/// to i16, for the loads, stores, ret and iinc.
fn decode_wide(b: &Bytes, pc: usize) -> Result<Instruction, DecodeError> {
    let opcode = b.u1(pc + 1)?;
    let index = b.u2(pc + 2)?;
    let (len, operand) = match kind(opcode) {
        Kind::Local => (4, Operand::Local(index)),
        Kind::Iinc => (6, Operand::LocalConst(index, b.u2(pc + 4)? as i16)),
        _ => return Err(DecodeError::BadWide(opcode)),
    };
    Ok(Instruction {
        pc,
        opcode,
        wide: true,
        len,
        operand,
    })
}

/// tableswitch and lookupswitch: 0 to 3 bytes of padding so the operands
/// start at a multiple of 4 from the start of the code (JVMS 6.5).
fn decode_switch(
    b: &Bytes,
    pc: usize,
    opcode: u8,
) -> Result<Instruction, DecodeError> {
    let start = (pc + 4) & !3;
    let default = b.i4(start)?;
    let (len, operand) = if opcode == 0xaa {
        let low = b.i4(start + 4)?;
        let high = b.i4(start + 8)?;
        if low > high {
            return Err(DecodeError::BadSwitch);
        }
        let n = (i64::from(high) - i64::from(low) + 1) as usize;
        // Check the length before allocating: n comes from the file.
        let end = start + 12 + 4 * n;
        b.u1(end - 1)?;
        let offsets = (0..n)
            .map(|i| b.i4(start + 12 + 4 * i))
            .collect::<Result<_, _>>()?;
        let op = Operand::TableSwitch {
            default,
            low,
            high,
            offsets,
        };
        (end - pc, op)
    } else {
        let n = b.i4(start + 4)?;
        let n = usize::try_from(n).map_err(|_| DecodeError::BadSwitch)?;
        let end = start + 8 + 8 * n;
        b.u1(end - 1)?;
        let pairs = (0..n)
            .map(|i| Ok((b.i4(start + 8 + 8 * i)?, b.i4(start + 12 + 8 * i)?)))
            .collect::<Result<_, _>>()?;
        (end - pc, Operand::LookupSwitch { default, pairs })
    };
    Ok(Instruction {
        pc,
        opcode,
        wide: false,
        len,
        operand,
    })
}

/// Decodes a whole code array, in order.
pub fn instructions(code: &[u8]) -> Instructions<'_> {
    Instructions { code, pc: 0 }
}

pub struct Instructions<'a> {
    code: &'a [u8],
    pc: usize,
}

impl Iterator for Instructions<'_> {
    type Item = Result<Instruction, (usize, DecodeError)>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pc >= self.code.len() {
            return None;
        }
        let pc = self.pc;
        match decode(self.code, pc) {
            Ok(i) => {
                self.pc += i.len;
                Some(Ok(i))
            }
            Err(e) => {
                // Stop after the first error: we no longer know where the
                // next instruction starts.
                self.pc = self.code.len();
                Some(Err((pc, e)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_main() {
        // getstatic #7, ldc #13, invokevirtual #15, return
        let code = [0xb2, 0, 7, 0x12, 13, 0xb6, 0, 15, 0xb1];
        let v: Vec<_> = instructions(&code).map(Result::unwrap).collect();
        let names: Vec<_> =
            v.iter().map(|i| mnemonic(i.opcode).unwrap()).collect();
        assert_eq!(names, ["getstatic", "ldc", "invokevirtual", "return"]);
        assert_eq!(v[1].operand, Operand::Cp(13));
        assert_eq!(v[3].pc, 8);
    }

    #[test]
    fn switches_and_wide() {
        // pc 0: nop; pc 1: tableswitch, padded to 4, default 20, 0..1
        let mut code = vec![0x00, 0xaa, 0, 0];
        for x in [20, 0, 1, 16, 18] {
            code.extend_from_slice(&i32::to_be_bytes(x));
        }
        let i = decode(&code, 1).unwrap();
        assert_eq!(i.len, 23);
        let want = Operand::TableSwitch {
            default: 20,
            low: 0,
            high: 1,
            offsets: vec![16, 18],
        };
        assert_eq!(i.operand, want);
        // wide iinc 300, -1000
        let w = decode(&[0xc4, 0x84, 1, 44, 0xfc, 0x18], 0).unwrap();
        assert_eq!(w.operand, Operand::LocalConst(300, -1000));
    }

    #[test]
    fn bad_code_is_an_error() {
        assert_eq!(decode(&[0xb2, 0], 0), Err(DecodeError::Truncated));
        assert_eq!(decode(&[0xcb], 0), Err(DecodeError::UnknownOpcode(0xcb)));
        assert_eq!(
            decode(&[0xc4, 0x60, 0, 0], 0),
            Err(DecodeError::BadWide(0x60))
        );
        // A tableswitch claiming 2^31 cases in a 16-byte array.
        let mut sw = vec![0xaa, 0, 0, 0];
        for x in [0, i32::MIN, i32::MAX] {
            sw.extend_from_slice(&i32::to_be_bytes(x));
        }
        assert_eq!(decode(&sw, 0), Err(DecodeError::Truncated));
    }
}
