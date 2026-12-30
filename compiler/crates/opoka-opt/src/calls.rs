//! Which functions call which, and putting a function in the place of a call.

use crate::decide::Decisions;
use opoka_lir::*;

/// The functions of a module, each after those that it calls, as far as they do not call each other.
pub struct Calls {
    pub order: Vec<Func>,
    /// Functions that call each other, directly or through others, have the same number.
    pub circle: Vec<u32>,
    /// Whether a function can come to call itself.
    pub again: Vec<bool>,
    /// How many calls there are of each function. Its address counts as many.
    pub count: Vec<u32>,
    /// The functions in groups. Those of a group do not call each other, and what they call is in the groups before, as far
    /// as `order` has it before them.
    pub groups: Vec<Vec<Func>>,
    /// The number of the group that each function is in.
    pub level: Vec<usize>,
    /// What each function calls, or has the address of, itself or in a table.
    pub reach: Vec<Vec<usize>>,
}

impl Calls {
    pub fn new(m: &Module) -> Calls {
        let n = m.functions.len();
        let mut count = vec![0u32; n];
        let mut to: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, f) in m.functions.iter().enumerate() {
            if f.linkage != Linkage::Local {
                count[i] += 1000;
            }
            for x in f.blocks.iter().flat_map(|b| &b.insts) {
                match &x.op {
                    Op::Call(Callee::Known(g), _) => {
                        count[g.index()] += 1;
                        to[i].push(g.index());
                    }
                    Op::Func(g) => count[g.index()] += 1000,
                    Op::Asm(a) => a.symbols().for_each(|s| if let Symbol::Func(g) = s { count[g.index()] += 1000 }),
                    _ => {}
                }
            }
        }
        for s in m.data.iter().flat_map(|d| &d.addresses) {
            if let Symbol::Func(g) = s.1 {
                count[g.index()] += 1000;
            }
        }
        let circle = in_order(&to).1;
        let mut members = vec![0; n];
        circle.iter().for_each(|c| members[*c as usize] += 1);
        let again = (0..n).map(|i| members[circle[i] as usize] > 1 || to[i].contains(&i)).collect();
        // Functions that are reached through a pointer or a table are called directly once that is known, so they come before
        // whoever has the pointer as well.
        let tables = in_tables(m);
        for (i, f) in m.functions.iter().enumerate() {
            for x in f.blocks.iter().flat_map(|b| &b.insts) {
                match &x.op {
                    Op::Func(g) => to[i].push(g.index()),
                    Op::Asm(a) => a.symbols().for_each(|s| match s {
                        Symbol::Func(g) => to[i].push(g.index()),
                        Symbol::Data(d, _) => to[i].extend(&tables[d.index()]),
                    }),
                    _ => {}
                }
                if let Some(Address { base: Base::Data(d), .. }) = x.op.address() {
                    to[i].extend(&tables[d.index()]);
                }
            }
        }
        let order = in_order(&to).0;
        let mut place = vec![0; n];
        order.iter().enumerate().for_each(|(i, f)| place[f.index()] = i);
        let mut level = vec![0; n];
        for f in &order {
            let i = f.index();
            // What comes later in a circle stays as it was until this function is done.
            for &g in to[i].iter().filter(|g| place[**g] < place[i]) {
                level[i] = level[i].max(level[g] + 1);
            }
            for &g in to[i].iter().filter(|g| place[**g] > place[i]) {
                level[g] = level[g].max(level[i] + 1);
            }
        }
        let mut groups = vec![Vec::new(); level.iter().max().map_or(0, |l| l + 1)];
        order.iter().filter(|f| m.functions[f.index()].is_defined()).for_each(|f| groups[level[f.index()]].push(*f));
        groups.retain(|g| !g.is_empty());
        Calls { order, circle, again, count, groups, level, reach: to }
    }
}

/// The functions in an order in which each comes after what it refers to, as far as they do not refer to each other, and for each
/// one the number of its circle.
pub fn in_order(to: &[Vec<usize>]) -> (Vec<Func>, Vec<u32>) {
    let n = to.len();
    // Tarjan: a circle is finished after everything that it leads to.
    const NEW: u32 = u32::MAX;
    let (mut number, mut low, mut circle) = (vec![NEW; n], vec![0u32; n], vec![NEW; n]);
    let (mut order, mut stack, mut next, mut circles) = (Vec::with_capacity(n), Vec::new(), 0, 0);
    for start in 0..n {
        if number[start] != NEW {
            continue;
        }
        let mut open = vec![(start, 0)];
        while let Some((f, k)) = open.last_mut() {
            let f = *f;
            if *k == 0 {
                (number[f], low[f]) = (next, next);
                next += 1;
                stack.push(f);
            }
            if let Some(&g) = to[f].get(*k) {
                *k += 1;
                if number[g] == NEW {
                    open.push((g, 0));
                } else if circle[g] == NEW {
                    low[f] = low[f].min(number[g]);
                }
                continue;
            }
            if low[f] == number[f] {
                while let Some(g) = stack.pop() {
                    circle[g] = circles;
                    order.push(Func(g as u32));
                    if g == f {
                        break;
                    }
                }
                circles += 1;
            }
            open.pop();
            if let Some((p, _)) = open.last() {
                low[*p] = low[*p].min(low[f]);
            }
        }
    }
    (order, circle)
}

/// For each piece of data the functions whose addresses it has, itself or in what it leads to.
pub fn in_tables(m: &Module) -> Vec<Vec<usize>> {
    let mut found: Vec<Vec<usize>> = vec![Vec::new(); m.data.len()];
    let mut changed = true;
    while changed {
        changed = false;
        for (i, d) in m.data.iter().enumerate() {
            for (_, s) in &d.addresses {
                let more = match s {
                    Symbol::Func(g) => vec![g.index()],
                    Symbol::Data(e, _) => found[e.index()].clone(),
                };
                for g in more {
                    if !found[i].contains(&g) {
                        found[i].push(g);
                        changed = true;
                    }
                }
            }
        }
    }
    found
}

/// How large functions may be that are put in the place of a call, by the number of their operations.
pub struct Sizes {
    /// A function that is not larger is always inlined: the call would cost more.
    pub always: u32,
    pub usual: u32,
    /// One with a single call.
    pub once: u32,
    /// One of which the program says that it should be inlined.
    pub asked: u32,
    /// A function that is larger than this does not grow any more.
    pub most: u32,
}

impl Default for Sizes {
    fn default() -> Sizes {
        Sizes { always: 10, usual: 50, once: 250, asked: 500, most: 1500 }
    }
}

/// What a function costs: its operations, where those that run rarely count less.
pub fn size(f: &Function) -> u32 {
    let of = |x: &Inst| match &x.op {
        Op::Int(..) | Op::Float(..) | Op::Func(_) | Op::Address(_) => 0,
        Op::Call(_, args) => 12 + 4 * args.len() as u32,
        Op::Copy { .. } | Op::Fill { .. } => 16,
        _ => 4,
    };
    f.blocks.iter().map(|b| {
        let end = match &b.end {
            End::Branch(..) => 4,
            End::Switch(_, cases, _) => 4 + 4 * cases.len() as u32,
            _ => 0,
        };
        let all: u32 = b.insts.iter().map(of).sum::<u32>() + end;
        if b.cold { all / 8 } else { all }
    }).sum::<u32>() / 4
}

/// Puts functions in the place of calls, where that is worth it. The answer says whether it did.
pub fn inline(f: &mut Function, me: Func, m: &Module, calls: &Calls, sizes: &Sizes, d: &mut Decisions) -> bool {
    let mut own = size(f);
    let mut changed = false;
    // The blocks that are looked at: those of the function, and what comes behind calls in them.
    let mut open: Vec<usize> = (0..f.blocks.len()).rev().collect();
    while let Some(b) = open.pop() {
        let mut found = None;
        for (i, x) in f.blocks[b].insts.iter().enumerate() {
            let Op::Call(Callee::Known(g), args) = &x.op else { continue };
            let to = &m.functions[g.index()];
            if !to.is_defined() || calls.circle[g.index()] == calls.circle[me.index()] || to.attributes.never_returns || to.attributes.naked {
                continue;
            }
            // Another function may stand in for a weak one, and the processor may not have what this one is for.
            if to.linkage == Linkage::Weak || gets_copies(to) || to.attributes.features.iter().any(|x| !m.features.has(x) && !f.attributes.features.has(x)) {
                continue;
            }
            let (n, once) = (size(to), calls.count[g.index()] == 1);
            // A function that is handed over can only be called directly if the call is inlined.
            let functions = args.iter().filter(|a| f.blocks[b].insts[..i].iter().any(|y| y.results.first() == Some(a) && matches!(y.op, Op::Func(_)))).count() as u32;
            let limit = match to.attributes.inline {
                Some(true) => sizes.asked,
                Some(false) => 0,
                None if n <= sizes.always => sizes.always,
                None if f.blocks[b].cold || to.attributes.cold => sizes.always,
                None if once => sizes.once,
                None => sizes.usual * (1 + functions),
            };
            // Each copy of a function that calls itself brings new calls of it, from the same places, for which the answer is
            // known. This is no decision, so that there is an end.
            if calls.again[g.index()] && own + n > sizes.most {
                continue;
            }
            let usual = to.attributes.inline != Some(false) && n <= limit && (n <= sizes.always || own + n <= sizes.most);
            let at = if x.at.line == 0 { "?".into() } else { format!("{}:{}", x.at.line, x.at.column) };
            let why = format!("{n} of at most {limit} operations{}{}", if once { ", called once" } else { "" }, if f.blocks[b].cold { ", rarely" } else { "" });
            if d.yes(format!("inline {} into {} at {at}", shown(to), shown(f)), usual, why) {
                own += n;
                found = Some((i, *g));
                break;
            }
        }
        if let Some((i, g)) = found {
            open.push(splice(f, b, i, &m.functions[g.index()]));
            changed = true;
        }
    }
    changed
}

/// Repeats a small function in itself, where it calls itself. Then one call does the work of several.
pub fn repeat(f: &mut Function, me: Func, d: &mut Decisions) -> bool {
    let sites = |f: &Function| f.blocks.iter().enumerate().filter(|b| !b.1.cold).flat_map(|(b, x)| x.insts.iter().enumerate().filter(|y| matches!(y.1.op, Op::Call(Callee::Known(g), _) if g == me)).map(|y| (b, y.0)).collect::<Vec<_>>()).collect::<Vec<_>>();
    if f.attributes.inline == Some(false) || gets_copies(f) {
        return false;
    }
    let (once, mut changed) = (f.clone(), false);
    for _ in 0..REPEATED {
        let (list, n) = (sites(f), size(&once));
        let after = size(f) + n * list.len() as u32;
        if list.is_empty() || !d.yes(format!("repeat {} {} times in itself", shown(f), list.len()), after <= REPEATED_SIZE, format!("then it has {after} of at most {REPEATED_SIZE} operations")) {
            break;
        }
        // From the end, so that places stay right.
        for (b, i) in list.into_iter().rev() {
            splice(f, b, i, &once);
        }
        changed = true;
    }
    changed
}
/// Whether a call copies an argument to the stack. The body alone would change what belongs to the caller.
fn gets_copies(f: &Function) -> bool {
    f.signature.params.iter().any(|p| p.facts.passing == Passing::Copy)
}

/// How often a function is repeated in itself, and how large it may get by that.
const REPEATED: usize = 2;
const REPEATED_SIZE: u32 = 150;

fn shown(f: &Function) -> &str {
    if f.shown.is_empty() { &f.name } else { &f.shown }
}

/// Puts a function in the place of a call. The answer is the block that goes on behind it.
fn splice(f: &mut Function, b: usize, i: usize, g: &Function) -> usize {
    let behind = f.blocks[b].insts.split_off(i + 1);
    let call = f.blocks[b].insts.pop().expect("there is a call");
    let Op::Call(_, args) = call.op else { unreachable!("it is a call") };
    let rest = f.blocks.len();
    let (at, cold) = (f.blocks[b].at, f.blocks[b].cold);
    let (values, blocks, slots) = (f.values.len() as u32, rest as u32 + 1, f.slots.len() as u32);
    let end = std::mem::replace(&mut f.blocks[b].end, End::Jump(Target { block: Block(blocks), args }));
    let called = call.at;
    f.blocks[b].at = called;
    f.blocks.push(BlockData { params: call.results, insts: behind, end, at, cold });
    f.values.extend(&g.values);
    f.slots.extend(g.slots.iter().cloned());
    let moved = |v: &mut Value| v.0 += values;
    // Code without a place gets that of the call.
    let place = |at: &mut Loc| if at.line == 0 { *at = called };
    for x in &g.blocks {
        let mut x = x.clone();
        x.params.iter_mut().for_each(moved);
        for y in &mut x.insts {
            y.results.iter_mut().for_each(moved);
            y.op.uses_mut(&mut |v| moved(v));
            if let Some(Address { base: Base::Slot(s), .. }) = y.op.address_mut() {
                s.0 += slots;
            }
            place(&mut y.at);
        }
        x.end.uses_mut(&mut |v| moved(v));
        x.end.targets_mut().into_iter().for_each(|t| t.block.0 += blocks);
        if let End::Return(v) = &mut x.end {
            x.end = End::Jump(Target { block: Block(rest as u32), args: std::mem::take(v) });
        }
        place(&mut x.at);
        x.cold |= cold;
        f.blocks.push(x);
    }
    rest
}

/// Removes functions and data that nothing uses which other code can see, or which has a section of its own.
pub fn remove_unused(m: &mut Module) {
    let (mut f, mut d) = (vec![false; m.functions.len()], vec![false; m.data.len()]);
    let mut open: Vec<Symbol> = Vec::new();
    open.extend(m.functions.iter().enumerate().filter(|x| x.1.linkage.is_exported() || x.1.attributes.section.is_some()).map(|x| Symbol::Func(Func(x.0 as u32))));
    open.extend(m.data.iter().enumerate().filter(|x| x.1.linkage.is_exported() || x.1.section.is_some()).map(|x| Symbol::Data(DataId(x.0 as u32), 0)));
    while let Some(s) = open.pop() {
        match s {
            Symbol::Func(g) => {
                if std::mem::replace(&mut f[g.index()], true) {
                    continue;
                }
                for x in m.functions[g.index()].blocks.iter().flat_map(|b| &b.insts) {
                    match &x.op {
                        Op::Func(h) | Op::Call(Callee::Known(h), _) => open.push(Symbol::Func(*h)),
                        Op::Asm(a) => open.extend(a.symbols().copied()),
                        _ => {}
                    }
                    if let Some(Address { base: Base::Data(e), .. }) = x.op.address() {
                        open.push(Symbol::Data(*e, 0));
                    }
                }
            }
            Symbol::Data(e, _) => {
                if !std::mem::replace(&mut d[e.index()], true) {
                    open.extend(m.data[e.index()].addresses.iter().map(|a| a.1));
                }
            }
        }
    }
    let numbers = |used: &[bool]| used.iter().scan(0, |n, u| { *n += *u as u32; Some(*n - *u as u32) }).collect::<Vec<u32>>();
    let (new_f, new_d) = (numbers(&f), numbers(&d));
    let (mut keep_f, mut keep_d) = (f.iter(), d.iter());
    m.functions.retain(|_| *keep_f.next().expect("one for each"));
    m.data.retain(|_| *keep_d.next().expect("one for each"));
    let renumber = |s: &mut Symbol| match s {
        Symbol::Func(g) => g.0 = new_f[g.index()],
        Symbol::Data(e, _) => e.0 = new_d[e.index()],
    };
    m.data.iter_mut().flat_map(|d| &mut d.addresses).for_each(|a| renumber(&mut a.1));
    for x in m.functions.iter_mut().flat_map(|f| &mut f.blocks).flat_map(|b| &mut b.insts) {
        match &mut x.op {
            Op::Func(h) | Op::Call(Callee::Known(h), _) => h.0 = new_f[h.index()],
            Op::Asm(a) => a.symbols_mut().for_each(renumber),
            op => if let Some(Address { base: Base::Data(e), .. }) = op.address_mut() {
                e.0 = new_d[e.index()];
            }
        }
    }
}
