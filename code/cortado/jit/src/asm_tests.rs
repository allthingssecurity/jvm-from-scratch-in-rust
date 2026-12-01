//! Every encoding the assembler makes, next to the bytes GNU `as` makes
//! for the same instruction. The bytes in brackets come from `as`, not
//! from us: code/ch16-template-jit/asm-expect.py assembles each quoted
//! line on a lab VM (`as --64`, Intel syntax) and writes them here, so
//! `cargo test` needs no assembler. A `jump` case is checked at its
//! offset in the code, the rest must match the whole code.
use crate::asm::Reg::*;
use crate::asm::W::{D, Q};
use crate::asm::*;

const X0: Xmm = Xmm(0);
const X1: Xmm = Xmm(1);
const X2: Xmm = Xmm(2);
const X3: Xmm = Xmm(3);
const X8: Xmm = Xmm(8);
const X9: Xmm = Xmm(9);
const X10: Xmm = Xmm(10);
const X12: Xmm = Xmm(12);
const X15: Xmm = Xmm(15);

struct Case {
    text: &'static str,
    /// Where the instruction under test starts; None: the whole code is
    /// the instruction.
    at: Option<usize>,
    emit: fn(&mut Asm),
    want: &'static [u8],
}

macro_rules! cases {
    ($($text:literal $(@ $at:literal)? => $emit:expr, [$($b:expr),*];)*)
    => {
        &[$(Case {
            text: $text,
            at: cases!(@at $($at)?),
            emit: $emit,
            want: &[$($b),*],
        }),*]
    };
    (@at) => { None };
    (@at $at:literal) => { Some($at) };
}

#[rustfmt::skip]
const CASES: &[Case] = cases! {
    // Moves between registers; REX.W, REX.R, REX.B.
    "mov rax, rbx" => |a| a.mov_rr(Q, Rax, Rbx),
        [0x48, 0x89, 0xd8];
    "mov eax, ebx" => |a| a.mov_rr(D, Rax, Rbx),
        [0x89, 0xd8];
    "mov r8, rdi" => |a| a.mov_rr(Q, R8, Rdi),
        [0x49, 0x89, 0xf8];
    "mov r15d, r12d" => |a| a.mov_rr(D, R15, R12),
        [0x45, 0x89, 0xe7];
    // Memory operands: disp0, disp8, disp32, negative.
    "mov rax, qword ptr [rbx]" => |a| a.load(Q, Rax, mem(Rbx, 0)),
        [0x48, 0x8b, 0x03];
    "mov rax, qword ptr [rbx + 8]" => |a| a.load(Q, Rax, mem(Rbx, 8)),
        [0x48, 0x8b, 0x43, 0x08];
    "mov rax, qword ptr [rbx + 0x1000]" =>
        |a| a.load(Q, Rax, mem(Rbx, 0x1000)),
        [0x48, 0x8b, 0x83, 0x00, 0x10, 0x00, 0x00];
    "mov rax, qword ptr [rbx - 8]" => |a| a.load(Q, Rax, mem(Rbx, -8)),
        [0x48, 0x8b, 0x43, 0xf8];
    "mov rcx, qword ptr [rbx + 128]" => |a| a.load(Q, Rcx, mem(Rbx, 128)),
        [0x48, 0x8b, 0x8b, 0x80, 0x00, 0x00, 0x00];
    // rsp and r12 as a base need a SIB byte; rbp and r13 a disp8 of 0.
    "mov eax, dword ptr [rsp]" => |a| a.load(D, Rax, mem(Rsp, 0)),
        [0x8b, 0x04, 0x24];
    "mov eax, dword ptr [rsp + 16]" => |a| a.load(D, Rax, mem(Rsp, 16)),
        [0x8b, 0x44, 0x24, 0x10];
    "mov eax, dword ptr [r12]" => |a| a.load(D, Rax, mem(R12, 0)),
        [0x41, 0x8b, 0x04, 0x24];
    "mov eax, dword ptr [rbp]" => |a| a.load(D, Rax, mem(Rbp, 0)),
        [0x8b, 0x45, 0x00];
    "mov eax, dword ptr [r13]" => |a| a.load(D, Rax, mem(R13, 0)),
        [0x41, 0x8b, 0x45, 0x00];
    "mov r9, qword ptr [r13 + 0x80]" => |a| a.load(Q, R9, mem(R13, 0x80)),
        [0x4d, 0x8b, 0x8d, 0x80, 0x00, 0x00, 0x00];
    "mov qword ptr [rbx + 24], rax" => |a| a.store(Q, mem(Rbx, 24), Rax),
        [0x48, 0x89, 0x43, 0x18];
    "mov qword ptr [r12 + 16], r11" => |a| a.store(Q, mem(R12, 16), R11),
        [0x4d, 0x89, 0x5c, 0x24, 0x10];
    "mov dword ptr [rbx + 8], ecx" => |a| a.store(D, mem(Rbx, 8), Rcx),
        [0x89, 0x4b, 0x08];
    // Index registers: SIB.scale and REX.X.
    "mov ecx, dword ptr [r13 + rax*1 + 12]" =>
        |a| a.load(D, Rcx, mem_index(R13, Rax, 1, 12)),
        [0x41, 0x8b, 0x4c, 0x05, 0x0c];
    "mov ecx, dword ptr [r13 + rax*4 + 12]" =>
        |a| a.load(D, Rcx, mem_index(R13, Rax, 4, 12)),
        [0x41, 0x8b, 0x4c, 0x85, 0x0c];
    "mov rdx, qword ptr [rbx + r12*8]" =>
        |a| a.load(Q, Rdx, mem_index(Rbx, R12, 8, 0)),
        [0x4a, 0x8b, 0x14, 0xe3];
    "mov eax, dword ptr [rbp + r13*2 + 0x100]" =>
        |a| a.load(D, Rax, mem_index(Rbp, R13, 2, 0x100)),
        [0x42, 0x8b, 0x84, 0x6d, 0x00, 0x01, 0x00, 0x00];
    "mov eax, dword ptr [r13 + rbx]" =>
        |a| a.load(D, Rax, mem_index(R13, Rbx, 1, 0)),
        [0x41, 0x8b, 0x44, 0x1d, 0x00];
    // 8- and 16-bit stores; sil needs a REX of its own.
    "mov byte ptr [rax + rcx], dl" =>
        |a| a.store8(mem_index(Rax, Rcx, 1, 0), Rdx),
        [0x88, 0x14, 0x08];
    "mov byte ptr [rax + rcx], sil" =>
        |a| a.store8(mem_index(Rax, Rcx, 1, 0), Rsi),
        [0x40, 0x88, 0x34, 0x08];
    // Chapter 16's threads and collector: the card mark, the safepoint
    // poll and the fence after a volatile store.
    "mov byte ptr [r11 + rax], 0" =>
        |a| a.store8_imm(mem_index(R11, Rax, 1, 0), 0),
        [0x41, 0xc6, 0x04, 0x03, 0x00];
    "cmp byte ptr [r14], 0" => |a| a.cmp8_mi(mem(R14, 0), 0),
        [0x41, 0x80, 0x3e, 0x00];
    "lock add dword ptr [rsp - 64], 0" => |a| a.fence(),
        [0xf0, 0x83, 0x44, 0x24, 0xc0, 0x00];
    "mov word ptr [rax + rcx*2 + 12], dx" =>
        |a| a.store16(mem_index(Rax, Rcx, 2, 12), Rdx),
        [0x66, 0x89, 0x54, 0x48, 0x0c];
    "mov word ptr [r8], r9w" => |a| a.store16(mem(R8, 0), R9),
        [0x66, 0x45, 0x89, 0x08];
    // Immediates.
    "mov eax, 42" => |a| a.mov_ri(D, Rax, 42),
        [0xb8, 0x2a, 0x00, 0x00, 0x00];
    "mov eax, -1" => |a| a.mov_ri(D, Rax, -1),
        [0xb8, 0xff, 0xff, 0xff, 0xff];
    "mov r10d, 7" => |a| a.mov_ri(D, R10, 7),
        [0x41, 0xba, 0x07, 0x00, 0x00, 0x00];
    "mov rax, -1" => |a| a.mov_ri(Q, Rax, -1),
        [0x48, 0xc7, 0xc0, 0xff, 0xff, 0xff, 0xff];
    "mov rax, 0x123456789a" => |a| a.mov_ri(Q, Rax, 0x12_3456_789a),
        [0x48, 0xb8, 0x9a, 0x78, 0x56, 0x34, 0x12, 0x00, 0x00, 0x00];
    "mov r11, 0x7fff00001111" => |a| a.mov_ri(Q, R11, 0x7fff_0000_1111),
        [0x49, 0xbb, 0x11, 0x11, 0x00, 0x00, 0xff, 0x7f, 0x00, 0x00];
    "mov qword ptr [rbx + 8], 5" => |a| a.store_imm(Q, mem(Rbx, 8), 5),
        [0x48, 0xc7, 0x43, 0x08, 0x05, 0x00, 0x00, 0x00];
    "mov dword ptr [rbx + 8], -2" => |a| a.store_imm(D, mem(Rbx, 8), -2),
        [0xc7, 0x43, 0x08, 0xfe, 0xff, 0xff, 0xff];
    // Widening loads and register-to-register extensions.
    "movzx eax, byte ptr [rcx + 12]" => |a| a.load_u8(Rax, mem(Rcx, 12)),
        [0x0f, 0xb6, 0x41, 0x0c];
    "movsx eax, byte ptr [rcx + rdx + 12]" =>
        |a| a.load_i8(Rax, mem_index(Rcx, Rdx, 1, 12)),
        [0x0f, 0xbe, 0x44, 0x11, 0x0c];
    "movzx eax, word ptr [rcx + rdx*2 + 12]" =>
        |a| a.load_u16(Rax, mem_index(Rcx, Rdx, 2, 12)),
        [0x0f, 0xb7, 0x44, 0x51, 0x0c];
    "movsx ecx, word ptr [r13 + 6]" => |a| a.load_i16(Rcx, mem(R13, 6)),
        [0x41, 0x0f, 0xbf, 0x4d, 0x06];
    "movsx eax, al" => |a| a.sx8(Rax, Rax),
        [0x0f, 0xbe, 0xc0];
    "movsx eax, sil" => |a| a.sx8(Rax, Rsi),
        [0x40, 0x0f, 0xbe, 0xc6];
    "movsx esi, al" => |a| a.sx8(Rsi, Rax),
        [0x0f, 0xbe, 0xf0];
    "movsx eax, ax" => |a| a.sx16(Rax, Rax),
        [0x0f, 0xbf, 0xc0];
    "movzx eax, ax" => |a| a.zx16(Rax, Rax),
        [0x0f, 0xb7, 0xc0];
    "movzx eax, cl" => |a| a.zx8(Rax, Rcx),
        [0x0f, 0xb6, 0xc1];
    "movsxd rax, eax" => |a| a.sx32(Rax, Rax),
        [0x48, 0x63, 0xc0];
    "movsxd r8, r9d" => |a| a.sx32(R8, R9),
        [0x4d, 0x63, 0xc1];
    "lea rax, [rbx + 64]" => |a| a.lea(Rax, mem(Rbx, 64)),
        [0x48, 0x8d, 0x43, 0x40];
    "lea rsi, [rbx + rcx*8 + 8]" =>
        |a| a.lea(Rsi, mem_index(Rbx, Rcx, 8, 8)),
        [0x48, 0x8d, 0x74, 0xcb, 0x08];
    // ALU, register and memory forms.
    "add eax, ecx" => |a| a.alu_rr(Alu::Add, D, Rax, Rcx),
        [0x01, 0xc8];
    "add rax, rcx" => |a| a.alu_rr(Alu::Add, Q, Rax, Rcx),
        [0x48, 0x01, 0xc8];
    "sub r8, r9" => |a| a.alu_rr(Alu::Sub, Q, R8, R9),
        [0x4d, 0x29, 0xc8];
    "and eax, edx" => |a| a.alu_rr(Alu::And, D, Rax, Rdx),
        [0x21, 0xd0];
    "or rcx, rax" => |a| a.alu_rr(Alu::Or, Q, Rcx, Rax),
        [0x48, 0x09, 0xc1];
    "xor eax, eax" => |a| a.alu_rr(Alu::Xor, D, Rax, Rax),
        [0x31, 0xc0];
    "cmp eax, dword ptr [rbx + 8]" =>
        |a| a.alu_rm(Alu::Cmp, D, Rax, mem(Rbx, 8)),
        [0x3b, 0x43, 0x08];
    "add rax, qword ptr [rbx + 16]" =>
        |a| a.alu_rm(Alu::Add, Q, Rax, mem(Rbx, 16)),
        [0x48, 0x03, 0x43, 0x10];
    "sub eax, dword ptr [rbx + 8]" =>
        |a| a.alu_rm(Alu::Sub, D, Rax, mem(Rbx, 8)),
        [0x2b, 0x43, 0x08];
    "xor rdx, qword ptr [r12 + 8]" =>
        |a| a.alu_rm(Alu::Xor, Q, Rdx, mem(R12, 8)),
        [0x49, 0x33, 0x54, 0x24, 0x08];
    // Immediates: imm8 when it fits, the short eax/rax form otherwise.
    "add eax, 1" => |a| a.alu_ri(Alu::Add, D, Rax, 1),
        [0x83, 0xc0, 0x01];
    "add eax, 1000" => |a| a.alu_ri(Alu::Add, D, Rax, 1000),
        [0x05, 0xe8, 0x03, 0x00, 0x00];
    "add rax, 1000" => |a| a.alu_ri(Alu::Add, Q, Rax, 1000),
        [0x48, 0x05, 0xe8, 0x03, 0x00, 0x00];
    "sub ecx, 1000" => |a| a.alu_ri(Alu::Sub, D, Rcx, 1000),
        [0x81, 0xe9, 0xe8, 0x03, 0x00, 0x00];
    "cmp ecx, -1" => |a| a.alu_ri(Alu::Cmp, D, Rcx, -1),
        [0x83, 0xf9, 0xff];
    "and r9, -16" => |a| a.alu_ri(Alu::And, Q, R9, -16),
        [0x49, 0x83, 0xe1, 0xf0];
    "cmp eax, 0x80000000" => |a| a.alu_ri(Alu::Cmp, D, Rax, i32::MIN),
        [0x3d, 0x00, 0x00, 0x00, 0x80];
    "cmp dword ptr [rbx + 8], 0" =>
        |a| a.alu_mi(Alu::Cmp, D, mem(Rbx, 8), 0),
        [0x83, 0x7b, 0x08, 0x00];
    "add qword ptr [rbx + 8], 1000" =>
        |a| a.alu_mi(Alu::Add, Q, mem(Rbx, 8), 1000),
        [0x48, 0x81, 0x43, 0x08, 0xe8, 0x03, 0x00, 0x00];
    "test eax, eax" => |a| a.test_rr(D, Rax, Rax),
        [0x85, 0xc0];
    "test rcx, rdx" => |a| a.test_rr(Q, Rcx, Rdx),
        [0x48, 0x85, 0xd1];
    "imul eax, ecx" => |a| a.imul_rr(D, Rax, Rcx),
        [0x0f, 0xaf, 0xc1];
    "imul rax, qword ptr [rbx + 8]" => |a| a.imul_rm(Q, Rax, mem(Rbx, 8)),
        [0x48, 0x0f, 0xaf, 0x43, 0x08];
    "imul r9d, r10d" => |a| a.imul_rr(D, R9, R10),
        [0x45, 0x0f, 0xaf, 0xca];
    "neg eax" => |a| a.neg(D, Rax),
        [0xf7, 0xd8];
    "neg rax" => |a| a.neg(Q, Rax),
        [0x48, 0xf7, 0xd8];
    "not ecx" => |a| a.not(D, Rcx),
        [0xf7, 0xd1];
    "not r8" => |a| a.not(Q, R8),
        [0x49, 0xf7, 0xd0];
    "cdq" => |a| a.cdq(D),
        [0x99];
    "cqo" => |a| a.cdq(Q),
        [0x48, 0x99];
    "idiv ecx" => |a| a.idiv(D, Rcx),
        [0xf7, 0xf9];
    "idiv rcx" => |a| a.idiv(Q, Rcx),
        [0x48, 0xf7, 0xf9];
    "idiv r11" => |a| a.idiv(Q, R11),
        [0x49, 0xf7, 0xfb];
    // Shifts.
    "shl eax, cl" => |a| a.shift_cl(Shift::Shl, D, Rax),
        [0xd3, 0xe0];
    "sar rax, cl" => |a| a.shift_cl(Shift::Sar, Q, Rax),
        [0x48, 0xd3, 0xf8];
    "shr r9d, cl" => |a| a.shift_cl(Shift::Shr, D, R9),
        [0x41, 0xd3, 0xe9];
    "shl eax, 1" => |a| a.shift_ri(Shift::Shl, D, Rax, 1),
        [0xd1, 0xe0];
    "sar rdx, 63" => |a| a.shift_ri(Shift::Sar, Q, Rdx, 63),
        [0x48, 0xc1, 0xfa, 0x3f];
    "shr eax, 5" => |a| a.shift_ri(Shift::Shr, D, Rax, 5),
        [0xc1, 0xe8, 0x05];
    // Flags to registers.
    "sete al" => |a| a.setcc(Cond::E, Rax),
        [0x0f, 0x94, 0xc0];
    "setl cl" => |a| a.setcc(Cond::L, Rcx),
        [0x0f, 0x9c, 0xc1];
    "setg sil" => |a| a.setcc(Cond::G, Rsi),
        [0x40, 0x0f, 0x9f, 0xc6];
    "setb r9b" => |a| a.setcc(Cond::B, R9),
        [0x41, 0x0f, 0x92, 0xc1];
    "cmovl eax, ecx" => |a| a.cmov(Cond::L, D, Rax, Rcx),
        [0x0f, 0x4c, 0xc1];
    "cmovg rax, rdx" => |a| a.cmov(Cond::G, Q, Rax, Rdx),
        [0x48, 0x0f, 0x4f, 0xc2];
    // Calls, returns, the stack.
    "call rax" => |a| a.call_r(Rax),
        [0xff, 0xd0];
    "call r11" => |a| a.call_r(R11),
        [0x41, 0xff, 0xd3];
    "ret" => |a| a.ret(),
        [0xc3];
    "push rbx" => |a| a.push(Rbx),
        [0x53];
    "push r12" => |a| a.push(R12),
        [0x41, 0x54];
    "pop r13" => |a| a.pop(R13),
        [0x41, 0x5d];
    "pop rbp" => |a| a.pop(Rbp),
        [0x5d];
    // Jumps: rel32 both ways, patched by finish.
    "jmp .+0x200" @ 0 => |a| {
        let l = a.new_label();
        a.jmp(l);
        a.bytes(&[0x90; 0x200 - 5]);
        a.bind(l);
    },
        [0xe9, 0xfb, 0x01, 0x00, 0x00];
    "jmp .-0x200" @ 0x200 => |a| {
        let l = a.new_label();
        a.bind(l);
        a.bytes(&[0x90; 0x200]);
        a.jmp(l);
    },
        [0xe9, 0xfb, 0xfd, 0xff, 0xff];
    "jl .+0x200" @ 0 => |a| {
        let l = a.new_label();
        a.jcc(Cond::L, l);
        a.bytes(&[0x90; 0x200 - 6]);
        a.bind(l);
    },
        [0x0f, 0x8c, 0xfa, 0x01, 0x00, 0x00];
    "jae .-0x200" @ 0x200 => |a| {
        let l = a.new_label();
        a.bind(l);
        a.bytes(&[0x90; 0x200]);
        a.jcc(Cond::Ae, l);
    },
        [0x0f, 0x83, 0xfa, 0xfd, 0xff, 0xff];
    "jp .+0x200" @ 0 => |a| {
        let l = a.new_label();
        a.jcc(Cond::P, l);
        a.bytes(&[0x90; 0x200 - 6]);
        a.bind(l);
    },
        [0x0f, 0x8a, 0xfa, 0x01, 0x00, 0x00];
    // SSE2.
    "movss xmm0, dword ptr [rbx + 8]" =>
        |a| a.fload(Fp::S, X0, mem(Rbx, 8)),
        [0xf3, 0x0f, 0x10, 0x43, 0x08];
    "movsd xmm1, qword ptr [rbx + 16]" =>
        |a| a.fload(Fp::D, X1, mem(Rbx, 16)),
        [0xf2, 0x0f, 0x10, 0x4b, 0x10];
    "movsd xmm9, qword ptr [r12 + 8]" =>
        |a| a.fload(Fp::D, X9, mem(R12, 8)),
        [0xf2, 0x45, 0x0f, 0x10, 0x4c, 0x24, 0x08];
    "movss dword ptr [rbx + 8], xmm0" =>
        |a| a.fstore(Fp::S, mem(Rbx, 8), X0),
        [0xf3, 0x0f, 0x11, 0x43, 0x08];
    "movsd qword ptr [rbx + 24], xmm15" =>
        |a| a.fstore(Fp::D, mem(Rbx, 24), X15),
        [0xf2, 0x44, 0x0f, 0x11, 0x7b, 0x18];
    "addss xmm0, dword ptr [rbx + 8]" =>
        |a| a.farith_m(Sse::Add, Fp::S, X0, mem(Rbx, 8)),
        [0xf3, 0x0f, 0x58, 0x43, 0x08];
    "addsd xmm0, qword ptr [rbx + 8]" =>
        |a| a.farith_m(Sse::Add, Fp::D, X0, mem(Rbx, 8)),
        [0xf2, 0x0f, 0x58, 0x43, 0x08];
    "subsd xmm2, xmm3" => |a| a.farith(Sse::Sub, Fp::D, X2, X3),
        [0xf2, 0x0f, 0x5c, 0xd3];
    "mulss xmm0, xmm1" => |a| a.farith(Sse::Mul, Fp::S, X0, X1),
        [0xf3, 0x0f, 0x59, 0xc1];
    "divsd xmm8, xmm1" => |a| a.farith(Sse::Div, Fp::D, X8, X1),
        [0xf2, 0x44, 0x0f, 0x5e, 0xc1];
    "ucomiss xmm0, xmm1" => |a| a.ucomi(Fp::S, X0, X1),
        [0x0f, 0x2e, 0xc1];
    "ucomisd xmm0, xmm1" => |a| a.ucomi(Fp::D, X0, X1),
        [0x66, 0x0f, 0x2e, 0xc1];
    "ucomisd xmm10, xmm2" => |a| a.ucomi(Fp::D, X10, X2),
        [0x66, 0x44, 0x0f, 0x2e, 0xd2];
    "cvtsi2ss xmm0, eax" => |a| a.cvt_i2f(Fp::S, X0, D, Rax),
        [0xf3, 0x0f, 0x2a, 0xc0];
    "cvtsi2sd xmm0, rax" => |a| a.cvt_i2f(Fp::D, X0, Q, Rax),
        [0xf2, 0x48, 0x0f, 0x2a, 0xc0];
    "cvtsi2sd xmm1, ecx" => |a| a.cvt_i2f(Fp::D, X1, D, Rcx),
        [0xf2, 0x0f, 0x2a, 0xc9];
    "cvttss2si eax, xmm0" => |a| a.cvt_f2i(Fp::S, D, Rax, X0),
        [0xf3, 0x0f, 0x2c, 0xc0];
    "cvttsd2si rax, xmm1" => |a| a.cvt_f2i(Fp::D, Q, Rax, X1),
        [0xf2, 0x48, 0x0f, 0x2c, 0xc1];
    "cvttsd2si r8d, xmm9" => |a| a.cvt_f2i(Fp::D, D, R8, X9),
        [0xf2, 0x45, 0x0f, 0x2c, 0xc1];
    "cvtss2sd xmm0, xmm0" => |a| a.cvt_ff(Fp::S, X0, X0),
        [0xf3, 0x0f, 0x5a, 0xc0];
    "cvtsd2ss xmm1, xmm2" => |a| a.cvt_ff(Fp::D, X1, X2),
        [0xf2, 0x0f, 0x5a, 0xca];
    "movd xmm0, eax" => |a| a.mov_xr(D, X0, Rax),
        [0x66, 0x0f, 0x6e, 0xc0];
    "movq xmm0, rax" => |a| a.mov_xr(Q, X0, Rax),
        [0x66, 0x48, 0x0f, 0x6e, 0xc0];
    "movd eax, xmm0" => |a| a.mov_rx(D, Rax, X0),
        [0x66, 0x0f, 0x7e, 0xc0];
    "movq rcx, xmm1" => |a| a.mov_rx(Q, Rcx, X1),
        [0x66, 0x48, 0x0f, 0x7e, 0xc9];
    "movq r8, xmm12" => |a| a.mov_rx(Q, R8, X12),
        [0x66, 0x4d, 0x0f, 0x7e, 0xe0];
    "movaps xmm1, xmm2" => |a| a.movaps(X1, X2),
        [0x0f, 0x28, 0xca];
    "movaps xmm8, xmm15" => |a| a.movaps(X8, X15),
        [0x45, 0x0f, 0x28, 0xc7];
    "xorps xmm0, xmm0" => |a| a.xorps(X0, X0),
        [0x0f, 0x57, 0xc0];
    "xorps xmm15, xmm15" => |a| a.xorps(X15, X15),
        [0x45, 0x0f, 0x57, 0xff];
    "sqrtsd xmm1, xmm9" => |a| a.farith(Sse::Sqrt, Fp::D, X1, X9),
        [0xf2, 0x41, 0x0f, 0x51, 0xc9];
};

#[test]
fn encodings_match_gnu_as() {
    let mut bad = Vec::new();
    for c in CASES {
        let mut a = Asm::new();
        (c.emit)(&mut a);
        let code = a.finish();
        let got = match c.at {
            None => &code[..],
            Some(at) => &code[at..(at + c.want.len()).min(code.len())],
        };
        if got != c.want {
            bad.push(format!(
                "{:40} as: {:02x?}\n{:40} us: {got:02x?}",
                c.text, c.want, ""
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} differ:\n{}",
        bad.len(),
        CASES.len(),
        bad.join("\n")
    );
}

#[test]
fn every_case_has_bytes_from_as() {
    let missing: Vec<_> = CASES
        .iter()
        .filter(|c| c.want.is_empty())
        .map(|c| c.text)
        .collect();
    assert!(missing.is_empty(), "run asm-expect.py: {missing:?}");
}

#[test]
fn opposite_conditions() {
    assert_eq!(Cond::L.negate(), Cond::Ge);
    assert_eq!(Cond::Ge.negate(), Cond::L);
    assert_eq!(Cond::E.negate(), Cond::Ne);
    assert_eq!(Cond::P.negate(), Cond::Np);
}

#[test]
#[should_panic(expected = "unbound")]
fn a_jump_to_nowhere_is_a_bug() {
    let mut a = Asm::new();
    let l = a.new_label();
    a.jmp(l);
    a.finish();
}
