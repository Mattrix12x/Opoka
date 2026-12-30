//! Leads ways whose outcome is known past the test. Where a block tests something that one of the ways
//! into it has already decided, that way gets its own copy of the block, without the test.

use crate::loops::Loops;
use opoka_lir::dominance::Dominance;
use opoka_lir::fold::{self, Bits};
use opoka_lir::*;
use rustc_hash::FxHashMap as HashMap;

/// How many operations a block may have that is copied.
const COPIED: usize = 12;

/// Threads ways through blocks that test what is known.
pub fn thread(f: &mut Function) {
    let ways = Dominance::new(f);
    let loops = Loops::new(f, &ways);
    let mut constants: HashMap<Value, Bits> = HashMap::default();
    for x in f.blocks.iter().flat_map(|b| &b.insts) {
        if let Op::Int(_, n) = x.op {
            constants.insert(x.results[0], n);
        }
    }
    let mut changed = false;
    for b in 1..f.blocks.len() {
        let block = &f.blocks[b];
        let free = |i: &&Inst| !matches!(i.op, Op::Int(..) | Op::Address(..) | Op::Func(_));
        // The first block of a loop would no longer be the only way in.
        if !matches!(block.end, End::Branch(..) | End::Switch(..)) || loops.is_header(Block(b as u32)) || block.insts.iter().filter(free).count() > COPIED || block.insts.iter().any(|i| matches!(i.op, Op::Asm(_))) {
            continue;
        }
        // The ways in that decide where the block goes: the block before, which of its targets, and where to.
        let mut decided: Vec<(usize, usize, usize)> = Vec::new();
        for (p, before) in f.blocks.iter().enumerate() {
            if p == b {
                continue;
            }
            for (k, t) in before.end.targets().into_iter().enumerate() {
                if t.block.index() == b
                    && let Some(to) = outcome(f, b, t, &known_on(&before.end, k), &constants) {
                        decided.push((p, k, to));
                    }
            }
        }
        if decided.is_empty() {
            continue;
        }
        share(f, &[b]);
        for (p, k, to) in decided {
            let copy = copy_block(f, b, p, k);
            let end = &mut f.blocks[copy].end;
            *end = End::Jump(end.targets()[to].clone());
            *f.blocks[p].end.targets_mut().swap_remove(k) = Block(copy as u32).into();
        }
        changed = true;
    }
    if changed {
        promote(f);
    }
}

/// What the end of a block says about a value if it goes one way.
fn known_on(end: &End, way: usize) -> Option<(Value, Bits)> {
    match end {
        // That a condition is not 0 is all that a branch says; which number it is, only comparisons do.
        End::Branch(c, yes, no, _) if yes.block != no.block && way == 1 => Some((*c, 0)),
        End::Switch(v, cases, other) => cases.get(way).filter(|c| other.block != c.1.block && cases.iter().filter(|d| d.1.block == c.1.block).count() == 1).map(|c| (*v, c.0)),
        _ => None,
    }
}

/// Which way a block goes when it is entered in one way, if that is known.
fn outcome(f: &Function, b: usize, t: &Target, known: &Option<(Value, Bits)>, constants: &HashMap<Value, Bits>) -> Option<usize> {
    let mut here: HashMap<Value, Bits> = known.iter().copied().collect();
    let of = |here: &HashMap<Value, Bits>, v: Value| here.get(&v).or_else(|| constants.get(&v)).copied();
    for (p, a) in f.blocks[b].params.iter().zip(&t.args) {
        if let Some(n) = of(&here, *a) {
            here.insert(*p, n);
        }
    }
    if here.is_empty() {
        return None;
    }
    for x in &f.blocks[b].insts {
        if x.op.does() == Does::Nothing
            && let Some((n, more)) = fold::evaluate(&x.op, |v| f.ty(v), |v| of(&here, v)) {
                here.insert(x.results[0], n);
                if let Some(m) = more {
                    here.insert(x.results[1], m);
                }
            }
    }
    match &f.blocks[b].end {
        End::Branch(c, ..) => of(&here, *c).map(|c| (c == 0) as usize),
        End::Switch(v, cases, _) => of(&here, *v).map(|n| cases.iter().position(|c| c.0 == n).unwrap_or(cases.len())),
        _ => None,
    }
}

/// Keeps the values that blocks define and other blocks use in slots, so that the blocks can be
/// copied. `promote` makes values of them again.
pub fn share(f: &mut Function, region: &[usize]) {
    let mut inside = vec![false; f.blocks.len()];
    region.iter().for_each(|b| inside[*b] = true);
    let mut slot: HashMap<Value, Option<Slot>> = HashMap::default();
    for &b in region {
        let block = &f.blocks[b];
        slot.extend(block.params.iter().chain(block.insts.iter().flat_map(|x| &x.results)).map(|v| (*v, None)));
    }
    let access = |ty: Type| Access::aligned(ty.size().min(16).next_power_of_two());
    for b in (0..f.blocks.len()).filter(|b| !inside[*b]) {
        let mut needed: Vec<Value> = Vec::new();
        let mut see = |v: Value| if slot.contains_key(&v) && !needed.contains(&v) { needed.push(v) };
        f.blocks[b].insts.iter().for_each(|x| x.op.uses(&mut see));
        f.blocks[b].end.uses(&mut see);
        let mut loads = Vec::new();
        let mut new = HashMap::default();
        for v in needed {
            let ty = f.ty(v);
            let s = slot.get_mut(&v).expect("it is defined there");
            let s = *s.get_or_insert_with(|| {
                f.slots.push(SlotData { size: ty.size(), align: access(ty).align });
                Slot(f.slots.len() as u32 - 1)
            });
            f.values.push(ty);
            let w = Value(f.values.len() as u32 - 1);
            loads.push(Inst { results: vec![w], op: Op::Load(ty, s.into(), access(ty)), at: Loc::default() });
            new.insert(v, w);
        }
        if loads.is_empty() {
            continue;
        }
        let block = &mut f.blocks[b];
        let mut put = |v: &mut Value| if let Some(w) = new.get(v) { *v = *w };
        block.insts.iter_mut().for_each(|x| x.op.uses_mut(&mut put));
        block.end.uses_mut(&mut put);
        block.insts.splice(0..0, loads);
    }
    for &b in region {
        let old = std::mem::take(&mut f.blocks[b].insts);
        let mut out = Vec::with_capacity(old.len());
        let keep = |v: Value, at: Loc, out: &mut Vec<Inst>| {
            if let Some(Some(s)) = slot.get(&v) {
                out.push(Inst { results: Vec::new(), op: Op::Store(v, (*s).into(), access(f.values[v.index()])), at });
            }
        };
        f.blocks[b].params.iter().for_each(|p| keep(*p, Loc::default(), &mut out));
        for x in old {
            let (results, at) = (x.results.clone(), x.at);
            out.push(x);
            results.iter().for_each(|r| keep(*r, at, &mut out));
        }
        f.blocks[b].insts = out;
    }
}

/// Copies a block for one of the ways into it: what that way hands over takes the place of the
/// parameters. The answer is the copy.
fn copy_block(f: &mut Function, b: usize, from: usize, way: usize) -> usize {
    let args = f.blocks[from].end.targets()[way].args.clone();
    let mut new: HashMap<Value, Value> = f.blocks[b].params.iter().copied().zip(args).collect();
    let mut copy = f.blocks[b].clone();
    copy.params.clear();
    rename_copy(f, &mut copy, &mut new);
    f.blocks.push(copy);
    f.blocks.len() - 1
}

/// Gives the values that a copied block defines new numbers, and puts those of `new` in the place of
/// old ones.
pub fn rename_copy(f: &mut Function, copy: &mut BlockData, new: &mut HashMap<Value, Value>) {
    for x in &mut copy.insts {
        x.op.uses_mut(&mut |v| *v = *new.get(v).unwrap_or(v));
        for r in &mut x.results {
            f.values.push(f.values[r.index()]);
            let v = Value(f.values.len() as u32 - 1);
            new.insert(*r, v);
            *r = v;
        }
    }
    copy.end.uses_mut(&mut |v| *v = *new.get(v).unwrap_or(v));
}
