//! Which blocks every way to a block goes through.

use crate::{Block, Function};

pub struct Dominance {
    /// The blocks that can be reached, each after at least one of those that lead to it.
    pub order: Vec<Block>,
    /// For each block, its position in `order`, or `None` if nothing leads to it.
    position: Vec<Option<u32>>,
    /// For each position in `order`, that of the nearest block that every way goes through.
    above: Vec<u32>,
}

impl Dominance {
    pub fn new(f: &Function) -> Dominance {
        let n = f.blocks.len();
        // Depth first; a block is finished after everything that it leads to.
        let mut finished = Vec::with_capacity(n);
        let mut seen = vec![false; n];
        let mut open: Vec<(usize, Vec<usize>)> = Vec::new();
        let next = |b: usize| f.blocks[b].end.targets().iter().rev().map(|t| t.block.index()).collect::<Vec<_>>();
        if n > 0 {
            seen[0] = true;
            open.push((0, next(0)));
        }
        while let Some((b, left)) = open.last_mut() {
            match left.pop() {
                Some(to) => {
                    if !std::mem::replace(&mut seen[to], true) {
                        open.push((to, next(to)));
                    }
                }
                None => {
                    finished.push(Block(*b as u32));
                    open.pop();
                }
            }
        }
        finished.reverse();
        let mut position = vec![None; n];
        for (i, b) in finished.iter().enumerate() {
            position[b.index()] = Some(i as u32);
        }
        let mut before = vec![Vec::new(); finished.len()];
        for (i, b) in finished.iter().enumerate() {
            for t in f.blocks[b.index()].end.targets() {
                before[position[t.block.index()].expect("reached from here") as usize].push(i as u32);
            }
        }
        // Cooper, Harvey and Kennedy: go through the blocks in order until nothing changes.
        let mut above: Vec<u32> = vec![u32::MAX; finished.len()];
        if !above.is_empty() {
            above[0] = 0;
        }
        let mut changed = true;
        while changed {
            changed = false;
            for i in 1..finished.len() {
                let mut best = u32::MAX;
                for &p in before[i].iter().filter(|p| above[**p as usize] != u32::MAX) {
                    best = if best == u32::MAX { p } else { meet(&above, best, p) };
                }
                if above[i] != best {
                    above[i] = best;
                    changed = true;
                }
            }
        }
        Dominance { order: finished, position, above }
    }

    /// The nearest block that every way to `b` goes through, besides `b`.
    pub fn above(&self, b: Block) -> Option<Block> {
        let i = self.position[b.index()]?;
        (i > 0).then(|| self.order[self.above[i as usize] as usize])
    }
    pub fn reached(&self, b: Block) -> bool {
        self.position[b.index()].is_some()
    }
    /// Whether every way to `b` goes through `a`. Every block dominates itself.
    pub fn dominates(&self, a: Block, b: Block) -> bool {
        let (Some(a), Some(mut b)) = (self.position[a.index()], self.position[b.index()]) else { return false };
        while b > a {
            b = self.above[b as usize];
        }
        a == b
    }
}

fn meet(above: &[u32], mut a: u32, mut b: u32) -> u32 {
    while a != b {
        while a > b {
            a = above[a as usize];
        }
        while b > a {
            b = above[b as usize];
        }
    }
    a
}
