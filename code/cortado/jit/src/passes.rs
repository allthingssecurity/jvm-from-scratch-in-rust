//! What the optimizing JIT does to the graph between building it and
//! allocating places for its values. Chapter 17 needs two clean-ups:
//! dropping the blocks no path reaches, and splitting the critical edges
//! that phi moves need. Chapter 18 adds the optimizations: the null
//! checks and the array range checks a simple argument proves redundant,
//! and the dead code that leaves. Each pass is small and says what it
//! proves; HotSpot's C1 does the same jobs in NullCheckEliminator
//! (c1_Optimizer.cpp) and RangeCheckElimination
//! (c1_RangeCheckElimination.cpp), C2 in its loop optimizations.
use crate::ir::*;
use std::collections::HashSet;

/// What the passes removed, for -Xtrace:jit.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub null_checks: usize,
    pub range_checks: usize,
    pub dead: usize,
}

/// Drops the blocks no entry reaches, and the edges and phi inputs that
/// came from them.
pub fn remove_unreachable(f: &mut Func) {
    let live: HashSet<B> = f.rpo().into_iter().collect();
    for b in 0..f.blocks.len() as B {
        if !live.contains(&b) {
            let blk = &mut f.blocks[b as usize];
            blk.insts.clear();
            blk.term = None;
            blk.preds.clear();
            continue;
        }
        let preds = f.blocks[b as usize].preds.clone();
        let keep: Vec<bool> = preds.iter().map(|p| live.contains(p)).collect();
        if keep.iter().all(|k| *k) {
            continue;
        }
        let insts = f.blocks[b as usize].insts.clone();
        for v in insts {
            if let Op::Phi(ins) = &mut f.insts[v as usize].op {
                let mut k = keep.iter();
                ins.retain(|_| *k.next().expect("one input per pred"));
            }
        }
        let mut k = keep.iter();
        f.blocks[b as usize]
            .preds
            .retain(|_| *k.next().expect("a flag per pred"));
    }
}

/// Puts an empty block on every edge from a block with two successors
/// to one with two predecessors: the moves that phis need at the end of
/// a predecessor then concern that edge alone.
pub fn split_critical_edges(f: &mut Func) {
    for p in f.rpo() {
        let succs = f.term(p).succs();
        if succs.len() < 2 {
            continue;
        }
        for s in succs {
            if f.blocks[s as usize].preds.len() < 2 {
                continue;
            }
            let e = f.new_block();
            f.blocks[e as usize].term = Some(Term::Goto(s));
            f.blocks[e as usize].preds.push(p);
            if let Some(t) = &mut f.blocks[p as usize].term {
                t.replace_succ(s, e);
            }
            for x in &mut f.blocks[s as usize].preds {
                if *x == p {
                    *x = e;
                }
            }
        }
    }
}

/// Immediate dominators (Cooper, Harvey and Kennedy's iterative
/// algorithm, "A Simple, Fast Dominance Algorithm", 2001), by block;
/// the entries (and unreachable blocks) have none.
pub fn dominators(f: &Func) -> Vec<Option<B>> {
    let rpo = f.rpo();
    let n = f.blocks.len();
    let mut order = vec![usize::MAX; n + 1];
    for (k, &b) in rpo.iter().enumerate() {
        order[b as usize] = k + 1;
    }
    // A virtual root above both entries (method entry and OSR entry).
    let root = n as B;
    order[n] = 0;
    let mut idom: Vec<Option<B>> = vec![None; n + 1];
    idom[n] = Some(root);
    let mut entries = vec![f.entry];
    if let Some((_, b)) = f.osr {
        entries.push(b);
    }
    for &e in &entries {
        idom[e as usize] = Some(root);
    }
    let intersect = |idom: &[Option<B>], mut a: B, mut b: B| {
        while a != b {
            while order[a as usize] > order[b as usize] {
                a = idom[a as usize].expect("processed");
            }
            while order[b as usize] > order[a as usize] {
                b = idom[b as usize].expect("processed");
            }
        }
        a
    };
    loop {
        let mut changed = false;
        for &b in &rpo {
            if entries.contains(&b) {
                continue;
            }
            let mut new: Option<B> = None;
            for &p in &f.blocks[b as usize].preds {
                if idom[p as usize].is_none() {
                    continue;
                }
                new = Some(match new {
                    None => p,
                    Some(x) => intersect(&idom, p, x),
                });
            }
            if new.is_some() && idom[b as usize] != new {
                idom[b as usize] = new;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    idom.truncate(n);
    idom.into_iter().map(|d| d.filter(|&x| x != root)).collect()
}

/// The blocks of the dominator tree in preorder, with their parents.
fn dom_preorder(f: &Func, idom: &[Option<B>]) -> Vec<B> {
    let mut kids: Vec<Vec<B>> = vec![Vec::new(); f.blocks.len()];
    let mut roots = Vec::new();
    for b in f.rpo() {
        match idom[b as usize] {
            Some(d) => kids[d as usize].push(b),
            None => roots.push(b),
        }
    }
    let mut out = Vec::new();
    let mut stack: Vec<B> = roots.into_iter().rev().collect();
    while let Some(b) = stack.pop() {
        out.push(b);
        stack.extend(kids[b as usize].iter().rev());
    }
    out
}

fn dominates(idom: &[Option<B>], a: B, mut b: B) -> bool {
    loop {
        if a == b {
            return true;
        }
        match idom[b as usize] {
            Some(d) => b = d,
            None => return false,
        }
    }
}

pub fn optimize(f: &mut Func, nonnull: &HashSet<V>) -> Stats {
    let mut s = Stats::default();
    let idom = dominators(f);
    s.null_checks = null_checks(f, &idom, nonnull);
    s.range_checks = range_checks(f, &idom);
    s.dead = dead_code(f);
    s
}

/// A null check of `v` is redundant where `v` is non-null: by its
/// definition (`this`, a new object, a String constant), or because a
/// check of `v` dominates this one (Kawahito et al. remove checks the
/// same way, with the hardware trap as the check, ASPLOS 2000).
fn null_checks(
    f: &mut Func,
    idom: &[Option<B>],
    nonnull: &HashSet<V>,
) -> usize {
    // Where each value is checked first: the check that dominates.
    let mut checked: Vec<(V, B, usize)> = Vec::new();
    let mut removed = 0;
    for b in dom_preorder(f, idom) {
        let insts = f.blocks[b as usize].insts.clone();
        let mut keep = Vec::new();
        for (k, &v) in insts.iter().enumerate() {
            if let Op::NullCheck(x, _) = *f.op(v) {
                let proven = nonnull.contains(&x)
                    || checked.iter().any(|&(y, cb, ck)| {
                        y == x
                            && if cb == b {
                                ck < k
                            } else {
                                dominates(idom, cb, b)
                            }
                    });
                if proven {
                    removed += 1;
                    continue;
                }
                checked.push((x, b, k));
            }
            keep.push(v);
        }
        f.blocks[b as usize].insts = keep;
    }
    removed
}

/// Whether `v` is never negative: a non-negative constant, an array
/// length, or a loop counter that starts there and only grows by 1.
/// Only by 1: a counter below a length plus 1 cannot pass
/// Integer.MAX_VALUE, but plus a larger step it can wrap to a negative
/// index that `i < a.length` still lets through (`Checks.stride`).
fn non_negative(f: &Func, v: V) -> bool {
    match f.op(v) {
        Op::Const(c) => (*c as u32 as i32) >= 0,
        Op::ArrayLength(_) => true,
        Op::Phi(ins) => ins.iter().all(|&x| {
            if x == v {
                return true;
            }
            match f.op(x) {
                Op::Bin(BinOp::Add, a, c) if *a == v => {
                    f.konst(*c).is_some_and(|c| c as u32 as i32 == 1)
                }
                _ => non_negative_simple(f, x),
            }
        }),
        _ => false,
    }
}

fn non_negative_simple(f: &Func, v: V) -> bool {
    match f.op(v) {
        Op::Const(c) => (*c as u32 as i32) >= 0,
        Op::ArrayLength(_) => true,
        _ => false,
    }
}

/// Whether control in block `b` has passed a test `idx < arr.length`:
/// a dominating block entered only from a branch on that comparison,
/// on the side where it holds.
fn below_length(f: &Func, idom: &[Option<B>], b: B, arr: V, idx: V) -> bool {
    let is_len = |v: V| matches!(f.op(v), Op::ArrayLength(a) if *a == arr);
    let mut x = b;
    loop {
        let preds = &f.blocks[x as usize].preds;
        if preds.len() == 1
            && let Term::If {
                cmp,
                a,
                b: bb,
                t,
                f: fb,
            } = f.term(preds[0])
            && t != fb
        {
            let (cmp, a, bb) = (*cmp, *a, *bb);
            let cmp = if x == *t { cmp } else { cmp.negate() };
            let holds = (cmp == Cmp::Lt && a == idx && is_len(bb))
                || (cmp == Cmp::Gt && bb == idx && is_len(a));
            if holds {
                return true;
            }
        }
        match idom[x as usize] {
            Some(d) => x = d,
            None => return false,
        }
    }
}

/// Range checks in simple loops: `for (i = 0; i < a.length; i++)
/// ... a[i] ...` needs no check of `a[i]`: i is never negative (it
/// starts at 0 and grows) and the loop's own test says i < a.length.
fn range_checks(f: &mut Func, idom: &[Option<B>]) -> usize {
    let mut removed = 0;
    for b in f.rpo() {
        let insts = f.blocks[b as usize].insts.clone();
        let mut keep = Vec::new();
        for v in insts {
            if let Op::BoundsCheck { arr, idx, .. } = *f.op(v)
                && non_negative(f, idx)
                && below_length(f, idom, b, arr, idx)
            {
                removed += 1;
                continue;
            }
            keep.push(v);
        }
        f.blocks[b as usize].insts = keep;
    }
    removed
}

/// Removes the pure instructions whose values no one uses (frame states
/// count as uses: deoptimization needs them).
fn dead_code(f: &mut Func) -> usize {
    let rpo = f.rpo();
    let mut removed = 0;
    loop {
        let mut used = vec![false; f.insts.len()];
        for &b in &rpo {
            for &v in &f.blocks[b as usize].insts {
                let op = &f.insts[v as usize].op;
                for x in Func::operands(op) {
                    used[x as usize] = true;
                }
                if let Some(s) = Func::state_of(op) {
                    let mut vs = Vec::new();
                    f.state_values(s, &mut vs);
                    vs.iter().for_each(|x| used[*x as usize] = true);
                }
            }
            match f.term(b) {
                Term::If { a, b, .. } => {
                    used[*a as usize] = true;
                    used[*b as usize] = true;
                }
                Term::Switch { v, .. } | Term::Return(Some(v)) => {
                    used[*v as usize] = true;
                }
                Term::Leave(s) => {
                    let mut vs = Vec::new();
                    f.state_values(*s, &mut vs);
                    vs.iter().for_each(|x| used[*x as usize] = true);
                }
                _ => {}
            }
        }
        let mut changed = false;
        for &b in &rpo {
            let before = f.blocks[b as usize].insts.len();
            let insts = std::mem::take(&mut f.blocks[b as usize].insts);
            let keep: Vec<V> = insts
                .into_iter()
                .filter(|&v| used[v as usize] || !Func::is_pure(f.op(v)))
                .collect();
            let n = keep.len();
            f.blocks[b as usize].insts = keep;
            if n < before {
                removed += before - n;
                changed = true;
            }
        }
        if !changed {
            return removed;
        }
    }
}
