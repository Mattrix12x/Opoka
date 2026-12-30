//! Removes accesses to memory that are not needed: loads of what is known, and stores that nobody reads.
//!
//! A cell is an address and a type with which it is accessed. At each load of a cell, its value is known
//! if on every way there it has been loaded or stored, and nothing has written over it since. Where only
//! rare ways, or the first way into a loop, do not know it, it is loaded there instead. Known values go
//! through a slot, and `promote` turns that into values and parameters of blocks.

use crate::alias::{Alias, Place, Summary};
use crate::loops::Loops;
use opoka_lir::dominance::Dominance;
use opoka_lir::*;
use rustc_hash::FxHashMap as HashMap;

/// How many cells of a function are looked at.
const CELLS: usize = 400;

#[derive(Clone, Copy, PartialEq)]
enum State {
    /// Nothing has happened to it in the block.
    Same,
    Known,
    Lost,
}

struct Cell {
    at: Address,
    ty: Type,
    /// What all accesses say about its alignment.
    align: u32,
}

/// What happens to memory in a block: the instructions that use it.
fn uses_memory(op: &Op) -> bool {
    matches!(op, Op::Load(..) | Op::Store(..) | Op::Copy { .. } | Op::Fill { .. } | Op::AtomicLoad(..) | Op::AtomicStore(..) | Op::AtomicUpdate(..) | Op::AtomicExchange(..) | Op::Fence(..) | Op::Asm(_) | Op::Call(..))
}

/// Where each value is defined: its block, and behind how many instructions.
fn homes(f: &Function) -> Vec<Spot> {
    let mut home = vec![(0, 0); f.values.len()];
    for (b, block) in f.blocks.iter().enumerate() {
        block.params.iter().for_each(|p| home[p.index()] = (b, 0));
        for (i, x) in block.insts.iter().enumerate() {
            x.results.iter().for_each(|r| home[r.index()] = (b, i + 1));
        }
    }
    home
}

/// The cell that a simple access is about.
fn cell_of(f: &Function, op: &Op) -> Option<(Address, Type, u32)> {
    match op {
        Op::Load(ty, a, how) if !how.volatile => Some((*a, *ty, how.align)),
        Op::Store(v, a, how) if !how.volatile => Some((*a, f.ty(*v), how.align)),
        _ => None,
    }
}

/// A block, and an instruction in it or one of the ways out of it.
type Spot = (usize, usize);

/// A load that is added: where from, as what, how it is aligned, and which slot gets the value.
type Added = (Address, Type, u32, Slot);

/// Changes that are made when all are known.
#[derive(Default)]
struct Edits {
    /// Loads that take their value from a slot.
    replaced: HashMap<Spot, Slot>,
    /// Slots that get a value behind an instruction.
    kept: HashMap<Spot, Vec<(Slot, Value)>>,
    /// Loads on the way from one block to another.
    loaded: HashMap<Spot, Vec<Added>>,
}

/// Removes loads and stores that are not needed.
pub fn memory(f: &mut Function, m: &Module, summaries: &[Option<Summary>]) {
    allocations(f, m, summaries);
    constants(f, m, summaries);
    pieces(f, m, summaries);
    if loads(f, m, summaries) {
        promote(f);
    }
    stores(f, m, summaries);
}

/// The largest allocation that is moved into the stack frame, and how many bytes of a frame they get.
const MOVED: u128 = 1024;
const MOVED_TOGETHER: u32 = 16384;

/// Moves allocations into the stack frame: those of a fixed size that nobody else can know. A pointer to
/// one is only used under its own name, never as one of several, so that in a loop the memory of one
/// round is out of reach in the next.
fn allocations(f: &mut Function, m: &Module, summaries: &[Option<Summary>]) {
    // Only where C has its library do these names mean what they say.
    if !m.target.hosted() {
        return;
    }
    let named = |g: Func, name: &str| {
        let g = &m.functions[g.index()];
        g.linkage == Linkage::Import && g.signature.c && g.name == name
    };
    let mut sizes: HashMap<Value, u128> = HashMap::default();
    for x in f.blocks.iter().flat_map(|b| &b.insts) {
        if let Op::Int(_, n) = x.op {
            sizes.insert(x.results[0], n);
        }
    }
    // The pointers that `malloc` gives, with the bytes behind them.
    let mut found: Vec<(Value, u32)> = Vec::new();
    for x in f.blocks.iter().flat_map(|b| &b.insts) {
        if let Op::Call(Callee::Known(g), args) = &x.op
            && named(*g, "malloc")
            && let Some(n) = sizes.get(&args[0]).filter(|n| **n <= MOVED) {
                found.push((x.results[0], *n as u32));
            }
    }
    if found.is_empty() {
        return;
    }
    let mut used: u32 = f.slots.iter().map(|s| s.size).sum();
    found.retain(|x| {
        used += x.1;
        used <= MOVED_TOGETHER
    });
    // Pointers that are made of it by adding something.
    let mut of: HashMap<Value, Value> = found.iter().map(|x| (x.0, x.0)).collect();
    let ways = Dominance::new(f);
    let mut bad: Vec<Value> = Vec::new();
    for b in &ways.order {
        for x in &f.blocks[b.index()].insts {
            let root = |v: &Value| of.get(v).copied();
            match &x.op {
                Op::Address(Address { base: Base::Value(p), .. }) | Op::Offset(p, ..) => {
                    if let Some(r) = root(p) {
                        of.insert(x.results[0], r);
                    }
                }
                // Reading and writing there is what it is for.
                Op::Load(..) | Op::AtomicLoad(..) => {}
                Op::Store(v, ..) | Op::AtomicStore(v, ..) | Op::AtomicUpdate(_, _, v, _) => bad.extend(root(v)),
                Op::Copy { .. } | Op::Fill { .. } => {}
                Op::Compare(Compare::Equal | Compare::NotEqual, p, n) if sizes.get(n) == Some(&0) && f.ty(*p).is_ptr() => {}
                Op::Call(Callee::Known(g), args) if named(*g, "free") => {
                    // Only the start of the memory can be given back.
                    bad.extend(args.iter().filter(|a| root(a) != Some(**a)).filter_map(root));
                }
                op => op.uses(&mut |v| bad.extend(root(&v))),
            }
        }
        f.blocks[b.index()].end.uses(&mut |v| bad.extend(of.get(&v)));
    }
    let _ = summaries;
    found.retain(|x| !bad.contains(&x.0));
    let slots: HashMap<Value, Slot> = found.iter().map(|(v, n)| {
        // `malloc` gives memory for every type.
        f.slots.push(SlotData { size: *n, align: 16 });
        (*v, Slot(f.slots.len() as u32 - 1))
    }).collect();
    for b in &mut f.blocks {
        b.insts.retain(|x| !matches!(&x.op, Op::Call(Callee::Known(g), args) if named(*g, "free") && slots.contains_key(&args[0])));
        for x in &mut b.insts {
            if let Some(s) = x.results.first().and_then(|r| slots.get(r)) {
                x.op = Op::Address((*s).into());
            }
        }
    }
}

/// Uses data in the place of a slot that is only a copy of it, as when a program looks something up in a
/// constant array.
fn constants(f: &mut Function, m: &Module, summaries: &[Option<Summary>]) {
    let mut ops: Vec<Option<&Op>> = vec![None; f.values.len()];
    for x in f.blocks.iter().flat_map(|b| &b.insts) {
        x.results.iter().for_each(|r| ops[r.index()] = Some(&x.op));
    }
    let place = |v: Value| if let Some(Op::Address(a)) = ops[v.index()] { Some(*a) } else { None };
    // The slot, the data and where in it, and the copy.
    let mut found: Vec<(Slot, DataId, i32, Spot)> = Vec::new();
    for (b, block) in f.blocks.iter().enumerate() {
        for (i, x) in block.insts.iter().enumerate() {
            let Op::Copy { to, from, bytes, .. } = &x.op else { continue };
            if let (Some(Address { base: Base::Slot(s), offset: 0 }), Some(Address { base: Base::Data(d), offset }), Some(Op::Int(_, n))) = (place(*to), place(*from), ops[bytes.index()]) {
                let (slot, data) = (&f.slots[s.index()], &m.data[d.index()]);
                let same = *n == slot.size as u128 && offset >= 0 && offset as u64 + *n as u64 <= data.bytes.len() as u64;
                if same && !data.writable && data.linkage != Linkage::Import && data.align >= slot.align && (offset as u32).is_multiple_of(slot.align.max(1)) {
                    found.push((s, d, offset, (b, i)));
                }
            }
        }
    }
    if found.is_empty() {
        return;
    }
    let alias = Alias::new(f, m, summaries);
    let writes = |s: Slot, but: Spot| {
        let all = Place { at: s.into(), bytes: Some(f.slots[s.index()].size) };
        f.blocks.iter().enumerate().any(|(b, block)| block.insts.iter().enumerate().any(|(i, x)| (b, i) != but && uses_memory(&x.op) && alias.touches(&x.op, all).1))
    };
    found.retain(|x| !alias.is_shared(x.0) && !writes(x.0, x.3));
    let mut gone: Vec<Spot> = found.iter().map(|x| x.3).collect();
    gone.sort_unstable();
    for (b, i) in gone.into_iter().rev() {
        f.blocks[b].insts.remove(i);
    }
    for a in f.blocks.iter_mut().flat_map(|b| &mut b.insts).filter_map(|x| x.op.address_mut()) {
        if let Base::Slot(s) = a.base
            && let Some(x) = found.iter().find(|x| x.0 == s) {
                *a = Address { base: Base::Data(x.1), offset: a.offset + x.2 };
            }
    }
}

/// What is known about a byte of a slot.
#[derive(Clone, Copy, PartialEq)]
enum Byte {
    Unknown,
    Number(u8),
    /// A byte of a value, counted from its lowest one.
    Of(Value, u32),
}

/// The largest slot whose bytes are followed, and of how many values a load is put together.
const FOLLOWED: u32 = 256;
const PIECES: usize = 2;

/// Puts together what a load gives if all its bytes were stored before in the same block, but in other
/// pieces, as when the fields of a struct are written one by one and then the struct is moved.
fn pieces(f: &mut Function, m: &Module, summaries: &[Option<Summary>]) {
    // Slots of which only simple loads and stores know have bytes that nothing ever writes, such as those
    // between fields. They hold something that nobody knows, and 0 is as good as anything else.
    let mut written: Vec<Vec<bool>> = f.slots.iter().map(|s| vec![s.size > FOLLOWED; s.size.min(FOLLOWED) as usize]).collect();
    for x in f.blocks.iter().flat_map(|b| &b.insts) {
        match &x.op {
            Op::Store(v, Address { base: Base::Slot(s), offset }, how) if !how.volatile => {
                (0..f.ty(*v).size() as usize).for_each(|k| if let Some(w) = written[s.index()].get_mut(*offset as usize + k) { *w = true });
            }
            Op::Load(_, Address { base: Base::Slot(_), .. }, how) if !how.volatile => {}
            op => if let Some(Address { base: Base::Slot(s), .. }) = op.address() {
                written[s.index()].fill(true);
            }
        }
    }
    let mut numbers: HashMap<Value, u128> = HashMap::default();
    for x in f.blocks.iter().flat_map(|b| &b.insts) {
        if let Op::Int(_, n) = x.op {
            numbers.insert(x.results[0], n);
        } else if let Op::Float(_, n) = x.op {
            numbers.insert(x.results[0], n as u128);
        }
    }
    // The loads that are put together, with their bytes.
    let mut found: Vec<(Spot, Vec<Byte>)> = Vec::new();
    {
        let alias = Alias::new(f, m, summaries);
        for (b, block) in f.blocks.iter().enumerate() {
            let mut known: HashMap<Slot, Vec<Byte>> = HashMap::default();
            for (i, x) in block.insts.iter().enumerate().filter(|x| uses_memory(&x.1.op)) {
                match cell_of(f, &x.op) {
                    Some((Address { base: Base::Slot(s), offset }, ty, _)) if f.slots[s.index()].size <= FOLLOWED => {
                        let (from, n) = (offset as usize, ty.size() as usize);
                        let bytes = known.entry(s).or_insert_with(|| written[s.index()].iter().map(|w| if *w { Byte::Unknown } else { Byte::Number(0) }).collect());
                        if let Op::Store(v, ..) = &x.op {
                            for (k, byte) in bytes[from..from + n].iter_mut().enumerate() {
                                *byte = match numbers.get(v) {
                                    Some(n) => Byte::Number((n >> (8 * k)) as u8),
                                    None if ty.is_int() => Byte::Of(*v, k as u32),
                                    None => Byte::Unknown,
                                };
                            }
                        } else if !bytes[from..from + n].contains(&Byte::Unknown) {
                            found.push(((b, i), bytes[from..from + n].to_vec()));
                        }
                    }
                    _ => known.retain(|s, bytes| {
                        // What writes to it leaves nothing known, except that some bytes are never written.
                        let all = Place { at: (*s).into(), bytes: Some(bytes.len() as u32) };
                        !alias.touches(&x.op, all).1
                    }),
                }
            }
        }
    }
    for ((b, i), bytes) in found.into_iter().rev() {
        let (ty, at) = (f.ty(f.blocks[b].insts[i].results[0]), f.blocks[b].insts[i].at);
        let number = bytes.iter().enumerate().fold(0u128, |n, (k, b)| if let Byte::Number(x) = b { n | (*x as u128) << (8 * k) } else { n });
        // Runs of bytes of one value: which one, its first byte, how many, and where they go.
        let mut runs: Vec<(Value, u32, u32, u32)> = Vec::new();
        for (k, byte) in bytes.iter().enumerate() {
            let Byte::Of(v, of) = *byte else { continue };
            match runs.last_mut() {
                Some(r) if r.0 == v && r.1 + r.2 == of && r.3 + r.2 == k as u32 => r.2 += 1,
                _ => runs.push((v, of, 1, k as u32)),
            }
        }
        if runs.is_empty() {
            let op = match ty {
                Type::F32 | Type::F64 => Op::Float(ty, number as u64),
                Type::Vector(..) => continue,
                Type::Ptr(_) if number != 0 => continue,
                _ => Op::Int(ty, number),
            };
            f.blocks[b].insts[i].op = op;
            continue;
        }
        if runs.len() > PIECES || !ty.is_int() || runs.iter().any(|r| f.ty(r.0) == Type::I128) || ty == Type::I128 {
            continue;
        }
        let mut new: Vec<Inst> = Vec::new();
        let mut add = |f: &mut Function, op: Op, ty: Type| {
            f.values.push(ty);
            let v = Value(f.values.len() as u32 - 1);
            new.push(Inst { results: vec![v], op, at });
            v
        };
        let mut sum = add(f, Op::Int(ty, number), ty);
        for (v, first, count, to) in runs {
            let from = f.ty(v);
            let mut x = v;
            if first > 0 {
                let by = add(f, Op::Int(from, 8 * first as u128), from);
                x = add(f, Op::Binary(Binary::ShrUnsigned, x, by), from);
            }
            if from.size() > ty.size() {
                x = add(f, Op::Convert(Convert::Reduce, x, ty), ty);
            } else if from.size() < ty.size() {
                x = add(f, Op::Convert(Convert::ExtendUnsigned, x, ty), ty);
            }
            if count < ty.size() {
                let only = add(f, Op::Int(ty, (1 << (8 * count)) - 1), ty);
                x = add(f, Op::Binary(Binary::And, x, only), ty);
            }
            if to > 0 {
                let by = add(f, Op::Int(ty, 8 * to as u128), ty);
                x = add(f, Op::Binary(Binary::Shl, x, by), ty);
            }
            sum = add(f, Op::Binary(Binary::Or, sum, x), ty);
        }
        // `simplify` puts the sum in the place of this.
        f.blocks[b].insts[i].op = Op::Binary(Binary::Or, sum, sum);
        f.blocks[b].insts.splice(i..i, new);
    }
}

fn loads(f: &mut Function, m: &Module, summaries: &[Option<Summary>]) -> bool {
    let mut cells: Vec<Cell> = Vec::new();
    let mut number: HashMap<(Address, Type), usize> = HashMap::default();
    for x in f.blocks.iter().flat_map(|b| &b.insts) {
        if let Some((at, ty, align)) = cell_of(f, &x.op) {
            let n = *number.entry((at, ty)).or_insert(cells.len());
            if n == cells.len() {
                cells.push(Cell { at, ty, align });
            }
            cells[n].align = cells[n].align.min(align);
        }
    }
    cells.truncate(CELLS);
    let home = homes(f);
    let used: Vec<Vec<usize>> = f.blocks.iter().map(|b| (0..b.insts.len()).filter(|i| uses_memory(&b.insts[*i].op)).collect()).collect();
    let ways = Dominance::new(f);
    let loops = Loops::new(f, &ways);
    // The ways into each block: from where, and which target it is.
    let mut before: Vec<Vec<Spot>> = vec![Vec::new(); f.blocks.len()];
    for b in &ways.order {
        f.blocks[b.index()].end.targets().iter().enumerate().for_each(|(k, t)| before[t.block.index()].push((b.index(), k)));
    }
    let mut edits = Edits::default();
    let mut slots: Vec<SlotData> = Vec::new();
    {
        let alias = Alias::new(f, m, summaries);
        for c in &cells {
            let slot = Slot((f.slots.len() + slots.len()) as u32);
            if cell(f, &alias, c, slot, &home, &used, &ways, &loops, &before, &mut edits) {
                slots.push(SlotData { size: c.ty.size(), align: c.ty.size().min(16).next_power_of_two() });
            }
        }
    }
    if slots.is_empty() {
        return false;
    }
    f.slots.extend(slots);
    apply(f, edits);
    true
}

/// Finds the loads of one cell whose value is known. The answer says whether there are any.
#[allow(clippy::too_many_arguments)]
fn cell(f: &Function, alias: &Alias, c: &Cell, slot: Slot, home: &[Spot], used: &[Vec<usize>], ways: &Dominance, loops: &Loops, before: &[Vec<Spot>], edits: &mut Edits) -> bool {
    let n = f.blocks.len();
    let place = Place { at: c.at, bytes: Some(c.ty.size()) };
    let base = if let Base::Value(v) = c.at.base { Some(home[v.index()]) } else { None };
    // What each block does to it, its first load if that needs a value from before, loads whose value is
    // known inside the block, and where a value comes from.
    let mut out = vec![State::Same; n];
    let mut first: Vec<Option<usize>> = vec![None; n];
    let (mut inside, mut sources): (Vec<Spot>, Vec<Spot>) = (Vec::new(), Vec::new());
    for b in &ways.order {
        let b = b.index();
        let mut state = State::Same;
        let defined = base.filter(|h| h.0 == b).map(|h| h.1);
        if defined == Some(0) {
            state = State::Lost;
        }
        for &i in &used[b] {
            if defined.is_some_and(|d| i < d) {
                continue;
            }
            // Before its base there is no such cell.
            if defined.is_some() && state == State::Same {
                state = State::Lost;
            }
            let op = &f.blocks[b].insts[i].op;
            if cell_of(f, op).is_some_and(|x| (x.0, x.1) == (c.at, c.ty)) {
                match (op, state) {
                    (Op::Load(..), State::Known) => inside.push((b, i)),
                    (Op::Load(..), State::Same) => first[b] = Some(i),
                    _ => sources.push((b, i)),
                }
                state = State::Known;
            } else if state != State::Lost && alias.touches(op, place).1 {
                state = State::Lost;
            }
        }
        if defined.is_some() && state == State::Same {
            state = State::Lost;
        }
        out[b] = state;
    }
    if inside.is_empty() && first.iter().all(Option::is_none) {
        return false;
    }
    let cold = |b: usize| f.blocks[b].cold;
    // Blocks that run often and need the value from before.
    let mut wanted: Vec<bool> = (0..n).map(|b| first[b].is_some() && !cold(b)).collect();
    let mut again = true;
    while std::mem::take(&mut again) {
        for b in ways.order.iter().rev().map(|b| b.index()) {
            if !wanted[b] && out[b] == State::Same && !cold(b) && f.blocks[b].end.targets().iter().any(|t| wanted[t.block.index()]) {
                wanted[b] = true;
                again = true;
            }
        }
    }
    // Where it can be loaded so that it is known behind: on rare ways to where it is needed often, and
    // on the ways into loops.
    let readable = alias.readable(c.at, c.ty.size());
    let can_load = |p: usize, b: usize| {
        readable && base.is_none_or(|h| ways.dominates(Block(h.0 as u32), Block(p as u32))) && (cold(p) && !cold(b) || loops.is_header(Block(b as u32)) && !ways.dominates(Block(b as u32), Block(p as u32)))
    };
    // Starts with the best that can be, and takes away what is not so.
    let mut known: Vec<bool> = (0..n).map(|b| b != 0).collect();
    let leaves = |known: &[bool], b: usize| match out[b] {
        State::Known => true,
        State::Lost => false,
        State::Same => known[b],
    };
    let mut again = true;
    while std::mem::take(&mut again) {
        for b in ways.order.iter().map(|b| b.index()) {
            if known[b] && !before[b].iter().all(|w| leaves(&known, w.0) || can_load(w.0, b) && wanted[b]) {
                known[b] = false;
                again = true;
            }
        }
    }
    let through: Vec<Spot> = (0..n).filter(|b| known[*b]).filter_map(|b| first[b].map(|i| (b, i))).collect();
    if inside.is_empty() && through.is_empty() {
        return false;
    }
    for b in (0..n).filter(|b| known[*b] && wanted[*b]) {
        for &(p, k) in before[b].iter().filter(|w| !leaves(&known, w.0)) {
            edits.loaded.entry((p, k)).or_default().push((c.at, c.ty, c.align, slot));
        }
    }
    // A first load whose value is not known is where it becomes known.
    sources.extend((0..n).filter(|b| !known[*b]).filter_map(|b| first[b].map(|i| (b, i))));
    for (b, i) in sources {
        let x = &f.blocks[b].insts[i];
        let v = if let Op::Store(v, ..) = x.op { v } else { x.results[0] };
        edits.kept.entry((b, i)).or_default().push((slot, v));
    }
    inside.into_iter().chain(through).for_each(|x| {
        edits.replaced.insert(x, slot);
    });
    true
}

fn apply(f: &mut Function, mut edits: Edits) {
    let access = |ty: Type| Access::aligned(ty.size().min(16).next_power_of_two());
    for b in 0..f.blocks.len() {
        let old = std::mem::take(&mut f.blocks[b].insts);
        let mut new = Vec::with_capacity(old.len());
        for (i, mut x) in old.into_iter().enumerate() {
            if let Some(s) = edits.replaced.get(&(b, i)) {
                let ty = f.values[x.results[0].index()];
                x.op = Op::Load(ty, (*s).into(), access(ty));
            }
            let at = x.at;
            new.push(x);
            for (s, v) in edits.kept.remove(&(b, i)).unwrap_or_default() {
                new.push(Inst { results: Vec::new(), op: Op::Store(v, s.into(), access(f.values[v.index()])), at });
            }
        }
        f.blocks[b].insts = new;
    }
    let mut loaded: Vec<_> = edits.loaded.into_iter().collect();
    loaded.sort_by_key(|x| x.0);
    for ((p, k), list) in loaded {
        let at = f.blocks[p].at;
        let mut insts = Vec::new();
        for (a, ty, align, s) in list {
            f.values.push(ty);
            let v = Value(f.values.len() as u32 - 1);
            insts.push(Inst { results: vec![v], op: Op::Load(ty, a, Access::aligned(align)), at });
            insts.push(Inst { results: Vec::new(), op: Op::Store(v, s.into(), access(ty)), at });
        }
        on_way(f, p, k, insts);
    }
}

/// Puts instructions on one way out of a block.
pub fn on_way(f: &mut Function, p: usize, k: usize, insts: Vec<Inst>) {
    if f.blocks[p].end.targets().len() == 1 {
        f.blocks[p].insts.extend(insts);
        return;
    }
    let (at, new) = (f.blocks[p].at, Block(f.blocks.len() as u32));
    let old = std::mem::replace(f.blocks[p].end.targets_mut().swap_remove(k), new.into());
    let cold = f.blocks[p].cold || f.blocks[old.block.index()].cold;
    f.blocks.push(BlockData { params: Vec::new(), insts, end: End::Jump(old), at, cold });
}

/// Removes stores to memory that is written again, or is gone, before anything reads it.
fn stores(f: &mut Function, m: &Module, summaries: &[Option<Summary>]) {
    let mut cells: Vec<(Address, u32)> = Vec::new();
    for x in f.blocks.iter().flat_map(|b| &b.insts) {
        if let Op::Store(v, a, how) = &x.op
            && !how.volatile {
                let c = (*a, f.ty(*v).size());
                if !cells.contains(&c) && cells.len() < CELLS {
                    cells.push(c);
                }
            }
    }
    if cells.is_empty() {
        return;
    }
    let home = homes(f);
    let used: Vec<Vec<usize>> = f.blocks.iter().map(|b| (0..b.insts.len()).filter(|i| uses_memory(&b.insts[*i].op)).collect()).collect();
    let ways = Dominance::new(f);
    let mut gone: Vec<Spot> = Vec::new();
    {
        let alias = Alias::new(f, m, summaries);
        for (at, bytes) in cells {
            let place = Place { at, bytes: Some(bytes) };
            let base = if let Base::Value(v) = at.base { Some(home[v.index()]) } else { None };
            // From the end of a block to its start: whether something may read it later. `found` gets the
            // stores that nothing reads.
            let through = |b: usize, mut read: bool, found: &mut Vec<Spot>| {
                for &i in used[b].iter().rev() {
                    // Before its base is defined, another place has this address.
                    if base.is_some_and(|h| h.0 == b && i < h.1) {
                        read = true;
                        break;
                    }
                    let op = &f.blocks[b].insts[i].op;
                    if let Op::Store(v, a, how) = op
                        && a.base == at.base && !how.volatile {
                            let (from, to) = (a.offset as i64, a.offset as i64 + f.ty(*v).size() as i64);
                            if from <= at.offset as i64 && to >= at.offset as i64 + bytes as i64 {
                                if (from, to) == (at.offset as i64, at.offset as i64 + bytes as i64) && !read {
                                    found.push((b, i));
                                }
                                read = false;
                                continue;
                            }
                        }
                    read |= alias.touches(op, place).0;
                }
                read || base.is_some_and(|h| h.0 == b)
            };
            let mut start = vec![false; f.blocks.len()];
            let end = |start: &[bool], b: usize| match &f.blocks[b].end {
                // A slot is gone when the function returns, and all memory when the program stops.
                End::Return(_) => !matches!(at.base, Base::Slot(_)),
                End::Trap | End::Unreachable => false,
                e => e.targets().iter().any(|t| start[t.block.index()]),
            };
            let mut again = true;
            let mut none = Vec::new();
            while std::mem::take(&mut again) {
                for b in ways.order.iter().rev().map(|b| b.index()) {
                    let now = through(b, end(&start, b), &mut none);
                    if now && !start[b] {
                        start[b] = true;
                        again = true;
                    }
                }
            }
            for b in ways.order.iter().map(|b| b.index()) {
                through(b, end(&start, b), &mut gone);
            }
        }
    }
    gone.sort_unstable();
    gone.dedup();
    for (b, i) in gone.into_iter().rev() {
        f.blocks[b].insts.remove(i);
    }
}
