//! Removes what nobody needs: operations whose results are not used, and parameters of blocks that
//! only lead to such.

use crate::flow::remove_parameters;
use opoka_lir::*;

/// Where a value comes from.
#[derive(Clone, Copy)]
enum Home {
    Nowhere,
    Param(usize, usize),
    Inst(usize, usize),
}

/// Removes dead code.
pub fn dead(f: &mut Function) {
    let mut home = vec![Home::Nowhere; f.values.len()];
    let mut ways: Vec<Vec<(usize, usize)>> = vec![Vec::new(); f.blocks.len()];
    let mut open: Vec<Value> = Vec::new();
    for (i, b) in f.blocks.iter().enumerate() {
        b.params.iter().enumerate().for_each(|(k, p)| home[p.index()] = Home::Param(i, k));
        for (k, x) in b.insts.iter().enumerate() {
            x.results.iter().for_each(|r| home[r.index()] = Home::Inst(i, k));
            if x.op.does() == Does::Writes {
                x.op.uses(&mut |v| open.push(v));
            }
        }
        match &b.end {
            End::Branch(v, ..) | End::Switch(v, ..) => open.push(*v),
            End::Return(v) => open.extend(v),
            _ => {}
        }
        for (k, t) in b.end.targets().into_iter().enumerate() {
            ways[t.block.index()].push((i, k));
        }
    }
    let mut live = vec![false; f.values.len()];
    let mut done: Vec<Vec<bool>> = f.blocks.iter().map(|b| vec![false; b.insts.len()]).collect();
    while let Some(v) = open.pop() {
        if std::mem::replace(&mut live[v.index()], true) {
            continue;
        }
        match home[v.index()] {
            Home::Param(b, k) => open.extend(ways[b].iter().map(|w| f.blocks[w.0].end.targets()[w.1].args[k])),
            Home::Inst(b, k) => {
                if !std::mem::replace(&mut done[b][k], true) {
                    f.blocks[b].insts[k].op.uses(&mut |v| open.push(v));
                }
            }
            Home::Nowhere => {}
        }
    }
    // The parameters of the first block are those of the function.
    let gone: Vec<Vec<bool>> = f.blocks.iter().enumerate().map(|(i, b)| b.params.iter().map(|p| i > 0 && !live[p.index()]).collect()).collect();
    if gone.iter().flatten().any(|g| *g) {
        remove_parameters(f, &gone);
    }
    for b in &mut f.blocks {
        b.insts.retain(|x| x.op.does() == Does::Writes || x.results.iter().any(|r| live[r.index()]));
        for x in &mut b.insts {
            // Nobody asks whether it overflows.
            if let Op::Overflowing(o, a, c) = x.op
                && !live[x.results[1].index()] {
                    use Overflowing::*;
                    let plain = match o {
                        AddSigned | AddUnsigned => Binary::Add,
                        SubSigned | SubUnsigned => Binary::Sub,
                        MulSigned | MulUnsigned => Binary::Mul,
                    };
                    x.op = Op::Binary(plain, a, c);
                    x.results.truncate(1);
                }
        }
    }
}
