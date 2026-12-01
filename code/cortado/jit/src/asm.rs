//! An x86-64 assembler: the instructions the template compiler emits,
//! encoded by hand from the Intel SDM, Vol. 2A, chapter 2.
//!
//! An instruction is, in this order: legacy prefixes (0x66 for a 16-bit
//! operand, and the 0x66/0xF2/0xF3 that SSE2 uses as part of its
//! opcodes), a REX prefix `0100WRXB` when it needs one, the opcode, a
//! ModRM byte `mod reg rm`, a SIB byte `scale index base` for some
//! memory operands, then a displacement and an immediate. REX.W makes
//! the operand 64-bit; R, X and B are the fourth bit of the register
//! numbers in ModRM.reg, SIB.index and ModRM.rm (or SIB.base), which is
//! how r8 to r15 are reached.
//!
//! Every jump to a label is emitted with a 32-bit displacement and
//! patched in `finish`, so a forward jump needs no second pass. (GNU `as`
//! picks the 2-byte form when the target is near; we give up those bytes
//! for simplicity.)

/// A general-purpose register, numbered as the encodings number them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reg {
    Rax = 0,
    Rcx,
    Rdx,
    Rbx,
    Rsp,
    Rbp,
    Rsi,
    Rdi,
    R8,
    R9,
    R10,
    R11,
    R12,
    R13,
    R14,
    R15,
}

impl Reg {
    fn n(self) -> u8 {
        self as u8
    }
}

/// An SSE register, xmm0 to xmm15.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Xmm(pub u8);

/// Operand size: 32-bit (`eax`, `dword`) or 64-bit (`rax`, `qword`).
/// A 32-bit result written to a register clears its upper half (SDM
/// Vol. 1, 3.4.1.1), which the compiler relies on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum W {
    D,
    Q,
}

/// A memory operand: `[base + index * scale + disp]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mem {
    pub base: Reg,
    pub index: Option<(Reg, u8)>,
    pub disp: i32,
}

/// `[base + disp]`.
pub fn mem(base: Reg, disp: i32) -> Mem {
    Mem {
        base,
        index: None,
        disp,
    }
}

/// `[base + index * scale + disp]`, scale 1, 2, 4 or 8.
pub fn mem_index(base: Reg, index: Reg, scale: u8, disp: i32) -> Mem {
    assert!(matches!(scale, 1 | 2 | 4 | 8), "scale {scale}");
    // SIB.index 100 means "no index": rsp cannot be one (r12 can).
    assert!(index != Reg::Rsp, "rsp as an index");
    Mem {
        base,
        index: Some((index, scale)),
        disp,
    }
}

/// Condition codes, the low nibble of jcc, setcc and cmovcc (SDM Vol. 1,
/// appendix B). L/G compare signed, B/A unsigned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cond {
    O = 0,
    No,
    B,
    Ae,
    E,
    Ne,
    Be,
    A,
    S,
    Ns,
    P,
    Np,
    L,
    Ge,
    Le,
    G,
}

impl Cond {
    /// The opposite condition: its encoding differs in the last bit.
    pub fn negate(self) -> Cond {
        const ALL: [Cond; 16] = [
            Cond::O,
            Cond::No,
            Cond::B,
            Cond::Ae,
            Cond::E,
            Cond::Ne,
            Cond::Be,
            Cond::A,
            Cond::S,
            Cond::Ns,
            Cond::P,
            Cond::Np,
            Cond::L,
            Cond::Ge,
            Cond::Le,
            Cond::G,
        ];
        ALL[(self as usize) ^ 1]
    }
}

/// The eight classic ALU operations; the number is both the `/digit` of
/// their immediate forms and bits 3-5 of their register opcodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alu {
    Add = 0,
    Or = 1,
    And = 4,
    Sub = 5,
    Xor = 6,
    Cmp = 7,
}

/// Shifts, by their `/digit` in opcodes C1, D1 and D3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    Shl = 4,
    Shr = 5,
    Sar = 7,
}

/// Scalar SSE arithmetic, by the opcode's last byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sse {
    Add = 0x58,
    Mul = 0x59,
    Sub = 0x5c,
    Div = 0x5e,
    /// `sqrtss/sqrtsd` (chapter 18's Math.sqrt).
    Sqrt = 0x51,
}

/// Single (`ss`, prefix F3) or double (`sd`, prefix F2) precision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fp {
    S,
    D,
}

impl Fp {
    fn prefix(self) -> u8 {
        match self {
            Fp::S => 0xf3,
            Fp::D => 0xf2,
        }
    }
}

/// A place in the code, bound once, jumped to any number of times.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label(usize);

/// The r/m operand of an instruction: a register (by number, general or
/// xmm) or memory.
#[derive(Clone, Copy)]
enum Rm {
    R(u8),
    M(Mem),
}

/// Which operand, if any, is an 8-bit register. spl, bpl, sil and dil
/// need a REX prefix even when no REX bit is set: without one, the
/// numbers 4 to 7 mean ah, ch, dh and bh (SDM Vol. 2A, 2.2.1.2).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Byte {
    No,
    Reg,
    Rm,
}

/// The code being assembled, the labels and the jumps still to patch.
#[derive(Default)]
pub struct Asm {
    code: Vec<u8>,
    labels: Vec<Option<usize>>,
    /// (where a rel32 is, the label it jumps to)
    fixups: Vec<(usize, Label)>,
}

fn fits_i8(v: i64) -> bool {
    i8::try_from(v).is_ok()
}

impl Asm {
    pub fn new() -> Asm {
        Asm::default()
    }

    /// Bytes emitted so far.
    pub fn len(&self) -> usize {
        self.code.len()
    }

    pub fn is_empty(&self) -> bool {
        self.code.is_empty()
    }

    pub fn new_label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }

    /// Binds `l` here. A label is bound once.
    pub fn bind(&mut self, l: Label) {
        assert!(self.labels[l.0].is_none(), "label bound twice");
        self.labels[l.0] = Some(self.code.len());
    }

    pub fn is_bound(&self, l: Label) -> bool {
        self.labels[l.0].is_some()
    }

    /// The code, every jump patched. A label still unbound is a bug in
    /// the compiler that used it.
    pub fn finish(mut self) -> Vec<u8> {
        for &(at, l) in &self.fixups {
            let to = self.labels[l.0].expect("jump to an unbound label");
            // rel32 counts from the end of the instruction, which is
            // where the 4 bytes end.
            let rel = to as i64 - (at as i64 + 4);
            let rel = i32::try_from(rel).expect("jump within 2 GB");
            self.code[at..at + 4].copy_from_slice(&rel.to_le_bytes());
        }
        self.code
    }

    /// Raw bytes (tests, padding).
    pub fn bytes(&mut self, b: &[u8]) {
        self.code.extend_from_slice(b);
    }

    fn b(&mut self, v: u8) {
        self.code.push(v);
    }

    fn d32(&mut self, v: i32) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }

    /// Prefixes, REX, opcode, ModRM (+ SIB + displacement). `reg` is the
    /// register (or `/digit`) in ModRM.reg.
    fn enc(&mut self, pre: &[u8], w: bool, op: &[u8], reg: u8, rm: Rm) {
        self.enc_x(pre, w, op, reg, rm, Byte::No)
    }

    fn enc_x(
        &mut self,
        pre: &[u8],
        w: bool,
        op: &[u8],
        reg: u8,
        rm: Rm,
        byte: Byte,
    ) {
        self.code.extend_from_slice(pre);
        let (x, b) = match rm {
            Rm::R(r) => (0, r >> 3),
            Rm::M(m) => {
                (m.index.map_or(0, |(i, _)| i.n() >> 3), m.base.n() >> 3)
            }
        };
        let rex = 0x40 | (u8::from(w) << 3) | ((reg >> 3) << 2) | (x << 1) | b;
        let byte_rex = match byte {
            Byte::Reg => (4..=7).contains(&reg),
            Byte::Rm => matches!(rm, Rm::R(4..=7)),
            Byte::No => false,
        };
        if rex != 0x40 || byte_rex {
            self.b(rex);
        }
        self.code.extend_from_slice(op);
        match rm {
            Rm::R(r) => self.b(0xc0 | ((reg & 7) << 3) | (r & 7)),
            Rm::M(m) => self.modrm_mem(reg & 7, m),
        }
    }

    /// ModRM for a memory operand, with its SIB and displacement. Two
    /// irregular cases (SDM Vol. 2A, tables 2-2 and 2-3): rm = 100 means
    /// "a SIB byte follows", so a base of rsp or r12 needs a SIB; and mod
    /// = 00 with rm (or SIB.base) = 101 means "no base, disp32" (or
    /// RIP-relative), so a base of rbp or r13 needs an explicit disp8 0.
    fn modrm_mem(&mut self, reg: u8, m: Mem) {
        let base = m.base.n() & 7;
        let disp = i64::from(m.disp);
        let md = if disp == 0 && base != 5 {
            0
        } else if fits_i8(disp) {
            1
        } else {
            2
        };
        match m.index {
            None if base != 4 => self.b((md << 6) | (reg << 3) | base),
            index => {
                self.b((md << 6) | (reg << 3) | 4);
                let (i, s) = index.map_or((4, 1), |(i, s)| (i.n() & 7, s));
                let ss = s.trailing_zeros() as u8;
                self.b((ss << 6) | (i << 3) | base);
            }
        }
        match md {
            1 => self.b(m.disp as i8 as u8),
            2 => self.d32(m.disp),
            _ => {}
        }
    }

    // Moves.

    /// `mov dst, src`.
    pub fn mov_rr(&mut self, w: W, dst: Reg, src: Reg) {
        self.enc(&[], w == W::Q, &[0x89], src.n(), Rm::R(dst.n()));
    }

    /// `mov dst, [m]`.
    pub fn load(&mut self, w: W, dst: Reg, m: Mem) {
        self.enc(&[], w == W::Q, &[0x8b], dst.n(), Rm::M(m));
    }

    /// `mov [m], src`.
    pub fn store(&mut self, w: W, m: Mem, src: Reg) {
        self.enc(&[], w == W::Q, &[0x89], src.n(), Rm::M(m));
    }

    /// `mov byte [m], src8`.
    pub fn store8(&mut self, m: Mem, src: Reg) {
        self.enc_x(&[], false, &[0x88], src.n(), Rm::M(m), Byte::Reg);
    }

    /// `mov word [m], src16`.
    pub fn store16(&mut self, m: Mem, src: Reg) {
        self.enc(&[0x66], false, &[0x89], src.n(), Rm::M(m));
    }

    /// `mov dst, imm`: 5 bytes for a 32-bit register (upper half
    /// cleared), 7 for a 64-bit one if the value is a sign-extended
    /// 32-bit number, else the 10-byte `movabs`.
    pub fn mov_ri(&mut self, w: W, dst: Reg, imm: i64) {
        let r = dst.n();
        match w {
            W::D => {
                let v = u32::try_from(imm)
                    .or_else(|_| i32::try_from(imm).map(|v| v as u32))
                    .expect("a 32-bit immediate");
                if r >= 8 {
                    self.b(0x41);
                }
                self.b(0xb8 + (r & 7));
                self.d32(v as i32);
            }
            W::Q => match i32::try_from(imm) {
                Ok(v) => {
                    self.enc(&[], true, &[0xc7], 0, Rm::R(r));
                    self.d32(v);
                }
                Err(_) => {
                    self.b(0x48 | (r >> 3));
                    self.b(0xb8 + (r & 7));
                    self.code.extend_from_slice(&imm.to_le_bytes());
                }
            },
        }
    }

    /// `mov [m], imm32` (sign-extended to 64 bits for W::Q).
    pub fn store_imm(&mut self, w: W, m: Mem, imm: i32) {
        self.enc(&[], w == W::Q, &[0xc7], 0, Rm::M(m));
        self.d32(imm);
    }

    /// `mov byte [m], imm8`: the card mark.
    pub fn store8_imm(&mut self, m: Mem, imm: u8) {
        self.enc(&[], false, &[0xc6], 0, Rm::M(m));
        self.b(imm);
    }

    /// `movzx dst32, byte [m]`.
    pub fn load_u8(&mut self, dst: Reg, m: Mem) {
        self.enc(&[], false, &[0x0f, 0xb6], dst.n(), Rm::M(m));
    }

    /// `movsx dst32, byte [m]`.
    pub fn load_i8(&mut self, dst: Reg, m: Mem) {
        self.enc(&[], false, &[0x0f, 0xbe], dst.n(), Rm::M(m));
    }

    /// `movzx dst32, word [m]`.
    pub fn load_u16(&mut self, dst: Reg, m: Mem) {
        self.enc(&[], false, &[0x0f, 0xb7], dst.n(), Rm::M(m));
    }

    /// `movsx dst32, word [m]`.
    pub fn load_i16(&mut self, dst: Reg, m: Mem) {
        self.enc(&[], false, &[0x0f, 0xbf], dst.n(), Rm::M(m));
    }

    /// `movsx dst32, src8` (i2b).
    pub fn sx8(&mut self, dst: Reg, src: Reg) {
        let (d, s) = (dst.n(), src.n());
        self.enc_x(&[], false, &[0x0f, 0xbe], d, Rm::R(s), Byte::Rm);
    }

    /// `movsx dst32, src16` (i2s).
    pub fn sx16(&mut self, dst: Reg, src: Reg) {
        self.enc(&[], false, &[0x0f, 0xbf], dst.n(), Rm::R(src.n()));
    }

    /// `movzx dst32, src16` (i2c).
    pub fn zx16(&mut self, dst: Reg, src: Reg) {
        self.enc(&[], false, &[0x0f, 0xb7], dst.n(), Rm::R(src.n()));
    }

    /// `movzx dst32, src8` (after setcc).
    pub fn zx8(&mut self, dst: Reg, src: Reg) {
        let (d, s) = (dst.n(), src.n());
        self.enc_x(&[], false, &[0x0f, 0xb6], d, Rm::R(s), Byte::Rm);
    }

    /// `movsxd dst64, src32` (i2l).
    pub fn sx32(&mut self, dst: Reg, src: Reg) {
        self.enc(&[], true, &[0x63], dst.n(), Rm::R(src.n()));
    }

    /// `lea dst, [m]`.
    pub fn lea(&mut self, dst: Reg, m: Mem) {
        self.enc(&[], true, &[0x8d], dst.n(), Rm::M(m));
    }

    // Arithmetic.

    /// `op dst, src`: add, or, and, sub, xor or cmp.
    pub fn alu_rr(&mut self, op: Alu, w: W, dst: Reg, src: Reg) {
        let opc = (op as u8) << 3 | 1;
        self.enc(&[], w == W::Q, &[opc], src.n(), Rm::R(dst.n()));
    }

    /// `op dst, [m]`.
    pub fn alu_rm(&mut self, op: Alu, w: W, dst: Reg, m: Mem) {
        let opc = (op as u8) << 3 | 3;
        self.enc(&[], w == W::Q, &[opc], dst.n(), Rm::M(m));
    }

    /// `op dst, imm`: an 8-bit immediate when it fits (opcode 83), else
    /// 32 bits; with eax or rax as the destination, the short form
    /// without ModRM (opcode 05, 0D... = op*8+5), as GNU `as` does.
    pub fn alu_ri(&mut self, op: Alu, w: W, dst: Reg, imm: i32) {
        if fits_i8(i64::from(imm)) {
            self.enc(&[], w == W::Q, &[0x83], op as u8, Rm::R(dst.n()));
            self.b(imm as i8 as u8);
        } else if dst == Reg::Rax {
            if w == W::Q {
                self.b(0x48);
            }
            self.b((op as u8) << 3 | 5);
            self.d32(imm);
        } else {
            self.enc(&[], w == W::Q, &[0x81], op as u8, Rm::R(dst.n()));
            self.d32(imm);
        }
    }

    /// `op [m], imm`.
    pub fn alu_mi(&mut self, op: Alu, w: W, m: Mem, imm: i32) {
        if fits_i8(i64::from(imm)) {
            self.enc(&[], w == W::Q, &[0x83], op as u8, Rm::M(m));
            self.b(imm as i8 as u8);
        } else {
            self.enc(&[], w == W::Q, &[0x81], op as u8, Rm::M(m));
            self.d32(imm);
        }
    }

    /// `cmp byte [m], imm8`: the safepoint poll.
    pub fn cmp8_mi(&mut self, m: Mem, imm: u8) {
        self.enc(&[], false, &[0x80], Alu::Cmp as u8, Rm::M(m));
        self.b(imm);
    }

    /// `lock add dword [rsp - 64], 0`: adds nothing, but an instruction
    /// with a lock prefix is not reordered with earlier stores or later
    /// loads, so the store buffer drains first: the StoreLoad barrier
    /// (SDM Vol. 3A, "Memory Ordering in P6 and More Recent Processor
    /// Families"). HotSpot's Assembler::membar emits the same, a
    /// cache line below rsp, away from the stack slots in use.
    pub fn fence(&mut self) {
        self.b(0xf0);
        self.alu_mi(Alu::Add, W::D, mem(Reg::Rsp, -64), 0);
    }

    /// `test a, b`.
    pub fn test_rr(&mut self, w: W, a: Reg, b: Reg) {
        self.enc(&[], w == W::Q, &[0x85], b.n(), Rm::R(a.n()));
    }

    /// `imul dst, src`.
    pub fn imul_rr(&mut self, w: W, dst: Reg, src: Reg) {
        self.enc(&[], w == W::Q, &[0x0f, 0xaf], dst.n(), Rm::R(src.n()));
    }

    /// `imul dst, [m]`.
    pub fn imul_rm(&mut self, w: W, dst: Reg, m: Mem) {
        self.enc(&[], w == W::Q, &[0x0f, 0xaf], dst.n(), Rm::M(m));
    }

    /// `neg r`.
    pub fn neg(&mut self, w: W, r: Reg) {
        self.enc(&[], w == W::Q, &[0xf7], 3, Rm::R(r.n()));
    }

    /// `not r`.
    pub fn not(&mut self, w: W, r: Reg) {
        self.enc(&[], w == W::Q, &[0xf7], 2, Rm::R(r.n()));
    }

    /// `cdq` (W::D) or `cqo` (W::Q): sign-extend eax into edx (rax into
    /// rdx) before idiv.
    pub fn cdq(&mut self, w: W) {
        if w == W::Q {
            self.b(0x48);
        }
        self.b(0x99);
    }

    /// `idiv r`: edx:eax / r, quotient in eax, remainder in edx.
    pub fn idiv(&mut self, w: W, r: Reg) {
        self.enc(&[], w == W::Q, &[0xf7], 7, Rm::R(r.n()));
    }

    /// `shl/shr/sar r, cl`. The CPU masks the count to 5 bits (6 for a
    /// 64-bit operand), as Java's shifts do (JVMS 6.5 ishl, lshl).
    pub fn shift_cl(&mut self, op: Shift, w: W, r: Reg) {
        self.enc(&[], w == W::Q, &[0xd3], op as u8, Rm::R(r.n()));
    }

    /// `shl/shr/sar r, imm`: by 1 has its own opcode, D1.
    pub fn shift_ri(&mut self, op: Shift, w: W, r: Reg, imm: u8) {
        if imm == 1 {
            self.enc(&[], w == W::Q, &[0xd1], op as u8, Rm::R(r.n()));
        } else {
            self.enc(&[], w == W::Q, &[0xc1], op as u8, Rm::R(r.n()));
            self.b(imm);
        }
    }

    /// `setcc r8`.
    pub fn setcc(&mut self, c: Cond, r: Reg) {
        let op = [0x0f, 0x90 | c as u8];
        self.enc_x(&[], false, &op, 0, Rm::R(r.n()), Byte::Rm);
    }

    /// `cmovcc dst, src`.
    pub fn cmov(&mut self, c: Cond, w: W, dst: Reg, src: Reg) {
        let op = [0x0f, 0x40 | c as u8];
        self.enc(&[], w == W::Q, &op, dst.n(), Rm::R(src.n()));
    }

    // Control flow.

    /// `jmp l` (rel32).
    pub fn jmp(&mut self, l: Label) {
        self.b(0xe9);
        self.fixups.push((self.code.len(), l));
        self.d32(0);
    }

    /// `jcc l` (rel32).
    pub fn jcc(&mut self, c: Cond, l: Label) {
        self.b(0x0f);
        self.b(0x80 | c as u8);
        self.fixups.push((self.code.len(), l));
        self.d32(0);
    }

    /// `call r`. A helper in the Rust binary is too far from the code
    /// cache for a rel32, so calls go through a register.
    pub fn call_r(&mut self, r: Reg) {
        self.enc(&[], false, &[0xff], 2, Rm::R(r.n()));
    }

    pub fn ret(&mut self) {
        self.b(0xc3);
    }

    pub fn push(&mut self, r: Reg) {
        if r.n() >= 8 {
            self.b(0x41);
        }
        self.b(0x50 + (r.n() & 7));
    }

    pub fn pop(&mut self, r: Reg) {
        if r.n() >= 8 {
            self.b(0x41);
        }
        self.b(0x58 + (r.n() & 7));
    }

    // SSE2: float and double.

    /// `movss/movsd x, [m]`.
    pub fn fload(&mut self, p: Fp, x: Xmm, m: Mem) {
        self.enc(&[p.prefix()], false, &[0x0f, 0x10], x.0, Rm::M(m));
    }

    /// `movss/movsd [m], x`.
    pub fn fstore(&mut self, p: Fp, m: Mem, x: Xmm) {
        self.enc(&[p.prefix()], false, &[0x0f, 0x11], x.0, Rm::M(m));
    }

    /// `addss/subss/mulss/divss` (or `sd`) `x, [m]`.
    pub fn farith_m(&mut self, op: Sse, p: Fp, x: Xmm, m: Mem) {
        let opc = [0x0f, op as u8];
        self.enc(&[p.prefix()], false, &opc, x.0, Rm::M(m));
    }

    /// The same, `x, y`.
    pub fn farith(&mut self, op: Sse, p: Fp, x: Xmm, y: Xmm) {
        let opc = [0x0f, op as u8];
        self.enc(&[p.prefix()], false, &opc, x.0, Rm::R(y.0));
    }

    /// `ucomiss/ucomisd x, y`: ZF, PF and CF all set when unordered
    /// (a NaN), CF for below, ZF for equal (SDM Vol. 2B UCOMISD).
    pub fn ucomi(&mut self, p: Fp, x: Xmm, y: Xmm) {
        let pre: &[u8] = if p == Fp::D { &[0x66] } else { &[] };
        self.enc(pre, false, &[0x0f, 0x2e], x.0, Rm::R(y.0));
    }

    /// `cvtsi2ss/cvtsi2sd x, r` (from a 32- or 64-bit integer).
    pub fn cvt_i2f(&mut self, p: Fp, x: Xmm, w: W, r: Reg) {
        let pre = [p.prefix()];
        self.enc(&pre, w == W::Q, &[0x0f, 0x2a], x.0, Rm::R(r.n()));
    }

    /// `cvttss2si/cvttsd2si r, x`: truncating. NaN and out-of-range give
    /// the "integer indefinite" 0x80000000 (0x8000000000000000), not
    /// Java's answer (SDM Vol. 2A CVTTSD2SI).
    pub fn cvt_f2i(&mut self, p: Fp, w: W, r: Reg, x: Xmm) {
        let pre = [p.prefix()];
        self.enc(&pre, w == W::Q, &[0x0f, 0x2c], r.n(), Rm::R(x.0));
    }

    /// `cvtss2sd x, y` (p = S, from single) or `cvtsd2ss` (p = D).
    pub fn cvt_ff(&mut self, from: Fp, x: Xmm, y: Xmm) {
        let pre = [from.prefix()];
        self.enc(&pre, false, &[0x0f, 0x5a], x.0, Rm::R(y.0));
    }

    /// `movaps x, y`: a register copy, all 128 bits (chapter 17).
    pub fn movaps(&mut self, x: Xmm, y: Xmm) {
        self.enc(&[], false, &[0x0f, 0x28], x.0, Rm::R(y.0));
    }

    /// `xorps x, y`: x = 0 when y is x (chapter 17).
    pub fn xorps(&mut self, x: Xmm, y: Xmm) {
        self.enc(&[], false, &[0x0f, 0x57], x.0, Rm::R(y.0));
    }

    /// `movd/movq x, r`.
    pub fn mov_xr(&mut self, w: W, x: Xmm, r: Reg) {
        self.enc(&[0x66], w == W::Q, &[0x0f, 0x6e], x.0, Rm::R(r.n()));
    }

    /// `movd/movq r, x`.
    pub fn mov_rx(&mut self, w: W, r: Reg, x: Xmm) {
        self.enc(&[0x66], w == W::Q, &[0x0f, 0x7e], x.0, Rm::R(r.n()));
    }
}
