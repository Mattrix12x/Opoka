//! Loops, and what does not have to be done in each round of one.

use crate::decide::Decisions;
use crate::thread::share;
use opoka_lir::dominance::Dominance;
use opoka_lir::*;
use rustc_hash::FxHashMap as HashMap;

/// A loop: blocks that can be reached again, with one way in.
pub struct Loop {
    pub header: Block,
    /// All blocks of it, those of loops inside included.
    pub blocks: Vec<Block>,
    /// The blocks that go back to the header.
    pub back: Vec<Block>,
}

/// The loops of a function, those inside others first.
pub struct Loops {
    pub list: Vec<Loop>,
    headers: Vec<bool>,
    /// How many loops each block is in.
    pub depth: Vec<u32>,
}

impl Loops {
    pub fn new(f: &Function, ways: &Dominance) -> Loops {
        let n = f.blocks.len();
        let mut before: Vec<Vec<Block>> = vec![Vec::new(); n];
        for b in &ways.order {
            f.blocks[b.index()].end.targets().iter().for_each(|t| before[t.block.index()].push(*b));
        }
        let (mut list, mut headers, mut depth) = (Vec::new(), vec![false; n], vec![0; n]);
        // The headers of inner loops come later than those of outer ones.
        for &h in ways.order.iter().rev() {
            let mut back: Vec<Block> = before[h.index()].iter().copied().filter(|p| ways.dominates(h, *p)).collect();
            back.dedup();
            if back.is_empty() {
                continue;
            }
            let mut inside = vec![false; n];
            inside[h.index()] = true;
            let (mut blocks, mut open) = (vec![h], back.clone());
            while let Some(b) = open.pop() {
                if !std::mem::replace(&mut inside[b.index()], true) {
                    blocks.push(b);
                    open.extend(&before[b.index()]);
                }
            }
            blocks.iter().for_each(|b| depth[b.index()] += 1);
            headers[h.index()] = true;
            list.push(Loop { header: h, blocks, back });
        }
        Loops { list, headers, depth }
    }
    pub fn is_header(&self, b: Block) -> bool {
        self.headers[b.index()]
    }
}

/// Gives each loop a block of its own that leads into it, and nowhere else.
fn entries(f: &mut Function) {
    let ways = Dominance::new(f);
    let loops = Loops::new(f, &ways);
    let count = f.blocks.len();
    for l in &loops.list {
        let h = l.header.index();
        // Blocks that are added here lead to other headers.
        let from: Vec<(usize, usize)> = (0..count).filter(|p| !ways.dominates(l.header, Block(*p as u32))).flat_map(|p| f.blocks[p].end.targets().iter().enumerate().filter(|t| t.1.block == l.header).map(|t| (p, t.0)).collect::<Vec<_>>()).collect();
        if let [(p, _)] = from[..]
            && matches!(f.blocks[p].end, End::Jump(_)) {
                continue;
            }
        let old = f.blocks[h].params.clone();
        let params: Vec<Value> = old.iter().map(|p| {
            f.values.push(f.values[p.index()]);
            Value(f.values.len() as u32 - 1)
        }).collect();
        let new = Block(f.blocks.len() as u32);
        let cold = from.iter().all(|x| f.blocks[x.0].cold);
        f.blocks.push(BlockData { params: params.clone(), insts: Vec::new(), end: End::Jump(Target { block: l.header, args: params }), at: f.blocks[h].at, cold });
        for (p, k) in from {
            f.blocks[p].end.targets_mut().swap_remove(k).block = new;
        }
    }
}

/// Calculates what is the same in each round of a loop once, before the loop.
pub fn hoist(f: &mut Function) {
    entries(f);
    let ways = Dominance::new(f);
    let loops = Loops::new(f, &ways);
    let mut home = vec![Block(0); f.values.len()];
    for (i, b) in f.blocks.iter().enumerate() {
        b.params.iter().chain(b.insts.iter().flat_map(|x| &x.results)).for_each(|v| home[v.index()] = Block(i as u32));
    }
    let mut constants = vec![None; f.values.len()];
    for x in f.blocks.iter().flat_map(|b| &b.insts) {
        if let Op::Int(ty, n) = x.op {
            constants[x.results[0].index()] = Some((ty, n));
        }
    }
    for l in &loops.list {
        let mut inside = vec![false; f.blocks.len()];
        l.blocks.iter().for_each(|b| inside[b.index()] = true);
        let Some(entry) = (0..f.blocks.len()).find(|p| !inside[*p] && f.blocks[*p].end.targets().iter().any(|t| t.block == l.header)) else { continue };
        for b in ways.order.iter().filter(|b| inside[b.index()]) {
            // What runs rarely stays where it is.
            if f.blocks[b.index()].cold && !f.blocks[entry].cold {
                continue;
            }
            let old = std::mem::take(&mut f.blocks[b.index()].insts);
            let (mut stays, mut goes) = (Vec::with_capacity(old.len()), Vec::new());
            for x in old {
                let mut same = match (&x.op, x.op.does()) {
                    (_, Does::Nothing) => true,
                    // A divisor that is a constant other than 0 and -1 can be used anywhere.
                    (Op::Binary(_, _, d), Does::NothingHere) => constants[d.index()].is_some_and(|(ty, n): (Type, u128)| n != 0 && n != fold::mask(ty)),
                    _ => false,
                };
                x.op.uses(&mut |v| same &= !inside[home[v.index()].index()]);
                if same {
                    x.results.iter().for_each(|r| home[r.index()] = Block(entry as u32));
                    goes.push(x);
                } else {
                    stays.push(x);
                }
            }
            f.blocks[b.index()].insts = stays;
            f.blocks[entry].insts.extend(goes);
        }
    }
}

/// A loop that counts by one, with checks that can be made once before it.
struct Guarded {
    header: Block,
    blocks: Vec<usize>,
    /// The block before it, which only leads there.
    entry: usize,
    /// The number that the counter starts with.
    start: Value,
    /// The last number with which a round runs, or the first with which none does.
    last: Result<Value, Value>,
    /// The blocks that check, which of their targets is the good one, and what is checked.
    checks: Vec<(usize, usize, Check)>,
    at: Loc,
}

/// What has to hold for each number of the counter.
#[derive(Clone, Copy, PartialEq)]
struct Check {
    /// What is added to the counter.
    more: Option<Value>,
    /// The sum has to be less than this. Without it, the sum only has to fit.
    below: Option<Value>,
}

/// How large a loop may be that is there twice, by the number of its operations.
const TWICE: usize = 80;

/// Makes checks once before a loop that it would make in each round, if they only depend on its counter:
/// then the loop runs without them. If they do not all hold, the loop runs as it was, so that a trap comes
/// in the same place as before. The answer says whether there is such a loop.
pub fn guard(f: &mut Function, name: &str, d: &mut Decisions) -> bool {
    let mut changed = false;
    // One after another, because each changes the values that others name.
    for _ in 0..50 {
        entries(f);
        let ways = Dominance::new(f);
        let loops = Loops::new(f, &ways);
        let found = loops.list.iter().filter(|l| !l.blocks[1..].iter().any(|b| loops.is_header(*b))).find_map(|l| {
            let g = plan(f, &ways, l)?;
            let size = g.blocks.iter().map(|b| f.blocks[*b].insts.len()).sum::<usize>();
            let key = format!("guard the loop at {}:{} in {name}", g.at.line, g.at.column);
            d.yes(key, size <= TWICE, format!("{} checks in {size} of at most {TWICE} operations", g.checks.len())).then_some(g)
        });
        let Some(g) = found else { break };
        apart(f, g);
        promote(f);
        changed = true;
    }
    changed
}

/// Finds the counter of a loop, its last number, and the checks that depend on it.
fn plan(f: &Function, ways: &Dominance, l: &Loop) -> Option<Guarded> {
    let h = l.header.index();
    let mut inside = vec![false; f.blocks.len()];
    l.blocks.iter().for_each(|b| inside[b.index()] = true);
    if f.blocks[h].cold || l.blocks.iter().any(|b| !f.blocks[b.index()].cold && f.blocks[b.index()].insts.iter().any(|x| matches!(x.op, Op::Call(..) | Op::Asm(_)))) {
        return None;
    }
    let entry = (0..f.blocks.len()).find(|p| !inside[*p] && f.blocks[*p].end.targets().iter().any(|t| t.block == l.header))?;
    let End::Jump(first) = &f.blocks[entry].end else { return None };
    let mut ops: HashMap<Value, (&Op, usize)> = HashMap::default();
    for b in &l.blocks {
        for x in &f.blocks[b.index()].insts {
            ops.extend(x.results.iter().enumerate().map(|(k, r)| (*r, (&x.op, k))));
        }
    }
    let params: Vec<Value> = l.blocks.iter().flat_map(|b| &f.blocks[b.index()].params).copied().collect();
    let same = |v: Value| !ops.contains_key(&v) && !params.contains(&v);
    let one = |v: Value| f.blocks.iter().flat_map(|b| &b.insts).any(|x| x.results.first() == Some(&v) && matches!(x.op, Op::Int(_, 1)));
    // Another one of two values, if one of them is this.
    let other = |a: Value, b: Value, p: Value| if a == p { Some(b) } else if b == p { Some(a) } else { None };
    for (k, &p) in f.blocks[h].params.iter().enumerate().filter(|x| f.ty(*x.1).is_int()) {
        let counts = l.back.iter().all(|b| f.blocks[b.index()].end.targets().iter().filter(|t| t.block == l.header).all(|t| match ops.get(&t.args[k]) {
            Some((Op::Binary(Binary::Add, a, b) | Op::Overflowing(Overflowing::AddSigned | Overflowing::AddUnsigned, a, b), 0)) => other(*a, *b, p).is_some_and(one),
            _ => false,
        }));
        if !counts {
            continue;
        }
        // Where the loop ends: `p == last` on every way back, or `p < limit` at its start.
        let mut end = None;
        for b in &l.blocks {
            let End::Branch(c, yes, no, _) = &f.blocks[b.index()].end else { continue };
            let Some((Op::Compare(q, x, y), _)) = ops.get(c) else { continue };
            let (yes_in, no_in) = (inside[yes.block.index()], inside[no.block.index()]);
            use Compare::*;
            let bound = match (q, other(*x, *y, p)) {
                (Equal, Some(last)) if !yes_in && no_in && same(last) => Some(Ok(last)),
                (NotEqual, Some(last)) if yes_in && !no_in && same(last) => Some(Ok(last)),
                (LessUnsigned | LessSigned, Some(n)) if *x == p && *b == l.header && yes_in && !no_in && same(n) => Some(Err(n)),
                (GreaterUnsigned | GreaterSigned, Some(n)) if *y == p && *b == l.header && yes_in && !no_in && same(n) => Some(Err(n)),
                _ => None,
            };
            if let Some(bound) = bound
                && l.back.iter().all(|x| ways.dominates(*b, *x)) {
                    end = Some((bound, *b));
                    break;
                }
        }
        let Some((last, at)) = end else { continue };
        let mut checks = Vec::new();
        for b in &l.blocks {
            let block = &f.blocks[b.index()];
            let End::Branch(c, yes, no, _) = &block.end else { continue };
            if block.cold || *b == at {
                continue;
            }
            let (yes_cold, no_cold) = (f.blocks[yes.block.index()].cold, f.blocks[no.block.index()].cold);
            // The counter, or the counter and something that stays the same.
            let sum = |v: Value| if v == p { Some(None) } else {
                match ops.get(&v) {
                    Some((Op::Binary(Binary::Add, a, b) | Op::Overflowing(Overflowing::AddUnsigned, a, b), 0)) => other(*a, *b, p).filter(|m| same(*m)).map(Some),
                    _ => None,
                }
            };
            let check = match ops.get(c) {
                Some((Op::Compare(Compare::LessUnsigned, x, n), _)) if no_cold && !yes_cold && same(*n) => sum(*x).map(|more| (0, Check { more, below: Some(*n) })),
                Some((Op::Compare(Compare::GreaterUnsigned, n, x), _)) if no_cold && !yes_cold && same(*n) => sum(*x).map(|more| (0, Check { more, below: Some(*n) })),
                Some((Op::Overflowing(Overflowing::AddUnsigned, a, b), 1)) if yes_cold && !no_cold => other(*a, *b, p).filter(|m| same(*m)).map(|m| (1, Check { more: Some(m), below: None })),
                _ => None,
            };
            if let Some((good, check)) = check {
                checks.push((b.index(), good, check));
            }
        }
        if !checks.is_empty() {
            return Some(Guarded { header: l.header, blocks: l.blocks.iter().map(|b| b.index()).collect(), entry, start: first.args[k], last, checks, at: f.blocks[h].at });
        }
    }
    None
}

/// Makes the loop twice: without its checks, and as it was for when they do not all hold.
fn apart(f: &mut Function, g: Guarded) {
    share(f, &g.blocks);
    // The other loop, with new numbers for everything that it defines.
    let mut value: HashMap<Value, Value> = HashMap::default();
    let block: HashMap<usize, u32> = g.blocks.iter().enumerate().map(|(i, b)| (*b, (f.blocks.len() + i) as u32)).collect();
    for &b in &g.blocks {
        let defined: Vec<Value> = f.blocks[b].params.iter().chain(f.blocks[b].insts.iter().flat_map(|x| &x.results)).copied().collect();
        for v in defined {
            f.values.push(f.values[v.index()]);
            value.insert(v, Value(f.values.len() as u32 - 1));
        }
    }
    let put = |v: &mut Value| if let Some(w) = value.get(v) { *v = *w };
    for &b in &g.blocks {
        let mut copy = f.blocks[b].clone();
        copy.params.iter_mut().for_each(put);
        for x in &mut copy.insts {
            x.results.iter_mut().for_each(put);
            x.op.uses_mut(&mut |v| put(v));
        }
        copy.end.uses_mut(&mut |v| put(v));
        for t in copy.end.targets_mut() {
            if let Some(b) = block.get(&t.block.index()) {
                t.block = Block(*b);
            }
        }
        // It runs rarely, and stays as it is.
        copy.cold = true;
        f.blocks.push(copy);
    }
    for (b, good, _) in &g.checks {
        let end = &mut f.blocks[*b].end;
        *end = End::Jump(end.targets()[*good].clone());
    }
    // Before the loop: whether all checks hold for the last number, and so for all before it. If the start
    // is not behind the end without a sign, no number between them has another sign, or the loop has no
    // round.
    let End::Jump(to) = f.blocks[g.entry].end.clone() else { unreachable!("it only leads to the loop") };
    let taken = std::mem::take(f);
    let mut b = Builder { f: taken, at: Block(g.entry as u32), loc: g.at };
    let last = match g.last {
        Ok(v) => v,
        Err(n) => b.binary_with(Binary::Add, n, -1),
    };
    let mut all = b.compare(Compare::LessEqualUnsigned, g.start, last);
    let mut seen: Vec<Check> = Vec::new();
    for (_, _, c) in g.checks {
        if seen.contains(&c) {
            continue;
        }
        seen.push(c);
        let most = match c.more {
            None => last,
            Some(m) => {
                let sum = b.binary(Binary::Add, last, m);
                let fits = b.compare(Compare::GreaterEqualUnsigned, sum, last);
                all = b.binary(Binary::And, all, fits);
                sum
            }
        };
        if let Some(n) = c.below {
            let fits = b.compare(Compare::LessUnsigned, most, n);
            all = b.binary(Binary::And, all, fits);
        }
    }
    let slow = Target { block: Block(block[&g.header.index()]), args: to.args.clone() };
    b.branch(all, to, slow, Some(true));
    *f = b.f;
}
