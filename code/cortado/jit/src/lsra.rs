//! Linear-scan register allocation (chapter 18), as Poletto and Sarkar
//! describe it (TOPLAS 1999): number the instructions in one linear
//! order, give every value one interval from its definition to its last
//! use, and walk the intervals by start, keeping the active ones in
//! registers; when there are more than registers, the interval that ends
//! last goes to a stack slot for its whole life. HotSpot's C1 uses
//! Wimmer and Mössenböck's refinement (intervals with holes, split and
//! spilled in pieces, VEE 2005), which we leave out.
//!
//! Liveness comes from the usual backward dataflow over the blocks, so
//! an interval is right whatever order the loop's blocks come in: a value
//! live around a loop is live from the loop's first block to its last.
//!
//! Calls: compiled code calls the VM's helpers, which follow the System
//! V ABI and may move objects (a collection). Every register is treated
//! as lost across a call (C1 does the same): a value in a register that
//! lives across a call also gets a **save slot**, written before the call
//! and read back after. The collector finds the references among them in
//! the call's oop map, in the slots, and updates them there.
use crate::alloc::{Alloc, GPRS, Where, XMMS, calls, placed};
use crate::asm::Reg;
use crate::ir::*;
use std::collections::HashMap;

struct Interval {
    v: V,
    start: u32,
    end: u32,
    fp: bool,
}

/// Positions: each block's start (where its phis are defined), each
/// instruction, each terminator, two apart.
struct Numbering {
    bstart: Vec<u32>,
    tpos: Vec<u32>,
    pos: Vec<u32>,
}

fn number(f: &Func, order: &[B]) -> Numbering {
    let mut n = Numbering {
        bstart: vec![0; f.blocks.len()],
        tpos: vec![0; f.blocks.len()],
        pos: vec![0; f.insts.len()],
    };
    let mut p = 0;
    for &b in order {
        n.bstart[b as usize] = p;
        p += 2;
        for &v in &f.blocks[b as usize].insts {
            if matches!(f.op(v), Op::Phi(_)) {
                n.pos[v as usize] = n.bstart[b as usize];
            } else {
                n.pos[v as usize] = p;
                p += 2;
            }
        }
        n.tpos[b as usize] = p;
        p += 2;
    }
    n
}

/// Values a block's terminator reads.
fn term_uses(t: &Term) -> Vec<V> {
    match t {
        Term::If { a, b, .. } => vec![*a, *b],
        Term::Switch { v, .. } | Term::Return(Some(v)) => vec![*v],
        _ => vec![],
    }
}

/// A set of values, one bit each.
#[derive(Clone, PartialEq)]
struct Bits(Vec<u64>);

impl Bits {
    fn new(n: usize) -> Bits {
        Bits(vec![0; n.div_ceil(64)])
    }
    fn set(&mut self, v: V) {
        self.0[v as usize / 64] |= 1 << (v % 64);
    }
    fn clear(&mut self, v: V) {
        self.0[v as usize / 64] &= !(1 << (v % 64));
    }
    /// The values in the set, in order.
    fn iter(&self) -> impl Iterator<Item = V> + '_ {
        self.0.iter().enumerate().flat_map(|(k, &w)| {
            (0..64)
                .filter(move |b| w & (1 << b) != 0)
                .map(move |b| (64 * k + b) as V)
        })
    }
    fn or_minus(&mut self, a: &Bits, minus: &Bits) {
        for (k, w) in self.0.iter_mut().enumerate() {
            *w |= a.0[k] & !minus.0[k];
        }
    }
}

pub fn allocate(f: &Func) -> Alloc {
    let order = f.rpo();
    let num = number(f, &order);
    let nv = f.insts.len();
    let nb = f.blocks.len();
    // The last position each value is read at. A frame state is read
    // at its instruction, or after it at a call (deoptimization after
    // the call returns); a phi input at the end of its predecessor.
    let mut last_use: Vec<Option<u32>> = vec![None; nv];
    let use_at = |v: V, p: u32, last: &mut Vec<Option<u32>>| {
        let e = &mut last[v as usize];
        *e = Some(e.map_or(p, |x: u32| x.max(p)));
    };
    let mut uses: Vec<Bits> = vec![Bits::new(nv); nb];
    let mut defs: Vec<Bits> = vec![Bits::new(nv); nb];
    let mut phis: Vec<Bits> = vec![Bits::new(nv); nb];
    for &b in &order {
        let bi = b as usize;
        for &v in &f.blocks[bi].insts {
            let op = f.op(v);
            if matches!(op, Op::Phi(_)) {
                phis[bi].set(v);
                continue;
            }
            defs[bi].set(v);
            let p = num.pos[v as usize];
            for x in Func::operands(op) {
                uses[bi].set(x);
                use_at(x, p, &mut last_use);
            }
            if let Some(s) = Func::state_of(op) {
                let mut vs = Vec::new();
                f.state_values(s, &mut vs);
                let p = if calls(f, v) { p + 1 } else { p };
                for x in vs {
                    uses[bi].set(x);
                    use_at(x, p, &mut last_use);
                }
            }
        }
        let t = f.term(b);
        let mut tu = term_uses(t);
        if let Term::Leave(s) = t {
            f.state_values(*s, &mut tu);
        }
        for x in tu {
            uses[bi].set(x);
            use_at(x, num.tpos[bi], &mut last_use);
        }
        for s in t.succs() {
            let preds = &f.blocks[s as usize].preds;
            let Some(k) = preds.iter().position(|&p| p == b) else {
                continue;
            };
            for &pv in &f.blocks[s as usize].insts {
                if let Op::Phi(ins) = f.op(pv) {
                    uses[bi].set(ins[k]);
                    use_at(ins[k], num.tpos[bi], &mut last_use);
                }
            }
        }
    }
    // live_out(b) = the union of live_in(s) - phis(s) over successors;
    // live_in(b) = phis(b) + (uses(b) + live_out(b)) - defs(b).
    let mut live_in: Vec<Bits> = vec![Bits::new(nv); nb];
    let mut live_out: Vec<Bits> = vec![Bits::new(nv); nb];
    loop {
        let mut changed = false;
        for &b in order.iter().rev() {
            let bi = b as usize;
            let mut out = Bits::new(nv);
            for s in f.term(b).succs() {
                out.or_minus(&live_in[s as usize], &phis[s as usize]);
            }
            let mut inn = phis[bi].clone();
            inn.or_minus(&uses[bi], &defs[bi]);
            inn.or_minus(&out, &defs[bi]);
            if inn != live_in[bi] || out != live_out[bi] {
                live_in[bi] = inn;
                live_out[bi] = out;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // Intervals.
    let mut end: Vec<Option<u32>> = last_use.clone();
    for &b in &order {
        let e = num.tpos[b as usize];
        let out = &live_out[b as usize];
        for (k, word) in out.0.iter().enumerate() {
            let mut w = *word;
            while w != 0 {
                let v = 64 * k + w.trailing_zeros() as usize;
                w &= w - 1;
                end[v] = Some(end[v].map_or(e, |x| x.max(e)));
            }
        }
    }
    let mut ivs: Vec<Interval> = Vec::new();
    for &b in &order {
        for &v in &f.blocks[b as usize].insts {
            if !placed(f, v) {
                continue;
            }
            let Some(e) = end[v as usize] else { continue };
            ivs.push(Interval {
                v,
                start: num.pos[v as usize],
                end: e,
                fp: f.ty(v).is_fp(),
            });
        }
    }
    ivs.sort_by_key(|i| (i.start, i.v));
    // Calls, by position.
    let mut call_pos: Vec<(u32, V)> = Vec::new();
    for &b in &order {
        for &v in &f.blocks[b as usize].insts {
            if calls(f, v) {
                call_pos.push((num.pos[v as usize], v));
            }
        }
    }
    let crosses = |iv: &Interval| {
        call_pos.iter().any(|&(p, _)| iv.start < p && iv.end > p)
    };
    // The scan.
    let mut at = vec![Where::Nowhere; nv];
    let mut save: HashMap<V, u16> = HashMap::new();
    let mut free_g: Vec<Reg> = GPRS.iter().rev().copied().collect();
    let mut free_x: Vec<u8> = (0..XMMS).rev().collect();
    let mut free_slots: Vec<u16> = Vec::new();
    let mut slots: u16 = 0;
    let mut new_slot = |free: &mut Vec<u16>| {
        free.pop().unwrap_or_else(|| {
            slots += 1;
            slots - 1
        })
    };
    // Active intervals (index into ivs), by end.
    let mut active: Vec<usize> = Vec::new();
    // Slots held by intervals, released when they end.
    let mut held: Vec<(u32, u16)> = Vec::new();
    for k in 0..ivs.len() {
        let start = ivs[k].start;
        // Expire what ended before this starts.
        active.retain(|&a| {
            if ivs[a].end < start {
                match at[ivs[a].v as usize] {
                    Where::Gpr(r) => free_g.push(r),
                    Where::Xmm(x) => free_x.push(x),
                    _ => {}
                }
                false
            } else {
                true
            }
        });
        held.retain(|&(e, s)| {
            if e < start {
                free_slots.push(s);
                false
            } else {
                true
            }
        });
        let fp = ivs[k].fp;
        let reg = if fp {
            free_x.pop().map(Where::Xmm)
        } else {
            free_g.pop().map(Where::Gpr)
        };
        let v = ivs[k].v;
        match reg {
            Some(r) => {
                at[v as usize] = r;
                active.push(k);
            }
            None => {
                // Spill the interval of this class that ends last.
                let victim = active
                    .iter()
                    .copied()
                    .filter(|&a| ivs[a].fp == fp)
                    .max_by_key(|&a| ivs[a].end);
                match victim {
                    Some(a) if ivs[a].end > ivs[k].end => {
                        let vv = ivs[a].v;
                        at[v as usize] = at[vv as usize];
                        let s = match save.remove(&vv) {
                            Some(s) => s,
                            None => {
                                let s = new_slot(&mut free_slots);
                                held.push((ivs[a].end, s));
                                s
                            }
                        };
                        at[vv as usize] = Where::Slot(s);
                        active.retain(|&x| x != a);
                        active.push(k);
                    }
                    _ => {
                        let s = new_slot(&mut free_slots);
                        held.push((ivs[k].end, s));
                        at[v as usize] = Where::Slot(s);
                    }
                }
            }
        }
        if matches!(at[v as usize], Where::Gpr(_) | Where::Xmm(_))
            && crosses(&ivs[k])
        {
            let s = new_slot(&mut free_slots);
            held.push((ivs[k].end, s));
            save.insert(v, s);
        }
    }
    // Which values live across each call, from the exact liveness, not
    // the intervals: an interval has no holes, so it can cover a block
    // where its value is not defined yet, and a reference listed in an
    // oop map there would hand the collector garbage (war story 4).
    let mut across: HashMap<V, Vec<V>> = HashMap::new();
    for &b in &order {
        let bi = b as usize;
        let mut live = live_out[bi].clone();
        let t = f.term(b);
        let mut tu = term_uses(t);
        if let Term::Leave(s) = t {
            f.state_values(*s, &mut tu);
        }
        for s in t.succs() {
            let preds = &f.blocks[s as usize].preds;
            if let Some(k) = preds.iter().position(|&p| p == b) {
                for &pv in &f.blocks[s as usize].insts {
                    if let Op::Phi(ins) = f.op(pv) {
                        tu.push(ins[k]);
                    }
                }
            }
        }
        tu.iter().for_each(|&x| live.set(x));
        for &v in f.blocks[bi].insts.iter().rev() {
            let op = f.op(v);
            if matches!(op, Op::Phi(_)) {
                break;
            }
            let mut st = Vec::new();
            if let Some(s) = Func::state_of(op) {
                f.state_values(s, &mut st);
            }
            if calls(f, v) {
                let mut after = live.clone();
                st.iter().for_each(|&x| after.set(x));
                after.clear(v);
                let vs: Vec<V> = after
                    .iter()
                    .filter(|&x| !matches!(at[x as usize], Where::Nowhere))
                    .collect();
                across.insert(v, vs);
            }
            live.clear(v);
            Func::operands(op).iter().for_each(|&x| live.set(x));
            st.iter().for_each(|&x| live.set(x));
        }
    }
    Alloc {
        order,
        at,
        save,
        slots: usize::from(slots),
        across,
        zero: Vec::new(),
    }
}
