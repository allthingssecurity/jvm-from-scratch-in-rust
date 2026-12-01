//! Mutations. `havoc` changes any bytes, the way AFL's havoc stage does:
//! bit flips, interesting numbers, arithmetic, deleted, repeated and
//! spliced chunks. `code` changes only what the verifier reads (an
//! opcode, a branch offset, a local or constant pool index, max_stack,
//! a handler, a stack map byte), keeping every length as it was.
use crate::classmap::CodeAt;
use crate::rng::Rng;
use classfile::bytecode::{self, Operand};

const BYTES: [u8; 9] = [0, 1, 0x10, 0x20, 0x40, 0x7f, 0x80, 0xfe, 0xff];
const SHORTS: [u16; 9] = [0, 1, 2, 0x7f, 0x80, 0xff, 0x7fff, 0x8000, 0xffff];
const WORDS: [u32; 9] = [
    0,
    1,
    0x7fff,
    0xffff,
    0x10000,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_fffe,
    0xffff_ffff,
];

/// One to sixteen random changes, anywhere in `d` (or, one time in two,
/// in `focus` when it is given); `other` is another input to splice from.
pub fn havoc(
    rng: &mut Rng,
    d: &mut Vec<u8>,
    other: &[u8],
    little: bool,
    focus: Option<usize>,
) {
    let n = 1 << rng.below(5);
    for _ in 0..n {
        one(rng, d, other, little, focus);
    }
}

fn place(rng: &mut Rng, d: &[u8], width: usize, focus: Option<usize>) -> usize {
    let len = match focus {
        Some(f) if rng.one_in(2) => f.min(d.len()),
        _ => d.len(),
    };
    rng.below(len.saturating_sub(width) + 1)
}

fn one(
    rng: &mut Rng,
    d: &mut Vec<u8>,
    other: &[u8],
    little: bool,
    focus: Option<usize>,
) {
    if d.len() < 4 {
        d.push(rng.next() as u8);
        return;
    }
    let w2 = |v: u16| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    let w4 = |v: u32| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    match rng.below(12) {
        0 => {
            let i = place(rng, d, 1, focus);
            d[i] ^= 1 << rng.below(8);
        }
        1 => {
            let i = place(rng, d, 1, focus);
            d[i] = *rng.pick(&BYTES);
        }
        2 => {
            let i = place(rng, d, 2, focus);
            d[i..i + 2].copy_from_slice(&w2(*rng.pick(&SHORTS)));
        }
        3 => {
            let i = place(rng, d, 4, focus);
            d[i..i + 4].copy_from_slice(&w4(*rng.pick(&WORDS)));
        }
        4 => {
            let i = place(rng, d, 1, focus);
            let k = rng.below(35) as u8;
            d[i] = if rng.one_in(2) {
                d[i].wrapping_add(k)
            } else {
                d[i].wrapping_sub(k)
            };
        }
        5 => {
            let i = place(rng, d, 2, focus);
            let b = [d[i], d[i + 1]];
            let v = if little {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            };
            let k = rng.below(35) as u16;
            let v = if rng.one_in(2) {
                v.wrapping_add(k)
            } else {
                v.wrapping_sub(k)
            };
            d[i..i + 2].copy_from_slice(&w2(v));
        }
        6 => {
            let i = place(rng, d, 1, focus);
            d[i] = rng.next() as u8;
        }
        7 => {
            // Delete a chunk.
            let i = place(rng, d, 1, focus);
            let n = 1 + rng.below((d.len() - i).min(64));
            d.drain(i..i + n);
        }
        8 => {
            // Repeat a chunk.
            let i = place(rng, d, 1, focus);
            let n = 1 + rng.below((d.len() - i).min(64));
            let chunk = d[i..i + n].to_vec();
            let at = rng.below(d.len() + 1);
            d.splice(at..at, chunk);
        }
        9 => {
            // Copy a chunk over another place.
            let n = 1 + rng.below(d.len().min(32));
            let from = rng.below(d.len() - n + 1);
            let to = place(rng, d, n, focus);
            d.copy_within(from..from + n, to);
        }
        10 if !other.is_empty() => {
            // Splice: our head, the other input's tail.
            let cut = rng.below(d.len());
            let from = rng.below(other.len());
            d.truncate(cut);
            d.extend_from_slice(&other[from..]);
        }
        _ => {
            let n = rng.below(d.len());
            if rng.one_in(8) {
                d.truncate(n.max(1));
            } else {
                let i = place(rng, d, 1, focus);
                d[i] = rng.next() as u8;
            }
        }
    }
}

/// The one-byte instructions: constants, stack shuffles, arithmetic,
/// conversions, returns, array loads and stores, athrow, monitors.
const SHORT_OPS: [u8; 24] = [
    0x00, 0x01, 0x02, 0x03, 0x09, 0x0b, 0x0e, 0x2a, 0x2e, 0x32, 0x4f, 0x53,
    0x57, 0x58, 0x59, 0x5a, 0x5c, 0x5f, 0x60, 0x85, 0xac, 0xb0, 0xb1, 0xbf,
];

/// A change to one of the methods' code that keeps the file's layout:
/// true if it changed something.
pub fn code(rng: &mut Rng, d: &mut [u8], map: &[CodeAt]) -> bool {
    let with_code: Vec<&CodeAt> =
        map.iter().filter(|m| !m.code.is_empty()).collect();
    if with_code.is_empty() {
        return false;
    }
    let m = *rng.pick(&with_code);
    let base = m.code.start;
    let ins: Vec<_> = bytecode::instructions(&d[m.code.clone()])
        .filter_map(Result::ok)
        .collect();
    if ins.is_empty() {
        return false;
    }
    let pool = usize::from(u16::from_be_bytes([d[8], d[9]]));
    let i = rng.pick(&ins).clone();
    let at = base + i.pc;
    match rng.below(11) {
        0 | 1 => {
            // Another opcode with the same length, so the instructions
            // after it are unchanged; sometimes any opcode at all.
            let code = d[m.code.clone()].to_vec();
            for _ in 0..32 {
                let op = if i.len == 1 {
                    *rng.pick(&SHORT_OPS)
                } else {
                    rng.next() as u8
                };
                let mut c = code.clone();
                c[i.pc] = op;
                let same =
                    bytecode::decode(&c, i.pc).is_ok_and(|n| n.len == i.len);
                if same || rng.one_in(16) {
                    d[at] = op;
                    break;
                }
            }
        }
        2 => {
            let k = rng.below(m.code.len());
            d[base + k] = rng.next() as u8;
        }
        3 => {
            // A branch to another instruction, or to the middle of one.
            let Some(j) = ins.iter().find(|j| {
                matches!(j.operand, Operand::Branch(_)) && j.len == 3
            }) else {
                return false;
            };
            let to = if rng.one_in(4) {
                rng.below(m.code.len() + 4) as i64
            } else {
                rng.pick(&ins).pc as i64
            };
            let off = (to - j.pc as i64) as i16;
            d[base + j.pc + 1..base + j.pc + 3]
                .copy_from_slice(&off.to_be_bytes());
        }
        4 => match i.operand {
            Operand::Local(_) if !i.wide && i.len == 2 => {
                d[at + 1] = rng.below(8) as u8;
            }
            Operand::LocalConst(_, _) if !i.wide => {
                d[at + 1] = rng.below(8) as u8;
            }
            _ => return false,
        },
        5 => match i.operand {
            Operand::Cp(_) | Operand::CpByte(_, _) if i.len >= 3 => {
                let v = 1 + rng.below(pool.max(2) - 1) as u16;
                d[at + 1..at + 3].copy_from_slice(&v.to_be_bytes());
            }
            _ if i.opcode == 0x12 => d[at + 1] = rng.below(pool.max(1)) as u8,
            _ => return false,
        },
        6 => {
            // max_stack or max_locals, a little off or wildly.
            let w = m.max_stack + 2 * rng.below(2);
            let v = u16::from_be_bytes([d[w], d[w + 1]]);
            let v = match rng.below(4) {
                0 => v.wrapping_sub(1),
                1 => v.wrapping_add(1),
                2 => 0,
                _ => rng.next() as u16,
            };
            d[w..w + 2].copy_from_slice(&v.to_be_bytes());
        }
        7 => {
            let Some(s) = m.stackmap.clone().filter(|s| !s.is_empty()) else {
                return false;
            };
            let k = s.start + rng.below(s.len());
            d[k] = match rng.below(3) {
                0 => d[k].wrapping_add(1),
                1 => d[k].wrapping_sub(1),
                _ => rng.next() as u8,
            };
        }
        8 => {
            // A handler's start, end, handler pc or catch type.
            if m.handlers.is_empty() {
                return false;
            }
            let e = m.handlers.start + 8 * rng.below(m.handlers.len() / 8);
            let f = e + 2 * rng.below(4);
            let v = if f == e + 6 {
                rng.below(pool.max(1)) as u16
            } else {
                rng.pick(&ins).pc as u16 + u16::from(rng.one_in(8))
            };
            d[f..f + 2].copy_from_slice(&v.to_be_bytes());
        }
        9 => {
            // The instruction becomes nops: a value is never pushed.
            d[at..at + i.len].fill(0);
        }
        _ => {
            // Two instructions of the same length change places.
            let same: Vec<_> = ins.iter().filter(|j| j.len == i.len).collect();
            let j = rng.pick(&same);
            let (a, b) = (at, base + j.pc);
            for k in 0..i.len {
                d.swap(a + k, b + k);
            }
        }
    }
    true
}
