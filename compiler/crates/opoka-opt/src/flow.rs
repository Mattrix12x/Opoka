//! Makes the graph of a function as simple as what it says: branches with one way, blocks that only
//! lead on, parameters that always get the same.

use opoka_lir::promote::{join, remove_unreached, rename, resolve};
use opoka_lir::*;
use rustc_hash::FxHashMap as HashMap;

/// Simplifies the graph until nothing changes.
pub fn flow(f: &mut Function) {
    loop {
        let mut again = ends(f);
        again |= remove_unreached(f);
        again |= pass_on(f);
        again |= choose(f);
        again |= same_parameters(f);
        again |= join(f);
        if !again {
            return;
        }
    }
}

/// Finds out what runs rarely: what calls a function that does or that ends the program, and what leads
/// only there or comes only from there. Branches say then which way is usual.
pub fn heat(f: &mut Function, m: &Module) {
    let rare = |x: &Inst| matches!(&x.op, Op::Call(Callee::Known(g), _) if { let a = &m.functions[g.index()].attributes; a.cold || a.never_returns });
    for b in f.blocks.iter_mut() {
        b.cold |= matches!(b.end, End::Trap) || b.insts.iter().any(rare);
    }
    // The first block runs each time. If it is rare, the function is.
    f.attributes.cold |= std::mem::take(&mut f.blocks[0].cold);
    let mut from: Vec<Vec<usize>> = vec![Vec::new(); f.blocks.len()];
    for (i, b) in f.blocks.iter().enumerate() {
        b.end.targets().iter().for_each(|t| from[t.block.index()].push(i));
    }
    let mut again = true;
    while std::mem::take(&mut again) {
        for (i, ways) in from.iter().enumerate().skip(1) {
            if f.blocks[i].cold {
                continue;
            }
            let to = f.blocks[i].end.targets();
            let leads = !to.is_empty() && to.iter().all(|t| f.blocks[t.block.index()].cold);
            let comes = !ways.is_empty() && ways.iter().all(|p| f.blocks[*p].cold);
            if leads || comes {
                f.blocks[i].cold = true;
                again = true;
            }
        }
    }
    let to = f.blocks[0].end.targets();
    f.attributes.cold |= !to.is_empty() && to.iter().all(|t| f.blocks[t.block.index()].cold);
    let cold: Vec<bool> = f.blocks.iter().map(|b| b.cold).collect();
    for b in &mut f.blocks {
        if let End::Branch(_, yes, no, likely @ None) = &mut b.end {
            let (y, n) = (cold[yes.block.index()], cold[no.block.index()]);
            if y != n {
                *likely = Some(n);
            }
        }
    }
}

/// How many ways lead to each block. The first one is entered from outside.
pub fn ways_in(f: &Function) -> Vec<u32> {
    let mut ways = vec![0; f.blocks.len()];
    ways[0] = 1;
    for t in f.blocks.iter().flat_map(|b| b.end.targets()) {
        ways[t.block.index()] += 1;
    }
    ways
}

/// For each value, whether another block than the one that defines it uses it.
pub fn used_outside(f: &Function) -> Vec<bool> {
    let mut home = vec![u32::MAX; f.values.len()];
    for (i, b) in f.blocks.iter().enumerate() {
        b.params.iter().chain(b.insts.iter().flat_map(|x| &x.results)).for_each(|v| home[v.index()] = i as u32);
    }
    let mut out = vec![false; f.values.len()];
    for (i, b) in f.blocks.iter().enumerate() {
        let mut see = |v: Value| out[v.index()] |= home[v.index()] != i as u32;
        b.insts.iter().for_each(|x| x.op.uses(&mut see));
        b.end.uses(&mut see);
    }
    out
}

/// Ends of blocks that say more than is needed.
fn ends(f: &mut Function) -> bool {
    let mut changed = false;
    let nowhere: Vec<bool> = f.blocks.iter().map(|b| b.insts.is_empty() && matches!(b.end, End::Unreachable)).collect();
    let nowhere = |t: &Target| nowhere[t.block.index()];
    for b in 0..f.blocks.len() {
        let block = &mut f.blocks[b];
        let better = match &mut block.end {
            // What is never reached is no way.
            End::Jump(to) if nowhere(to) => End::Unreachable,
            End::Branch(_, yes, no, _) if yes == no || nowhere(no) => End::Jump(yes.clone()),
            End::Branch(_, yes, no, _) if nowhere(yes) => End::Jump(no.clone()),
            End::Switch(v, cases, other) => {
                let count = cases.len();
                cases.retain(|c| c.1 != *other && !nowhere(&c.1));
                if nowhere(other)
                    && let Some(last) = cases.pop() {
                        *other = last.1;
                        cases.retain(|c| c.1 != *other);
                    }
                match &cases[..] {
                    [] => End::Jump(other.clone()),
                    [(n, to)] => {
                        let (v, n, to, other) = (*v, *n, to.clone(), other.clone());
                        let ty = f.values[v.index()];
                        f.values.extend([ty, Type::I8]);
                        let (number, is) = (Value(f.values.len() as u32 - 2), Value(f.values.len() as u32 - 1));
                        block.insts.push(Inst { results: vec![number], op: Op::Int(ty, n), at: block.at });
                        block.insts.push(Inst { results: vec![is], op: Op::Compare(Compare::Equal, v, number), at: block.at });
                        End::Branch(is, to, other, None)
                    }
                    _ => {
                        changed |= cases.len() != count;
                        continue;
                    }
                }
            }
            _ => continue,
        };
        f.blocks[b].end = better;
        changed = true;
    }
    changed
}

/// Leads past blocks that only lead on.
fn pass_on(f: &mut Function) -> bool {
    let outside = used_outside(f);
    // Where each of them leads, with its parameters.
    let mut past: HashMap<Block, (Vec<Value>, Target)> = HashMap::default();
    for (i, b) in f.blocks.iter().enumerate().skip(1) {
        if let End::Jump(t) = &b.end
            && b.insts.is_empty() && t.block.index() != i && !b.params.iter().any(|p| outside[p.index()]) {
                past.insert(Block(i as u32), (b.params.clone(), t.clone()));
            }
    }
    if past.is_empty() {
        return false;
    }
    let cold: Vec<bool> = f.blocks.iter().map(|b| b.cold).collect();
    let mut changed = false;
    for b in &mut f.blocks {
        // That one way was cold has to be said in another place now.
        if let End::Branch(_, yes, no, likely @ None) = &mut b.end {
            let (y, n) = (cold[yes.block.index()], cold[no.block.index()]);
            if y != n {
                *likely = Some(n);
            }
        }
        for t in b.end.targets_mut() {
            // Blocks that lead on in a circle have no end.
            for _ in 0..100 {
                let Some((params, to)) = past.get(&t.block) else { break };
                let args = to.args.iter().map(|a| params.iter().position(|p| p == a).map_or(*a, |k| t.args[k])).collect();
                *t = Target { block: to.block, args };
                changed = true;
            }
        }
    }
    if changed {
        remove_unreached(f);
    }
    changed
}

/// How many operations are done on both ways, to save a branch.
const SPECULATED: usize = 2;

/// Turns a branch whose ways meet at once into a choice between values.
fn choose(f: &mut Function) -> bool {
    let ways = ways_in(f);
    let mut changed = false;
    for b in 0..f.blocks.len() {
        let End::Branch(c, yes, no, likely) = &f.blocks[b].end else { continue };
        // Where a way arrives, if it has only a few cheap operations.
        let arrives = |t: &Target| -> Option<(Target, Option<Block>)> {
            let x = &f.blocks[t.block.index()];
            let End::Jump(to) = &x.end else { return None };
            let cheap = |i: &Inst| i.op.does() == Does::Nothing && !matches!(i.op, Op::Float(..) | Op::Unary(Unary::Sqrt, _) | Op::Binary(Binary::FloatRem | Binary::FloatDiv, ..)) && i.results.iter().all(|r| !matches!(f.ty(*r), Type::I128 | Type::Vector(..)));
            let free = |i: &&Inst| !matches!(i.op, Op::Int(..) | Op::Address(..) | Op::Func(_));
            let fits = ways[t.block.index()] == 1 && x.params.is_empty() && t.block.index() != b && !x.cold && x.insts.iter().all(cheap) && x.insts.iter().filter(free).count() <= SPECULATED;
            fits.then(|| (to.clone(), Some(t.block)))
        };
        let direct = |t: &Target| (t.clone(), None);
        // The ways meet in the target of one, or behind both.
        let (y, n) = (arrives(yes), arrives(no));
        let meet = |a: &(Target, Option<Block>), b: &(Target, Option<Block>)| a.0.block == b.0.block;
        let found = [(y.clone(), n.clone()), (y, Some(direct(no))), (Some(direct(yes)), n), (Some(direct(yes)), Some(direct(no)))].into_iter().find_map(|x| {
            let (y, n) = (x.0?, x.1?);
            meet(&y, &n).then_some((y, n))
        });
        let Some(((yes, first), (no, second))) = found else { continue };
        let different: Vec<usize> = (0..yes.args.len()).filter(|k| yes.args[*k] != no.args[*k]).collect();
        let simple = different.iter().all(|k| !matches!(f.ty(yes.args[*k]), Type::I128 | Type::Vector(..) | Type::F32 | Type::F64));
        // A branch that nearly always goes one way costs less than the work of the other.
        let moved = first.is_some() || second.is_some();
        if different.len() > 2 || !simple || moved && likely.is_some() {
            continue;
        }
        let (c, at) = (*c, f.blocks[b].at);
        for x in [first, second].into_iter().flatten() {
            let insts = std::mem::take(&mut f.blocks[x.index()].insts);
            f.blocks[b].insts.extend(insts);
        }
        let mut args = yes.args.clone();
        for k in different {
            let ty = f.ty(yes.args[k]);
            f.values.push(ty);
            let v = Value(f.values.len() as u32 - 1);
            f.blocks[b].insts.push(Inst { results: vec![v], op: Op::Select(c, yes.args[k], no.args[k]), at });
            args[k] = v;
        }
        f.blocks[b].end = End::Jump(Target { block: yes.block, args });
        // How many ways lead where has changed.
        remove_unreached(f);
        changed = true;
        return changed;
    }
    changed
}

/// Removes parameters that get the same value from everywhere, and those that are equal to another one
/// of their block.
fn same_parameters(f: &mut Function) -> bool {
    let mut given: Vec<Vec<Vec<Value>>> = f.blocks.iter().map(|b| vec![Vec::new(); b.params.len()]).collect();
    for t in f.blocks.iter().flat_map(|b| b.end.targets()) {
        for (list, a) in given[t.block.index()].iter_mut().zip(&t.args) {
            list.push(*a);
        }
    }
    let mut instead: Vec<Value> = (0..f.values.len() as u32).map(Value).collect();
    let mut gone: Vec<Vec<bool>> = f.blocks.iter().map(|b| vec![false; b.params.len()]).collect();
    let mut changed = false;
    loop {
        let mut again = false;
        for b in 1..f.blocks.len() {
            let mut first: HashMap<Vec<Value>, Value> = HashMap::default();
            for (k, &p) in f.blocks[b].params.iter().enumerate() {
                if gone[b][k] {
                    continue;
                }
                let args: Vec<Value> = given[b][k].iter().map(|v| resolve(&mut instead, *v)).collect();
                let mut others = args.iter().filter(|a| **a != p);
                let one = others.next().copied().filter(|o| others.all(|x| x == o));
                // Two parameters that depend on themselves can only be compared by what comes from
                // elsewhere, which is not enough.
                let equal = if args.contains(&p) { None } else { first.get(&args).copied() };
                if let Some(v) = one.or(equal) {
                    instead[p.index()] = v;
                    gone[b][k] = true;
                    again = true;
                } else {
                    first.insert(args, p);
                }
            }
        }
        if !again {
            break;
        }
        changed = true;
    }
    if !changed {
        return false;
    }
    rename(f, &mut instead);
    remove_parameters(f, &gone);
    true
}

/// Removes parameters of blocks, and what they get.
pub fn remove_parameters(f: &mut Function, gone: &[Vec<bool>]) {
    let without = |list: &mut Vec<Value>, gone: &[bool]| {
        let mut k = 0;
        list.retain(|_| {
            k += 1;
            !gone[k - 1]
        });
    };
    for (i, b) in f.blocks.iter_mut().enumerate() {
        without(&mut b.params, &gone[i]);
        b.end.targets_mut().into_iter().for_each(|t| without(&mut t.args, &gone[t.block.index()]));
    }
}
