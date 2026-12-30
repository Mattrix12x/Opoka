//! Turns what is kept in the stack frame into values: a part of a slot that is only loaded and stored,
//! always as the same bytes, needs no memory. Where ways with different values meet, a block gets a
//! parameter. Blocks that only follow one another become one.

use crate::dominance::Dominance;
use crate::*;
use rustc_hash::FxHashMap as HashMap;

/// A part of a slot that becomes a value: the type that it has as one.
struct Cell {
    ty: Type,
    /// The blocks that load it before they store it, and those that store it.
    needed: Vec<usize>,
    stored: Vec<usize>,
}

/// Turns parts of slots into values, and removes the slots that are not needed any more. Blocks that
/// nothing leads to are removed too, and those that only one jump leads to are joined to it.
pub fn promote(f: &mut Function) {
    if !f.is_defined() {
        return;
    }
    remove_unreached(f);
    let (cells, at) = cells(f);
    if !cells.is_empty() {
        replace(f, &cells, &at);
    }
    join(f);
    remove_slots(f);
    f.renumber();
}

/// Removes the blocks that nothing leads to.
pub fn remove_unreached(f: &mut Function) -> bool {
    let ways = Dominance::new(f);
    if ways.order.len() == f.blocks.len() {
        return false;
    }
    let mut new = vec![Block(u32::MAX); f.blocks.len()];
    let mut n = 0;
    for (i, to) in new.iter_mut().enumerate() {
        if ways.reached(Block(i as u32)) {
            *to = Block(n);
            n += 1;
        }
    }
    let mut i = 0;
    f.blocks.retain(|_| {
        i += 1;
        new[i - 1].0 != u32::MAX
    });
    for b in &mut f.blocks {
        for t in b.end.targets_mut() {
            t.block = new[t.block.index()];
        }
    }
    true
}

/// Joins each block to the one before it, if only its jump leads there.
pub fn join(f: &mut Function) -> bool {
    let mut ways = vec![0u32; f.blocks.len()];
    // The first block is entered from outside.
    ways[0] = 1;
    for t in f.blocks.iter().flat_map(|b| b.end.targets()) {
        ways[t.block.index()] += 1;
    }
    let mut instead: Vec<Value> = (0..f.values.len() as u32).map(Value).collect();
    let mut joined = false;
    for b in 0..f.blocks.len() {
        while let End::Jump(t) = &f.blocks[b].end {
            let next = t.block.index();
            if ways[next] != 1 || next == b {
                break;
            }
            let args = t.args.clone();
            let empty = BlockData { params: Vec::new(), insts: Vec::new(), end: End::Unreachable, at: Loc::default(), cold: false };
            let taken = std::mem::replace(&mut f.blocks[next], empty);
            for (p, a) in taken.params.iter().zip(args) {
                instead[p.index()] = a;
            }
            let block = &mut f.blocks[b];
            block.insts.extend(taken.insts);
            (block.end, block.at) = (taken.end, taken.at);
            block.cold |= taken.cold;
            joined = true;
        }
    }
    if joined {
        rename(f, &mut instead);
        remove_unreached(f);
    }
    joined
}

/// Puts what stands for each value in its place.
pub fn rename(f: &mut Function, instead: &mut [Value]) {
    for b in &mut f.blocks {
        for i in &mut b.insts {
            i.op.uses_mut(&mut |v| *v = resolve(instead, *v));
        }
        b.end.uses_mut(&mut |v| *v = resolve(instead, *v));
    }
}

/// The slot, the offset and the type of a simple access.
fn access(op: &Op, f: &Function) -> Option<(Slot, i32, Type)> {
    match op {
        Op::Load(ty, Address { base: Base::Slot(s), offset }, a) if !a.volatile => Some((*s, *offset, *ty)),
        Op::Store(v, Address { base: Base::Slot(s), offset }, a) if !a.volatile => Some((*s, *offset, f.ty(*v))),
        _ => None,
    }
}

type Places = HashMap<(Slot, i32), usize>;

/// Which parts of which slots can become values.
fn cells(f: &Function) -> (Vec<Cell>, Places) {
    // The types with which each offset of each slot is accessed; none if its address gets away.
    let mut slots: Vec<Option<Vec<(i32, Type)>>> = vec![Some(Vec::new()); f.slots.len()];
    for v in &f.variables {
        slots[v.slot.index()] = None;
    }
    for inst in f.blocks.iter().flat_map(|b| &b.insts) {
        if let Some((s, at, ty)) = access(&inst.op, f) {
            if let Some(list) = &mut slots[s.index()]
                && !list.contains(&(at, ty)) {
                    list.push((at, ty));
                }
        } else if let Some(Address { base: Base::Slot(s), .. }) = inst.op.address() {
            slots[s.index()] = None;
        }
    }
    let mut cells = Vec::new();
    let mut places = HashMap::default();
    for (s, list) in slots.into_iter().enumerate() {
        let mut list = list.unwrap_or_default();
        list.sort_by_key(|x| x.0);
        let mut i = 0;
        while i < list.len() {
            // Everything that overlaps, directly or through others.
            let (at, first) = list[i];
            let mut end = at + first.size() as i32;
            let mut k = i + 1;
            while k < list.len() && list[k].0 < end {
                end = end.max(list[k].0 + list[k].1.size() as i32);
                k += 1;
            }
            let together = &list[i..k];
            i = k;
            if together.iter().any(|x| x.0 != at || x.1.size() != first.size()) {
                continue;
            }
            // Of several types for the same bytes, a pointer keeps what it points to, and an integer
            // can become any other.
            let ty = match together {
                [one] => one.1,
                more if more.iter().any(|x| matches!(x.1, Type::Ptr(n) if n != 0) || matches!(x.1, Type::Vector(..))) => continue,
                more if more.iter().any(|x| x.1.is_ptr()) => PTR,
                _ => Type::int(first.size() as u64).expect("a scalar type"),
            };
            places.insert((Slot(s as u32), at), cells.len());
            cells.push(Cell { ty, needed: Vec::new(), stored: Vec::new() });
        }
    }
    for (b, block) in f.blocks.iter().enumerate() {
        for inst in &block.insts {
            let Some(c) = access(&inst.op, f).and_then(|(s, at, _)| places.get(&(s, at))) else { continue };
            let cell: &mut Cell = &mut cells[*c];
            if matches!(inst.op, Op::Store(..)) {
                if cell.stored.last() != Some(&b) {
                    cell.stored.push(b);
                }
            } else if cell.stored.last() != Some(&b) && cell.needed.last() != Some(&b) {
                cell.needed.push(b);
            }
        }
    }
    (cells, places)
}

/// Writes instructions that change the type of a value, but not its bytes.
struct Bits<'f> {
    values: &'f mut Vec<Type>,
    out: &'f mut Vec<Inst>,
    at: Loc,
}

impl Bits<'_> {
    fn add(&mut self, op: Op, ty: Type) -> Value {
        self.values.push(ty);
        let v = Value(self.values.len() as u32 - 1);
        self.out.push(Inst { results: vec![v], op, at: self.at });
        v
    }
    fn change(&mut self, v: Value, to: Type) -> Value {
        let from = self.values[v.index()];
        if from == to {
            v
        } else if from.is_ptr() {
            let n = self.add(Op::Convert(Convert::PtrToInt, v, Type::I64), Type::I64);
            self.change(n, to)
        } else if to.is_ptr() {
            let n = self.change(v, Type::I64);
            self.add(Op::Convert(Convert::IntToPtr, n, to), to)
        } else {
            self.add(Op::Convert(Convert::Bits, v, to), to)
        }
    }
}

/// A parameter that a block got for a cell.
struct Join {
    block: usize,
    cell: usize,
    value: Value,
}

fn replace(f: &mut Function, cells: &[Cell], places: &Places) {
    let n = f.blocks.len();
    let order = Dominance::new(f).order;
    let mut before = vec![Vec::new(); n];
    for (b, block) in f.blocks.iter().enumerate() {
        for t in block.end.targets() {
            if !before[t.block.index()].contains(&b) {
                before[t.block.index()].push(b);
            }
        }
    }
    // For each block, the cells whose value at its start is needed there or further on.
    let mut live: Vec<Vec<usize>> = vec![Vec::new(); n];
    let (mut seen, mut stored) = (vec![usize::MAX; n], vec![usize::MAX; n]);
    for (c, cell) in cells.iter().enumerate() {
        for &b in &cell.stored {
            stored[b] = c;
        }
        let mut open = cell.needed.clone();
        while let Some(b) = open.pop() {
            if std::mem::replace(&mut seen[b], c) != c {
                live[b].push(c);
                open.extend(before[b].iter().filter(|p| stored[**p] != c));
            }
        }
    }
    let mut joins: Vec<Join> = Vec::new();
    // What stands for each value that is gone: the same number if it is still there.
    let mut instead: Vec<Value> = (0..f.values.len() as u32).map(Value).collect();
    // The value of each cell where the current block stands.
    let mut now: Vec<Option<Value>> = vec![None; cells.len()];
    // For each block, the values at its end of the cells that a block after it needs.
    let mut after: Vec<Vec<(usize, Value)>> = vec![Vec::new(); n];
    for &Block(b) in &order {
        let b = b as usize;
        now.fill(None);
        let old = std::mem::take(&mut f.blocks[b].insts);
        let mut new = Vec::with_capacity(old.len());
        for &c in &live[b] {
            let ty = cells[c].ty;
            now[c] = Some(match before[b][..] {
                // Nothing has been stored: any value will do.
                [] => zero(&mut f.values, &mut new, ty),
                [p] => after[p].iter().find(|x| x.0 == c).expect("a block that needs a value comes after one that has it").1,
                _ => {
                    f.values.push(ty);
                    let value = Value(f.values.len() as u32 - 1);
                    joins.push(Join { block: b, cell: c, value });
                    value
                }
            });
        }
        for mut inst in old {
            inst.op.uses_mut(&mut |v| *v = resolve(&mut instead, *v));
            let cell = access(&inst.op, f).and_then(|(s, at, _)| places.get(&(s, at)));
            let mut bits = Bits { values: &mut f.values, out: &mut new, at: inst.at };
            match (cell, &inst.op) {
                (Some(&c), Op::Load(ty, ..)) => {
                    let v = now[c].expect("a load finds a value");
                    let v = bits.change(v, *ty);
                    instead[inst.results[0].index()] = v;
                }
                (Some(&c), Op::Store(v, ..)) => now[c] = Some(bits.change(*v, cells[c].ty)),
                _ => new.push(inst),
            }
        }
        for t in f.blocks[b].end.targets() {
            for &c in &live[t.block.index()] {
                if !after[b].iter().any(|x| x.0 == c) {
                    // A cell that is needed there, and has no value here, was never stored on this way.
                    let v = now[c].unwrap_or_else(|| zero(&mut f.values, &mut new, cells[c].ty));
                    now[c] = Some(v);
                    after[b].push((c, v));
                }
            }
        }
        f.blocks[b].insts = new;
    }
    instead.resize(f.values.len(), Value(u32::MAX));
    for (i, v) in instead.iter_mut().enumerate() {
        if v.0 == u32::MAX {
            *v = Value(i as u32);
        }
    }
    // A parameter that gets the same value from everywhere, or itself, is that value.
    let given = |j: &Join| before[j.block].iter().map(|p| after[*p].iter().find(|x| x.0 == j.cell).expect("each way has a value").1).collect::<Vec<_>>();
    let mut open: Vec<(Join, Vec<Value>)> = joins.into_iter().map(|j| { let g = given(&j); (j, g) }).collect();
    loop {
        let count = open.len();
        open.retain(|(j, given)| {
            let mut one = None;
            for v in given {
                let v = resolve(&mut instead, *v);
                if v != j.value && one.replace(v).is_some_and(|o| o != v) {
                    return true;
                }
            }
            instead[j.value.index()] = one.expect("a way from the entry has another value");
            false
        });
        if open.len() == count {
            break;
        }
    }
    for (j, _) in &open {
        f.blocks[j.block].params.push(j.value);
        for &p in &before[j.block] {
            let v = after[p].iter().find(|x| x.0 == j.cell).expect("each way has a value").1;
            for t in f.blocks[p].end.targets_mut() {
                if t.block.index() == j.block {
                    t.args.push(v);
                }
            }
        }
    }
    rename(f, &mut instead);
}

fn zero(values: &mut Vec<Type>, out: &mut Vec<Inst>, ty: Type) -> Value {
    let mut bits = Bits { values, out, at: Loc::default() };
    match ty {
        Type::F32 | Type::F64 => bits.add(Op::Float(ty, 0), ty),
        Type::Vector(l, n) => {
            let one = match l.of() {
                t @ (Type::F32 | Type::F64) => bits.add(Op::Float(t, 0), t),
                t => bits.add(Op::Int(t, 0), t),
            };
            bits.add(Op::Splat(one, n), ty)
        }
        _ => bits.add(Op::Int(ty, 0), ty),
    }
}

/// What stands for a value, through all replacements.
pub fn resolve(instead: &mut [Value], v: Value) -> Value {
    let mut end = v;
    while let Some(next) = instead.get(end.index()).filter(|n| **n != end && n.0 != u32::MAX) {
        end = *next;
    }
    // The next time, the way is short.
    let mut v = v;
    while v != end {
        v = std::mem::replace(&mut instead[v.index()], end);
    }
    end
}

/// Removes the slots that nothing uses.
pub fn remove_slots(f: &mut Function) {
    let mut used = vec![false; f.slots.len()];
    let slot = |op: &Op| match op.address() {
        Some(Address { base: Base::Slot(s), .. }) => Some(s.index()),
        _ => None,
    };
    for i in f.blocks.iter().flat_map(|b| &b.insts) {
        if let Some(s) = slot(&i.op) {
            used[s] = true;
        }
    }
    // A variable that nothing reads or writes any more has no place to look at.
    f.variables.retain(|v| used[v.slot.index()]);
    let mut new = Vec::with_capacity(used.len());
    let mut n = 0;
    for u in &used {
        new.push(Slot(n));
        n += *u as u32;
    }
    f.variables.iter_mut().for_each(|v| v.slot = new[v.slot.index()]);
    let mut keep = used.iter();
    f.slots.retain(|_| *keep.next().expect("one per slot"));
    for i in f.blocks.iter_mut().flat_map(|b| &mut b.insts) {
        if let Some(Address { base: Base::Slot(s), .. }) = i.op.address_mut() {
            *s = new[s.index()];
        }
    }
}
