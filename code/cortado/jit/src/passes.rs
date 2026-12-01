//! What the optimizing JIT does to the graph between building it and
//! allocating places for its values. Chapter 17 needs two clean-ups:
//! dropping the blocks no path reaches, and splitting the critical edges
//! that phi moves need. Chapter 18 adds the optimizations.
use crate::ir::*;
use std::collections::HashSet;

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
