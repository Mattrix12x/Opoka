//! Removes checks that cannot fail. It finds out between which bounds every number is, from facts, from
//! operations and from what branches have tested, and proves which of two numbers is smaller, for loops
//! by induction. Then comparisons are decided, additions are known not to overflow, and operations
//! become cheaper ones.
//!
//! A proof is about numbers as they are at one place while the program runs. In SSA form, all values
//! that can be used at a place are the latest ones there, so that what a branch has said about them, or
//! what an operation has made of them, still holds at each place that it dominates.

use opoka_lir::dominance::Dominance;
use opoka_lir::fold::{least, mask, most, signed, Bits};
use opoka_lir::*;
use rustc_hash::FxHashMap as HashMap;
use std::cell::{Cell, RefCell};

/// The bounds of a number, read without a sign and with one. All four belong to the range.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Range {
    pub ulo: Bits,
    pub uhi: Bits,
    pub slo: i128,
    pub shi: i128,
}

impl Range {
    pub fn all(ty: Type) -> Range {
        Range { ulo: 0, uhi: mask(ty), slo: least(ty), shi: most(ty) }
    }
    pub fn one(ty: Type, n: Bits) -> Range {
        Range { ulo: n, uhi: n, slo: signed(ty, n), shi: signed(ty, n) }
    }
    pub fn unsigned(ty: Type, ulo: Bits, uhi: Bits) -> Range {
        Range { ulo, uhi, ..Range::all(ty) }.agreed(ty)
    }
    pub fn signed(ty: Type, slo: i128, shi: i128) -> Range {
        Range { slo, shi, ..Range::all(ty) }.agreed(ty)
    }
    /// Lets each of the two readings say what it knows to the other.
    fn agreed(mut self, ty: Type) -> Range {
        let top = most(ty) as Bits;
        if self.uhi <= top || self.ulo > top {
            self.slo = self.slo.max(signed(ty, self.ulo));
            self.shi = self.shi.min(signed(ty, self.uhi));
        }
        if self.slo >= 0 || self.shi < 0 {
            self.ulo = self.ulo.max(self.slo as Bits & mask(ty));
            self.uhi = self.uhi.min(self.shi as Bits & mask(ty));
        }
        self
    }
    fn is_empty(&self) -> bool {
        self.ulo > self.uhi || self.slo > self.shi
    }
    /// What is in both. If nothing is, the place is never reached, and anything is right.
    fn and(self, x: Range, ty: Type) -> Range {
        let both = Range { ulo: self.ulo.max(x.ulo), uhi: self.uhi.min(x.uhi), slo: self.slo.max(x.slo), shi: self.shi.min(x.shi) }.agreed(ty);
        if both.is_empty() { self } else { both }
    }
    /// What is in one of them, and all between.
    fn or(self, x: Range) -> Range {
        Range { ulo: self.ulo.min(x.ulo), uhi: self.uhi.max(x.uhi), slo: self.slo.min(x.slo), shi: self.shi.max(x.shi) }
    }
    fn number(&self) -> Option<Bits> {
        (self.ulo == self.uhi).then_some(self.ulo)
    }
    fn not_negative(&self) -> bool {
        self.slo >= 0
    }
}

/// What holds in a block and in all that it dominates.
#[derive(Clone, Copy, Debug)]
enum Fact {
    Compare(Compare, Value, Value),
    /// The number is in this range.
    In(Value, Range),
    /// The first value is the exact result: nothing has overflowed.
    Exact(Value),
}

pub struct Ranges<'a> {
    f: &'a Function,
    m: &'a Module,
    ways: &'a Dominance,
    /// Where each value is defined: the block, and the instruction and which of its results it is.
    home: Vec<(Block, Option<(usize, usize)>)>,
    before: Vec<Vec<(Block, usize)>>,
    facts: Vec<(Block, Fact)>,
    /// For each value, the facts about it.
    about: Vec<Vec<usize>>,
    range: Vec<Option<Range>>,
    /// The bounds that have been asked for in single blocks, once those of all values are found.
    known: Option<RefCell<HashMap<(Value, Block), Range>>>,
}

/// Bounds that a number is compared with, where guesses about loops stop first.
#[derive(Default)]
struct Stops {
    unsigned: Vec<Bits>,
    signed: Vec<i128>,
}

impl<'a> Ranges<'a> {
    pub fn new(f: &'a Function, m: &'a Module, ways: &'a Dominance) -> Ranges<'a> {
        let n = f.blocks.len();
        let mut r = Ranges { f, m, ways, home: vec![(Block(0), None); f.values.len()], before: vec![Vec::new(); n], facts: Vec::new(), about: vec![Vec::new(); f.values.len()], range: vec![None; f.values.len()], known: None };
        for &b in &ways.order {
            let block = &f.blocks[b.index()];
            block.params.iter().for_each(|p| r.home[p.index()] = (b, None));
            for (i, x) in block.insts.iter().enumerate() {
                x.results.iter().enumerate().for_each(|(k, v)| r.home[v.index()] = (b, Some((i, k))));
            }
            block.end.targets().iter().enumerate().for_each(|(k, t)| r.before[t.block.index()].push((b, k)));
        }
        for &b in &ways.order {
            if let [(p, way)] = r.before[b.index()][..] {
                for fact in r.on_way(p, way) {
                    r.know(b, fact);
                }
            }
        }
        r.find();
        r.known = Some(RefCell::default());
        r
    }

    fn know(&mut self, b: Block, fact: Fact) {
        let i = self.facts.len();
        self.facts.push((b, fact));
        match fact {
            Fact::Compare(_, x, y) => {
                self.about[x.index()].push(i);
                self.about[y.index()].push(i);
            }
            Fact::In(x, _) | Fact::Exact(x) => self.about[x.index()].push(i),
        }
    }

    fn op(&self, v: Value) -> Option<(&'a Op, usize)> {
        let (b, at) = self.home[v.index()];
        at.map(|(i, k)| (&self.f.blocks[b.index()].insts[i].op, k))
    }
    fn constant(&self, v: Value) -> Option<Bits> {
        if let Some((Op::Int(_, n), _)) = self.op(v) { Some(*n) } else { None }
    }
    fn ty(&self, v: Value) -> Type {
        self.f.ty(v)
    }

    /// What going one way out of a block says.
    fn on_way(&self, b: Block, way: usize) -> Vec<Fact> {
        let mut out = Vec::new();
        match &self.f.blocks[b.index()].end {
            End::Branch(c, yes, no, _) if yes.block != no.block => self.learn(*c, way == 0, 0, &mut out),
            End::Switch(v, cases, _) => {
                let ty = self.ty(*v);
                match cases.get(way) {
                    Some((n, t)) if cases.iter().filter(|c| c.1.block == t.block).count() == 1 => out.push(Fact::In(*v, Range::one(ty, *n))),
                    // None of the cases.
                    None => {
                        let mut r = Range::all(ty);
                        while r.ulo < r.uhi && let Some(c) = cases.iter().find(|c| c.0 == r.ulo || c.0 == r.uhi) {
                            if c.0 == r.ulo { r.ulo += 1 } else { r.uhi -= 1 }
                        }
                        out.push(Fact::In(*v, r.agreed(ty)));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        out
    }
    fn learn(&self, c: Value, yes: bool, depth: u32, out: &mut Vec<Fact>) {
        let ty = self.ty(c);
        out.push(Fact::In(c, if yes { Range::unsigned(ty, 1, mask(ty)) } else { Range::one(ty, 0) }));
        match self.op(c) {
            Some((Op::Compare(p, a, b), _)) if self.ty(*a).is_int() => {
                let p = if yes { *p } else { crate::rules::opposite(*p) };
                out.push(Fact::Compare(p, *a, *b));
                // `x + C` in a range that does not wrap around says where `x` is. So does a number
                // that has been extended.
                let (ty, Some(n)) = (self.ty(*a), self.constant(*b)) else { return };
                let is = bounds(p, Range::one(ty, n), ty).and(Range::all(ty), ty);
                match self.op(*a) {
                    Some((Op::Binary(Binary::Add, x, k), _)) if let Some(k) = self.constant(*k) => {
                        let (lo, hi) = (is.ulo.wrapping_sub(k) & mask(ty), is.uhi.wrapping_sub(k) & mask(ty));
                        if lo <= hi && is.uhi - is.ulo == hi - lo {
                            out.push(Fact::In(*x, Range::unsigned(ty, lo, hi)));
                        }
                    }
                    Some((Op::Convert(Convert::ExtendUnsigned, x, _), _)) => {
                        let from = self.ty(*x);
                        if is.ulo <= mask(from) {
                            out.push(Fact::In(*x, Range::unsigned(from, is.ulo, is.uhi.min(mask(from)))));
                        }
                    }
                    _ => {}
                }
            }
            Some((Op::Overflowing(..), 1)) if !yes => {
                let (b, at) = self.home[c.index()];
                let i = at.expect("it has an instruction").0;
                out.push(Fact::Exact(self.f.blocks[b.index()].insts[i].results[0]));
            }
            Some((Op::Binary(Binary::And, a, b), _)) if yes && depth < 8 => [a, b].iter().for_each(|x| self.learn(**x, true, depth + 1, out)),
            Some((Op::Binary(Binary::Or, a, b), _)) if !yes && depth < 8 => [a, b].iter().for_each(|x| self.learn(**x, false, depth + 1, out)),
            Some((Op::Binary(Binary::Xor, a, b), _)) if self.constant(*b) == Some(1) && self.range[a.index()].is_some_and(|r| r.uhi <= 1) && depth < 8 => self.learn(*a, !yes, depth + 1, out),
            _ => {}
        }
    }

    // ---- bounds ----

    /// The bounds of a value where it can be used in a block.
    pub fn at(&self, v: Value, b: Block) -> Range {
        // Without facts there is nothing to do.
        let Some(known) = self.known.as_ref().filter(|_| !self.about[v.index()].is_empty()) else { return self.calculate(v, b) };
        if let Some(r) = known.borrow().get(&(v, b)) {
            return *r;
        }
        let r = self.calculate(v, b);
        known.borrow_mut().insert((v, b), r);
        r
    }
    fn calculate(&self, v: Value, b: Block) -> Range {
        let ty = self.ty(v);
        let r = self.range[v.index()].unwrap_or(Range::all(ty));
        self.about[v.index()].iter().map(|i| &self.facts[*i]).filter(|f| self.ways.dominates(f.0, b)).fold(r, |r, f| self.refined(v, r, &f.1))
    }
    fn refined(&self, v: Value, r: Range, fact: &Fact) -> Range {
        let ty = self.ty(v);
        let of = |x: Value| self.range[x.index()].unwrap_or(Range::all(self.ty(x)));
        match *fact {
            Fact::In(_, x) => r.and(x, ty),
            Fact::Compare(p, a, b) => {
                let (p, other) = if a == v { (p, b) } else { (crate::rules::exchanged(p), a) };
                if p == Compare::NotEqual {
                    // Only a bound can be left out.
                    let Some(n) = of(other).number() else { return r };
                    let mut x = r;
                    x.ulo += (x.ulo == n && x.ulo < x.uhi) as Bits;
                    x.uhi -= (x.uhi == n && x.ulo < x.uhi) as Bits;
                    x.slo += (x.slo == signed(ty, n) && x.slo < x.shi) as i128;
                    x.shi -= (x.shi == signed(ty, n) && x.slo < x.shi) as i128;
                    return r.and(x, ty);
                }
                r.and(bounds(p, of(other), ty), ty)
            }
            Fact::Exact(low) => match self.op(low) {
                Some((Op::Overflowing(o, a, b), _)) => exact(*o, of(*a), of(*b), ty, true).map_or(r, |x| r.and(x, ty)),
                _ => r,
            },
        }
    }

    /// Finds the bounds of all values: from below, until nothing grows any more. The first block that is
    /// left is always next, so that a loop is settled before what comes behind it.
    fn find(&mut self) {
        let stops = self.stops();
        let users = self.users();
        let count = self.ways.order.len();
        let mut grown = vec![0u8; self.f.values.len()];
        let mut open: std::collections::BTreeSet<u32> = (0..count as u32).collect();
        let mut left = 60 * count + 1000;
        while let Some(i) = open.pop_first() {
            left -= 1;
            if left == 0 {
                // Nothing is known then.
                self.range.fill(None);
                return;
            }
            for v in self.block(i as usize, Some((&stops, &mut grown))) {
                open.extend(&users[v.index()]);
            }
        }
        // The guesses about loops may have been too wide. What follows from right bounds is right too.
        for _ in 0..2 {
            (0..count).for_each(|i| drop(self.block(i, None)));
        }
    }

    /// For each value, the blocks for which its bounds matter, by their places in the order.
    fn users(&self) -> Vec<Vec<u32>> {
        let mut users: Vec<Vec<u32>> = vec![Vec::new(); self.f.values.len()];
        let mut place = vec![0; self.f.blocks.len()];
        self.ways.order.iter().enumerate().for_each(|(i, b)| place[b.index()] = i as u32);
        for (i, b) in self.ways.order.iter().enumerate() {
            let block = &self.f.blocks[b.index()];
            block.insts.iter().for_each(|x| x.op.uses(&mut |v| users[v.index()].push(i as u32)));
            for t in block.end.targets() {
                t.args.iter().for_each(|v| users[v.index()].push(place[t.block.index()]));
            }
        }
        let sorted = |users: &mut Vec<Vec<u32>>| users.iter_mut().for_each(|u| {
            u.sort_unstable();
            u.dedup();
        });
        sorted(&mut users);
        // What is known about a value can depend on others.
        let mut also: Vec<(Value, Value)> = Vec::new();
        for (_, fact) in &self.facts {
            match fact {
                Fact::Compare(_, a, b) => also.extend([(*a, *b), (*b, *a)]),
                Fact::Exact(low) => if let Some((Op::Overflowing(_, a, b), _)) = self.op(*low) {
                    also.extend([(*a, *low), (*b, *low)]);
                }
                Fact::In(..) => {}
            }
        }
        also.sort_unstable();
        also.dedup();
        let direct = users.clone();
        for (v, of) in also {
            users[v.index()].extend(&direct[of.index()]);
        }
        sorted(&mut users);
        users
    }

    /// The numbers that each parameter of a block is compared with, itself or after a constant was added,
    /// and those next to them.
    fn stops(&self) -> HashMap<Value, Stops> {
        let mut out: HashMap<Value, Stops> = HashMap::default();
        for x in self.f.blocks.iter().flat_map(|b| &b.insts) {
            let Op::Compare(_, a, b) = x.op else { continue };
            for (mut v, n) in [(a, b), (b, a)] {
                let Some(mut n) = self.constant(n) else { continue };
                let ty = self.ty(v);
                while let Some((Op::Binary(Binary::Add, u, k) | Op::Overflowing(Overflowing::AddSigned | Overflowing::AddUnsigned, u, k), 0)) = self.op(v)
                    && let Some(k) = self.constant(*k) {
                        n = n.wrapping_sub(k) & mask(ty);
                        v = *u;
                    }
                if self.home[v.index()].1.is_none() {
                    let s = out.entry(v).or_default();
                    for n in [n.wrapping_sub(1) & mask(ty), n, n.wrapping_add(1) & mask(ty)] {
                        s.unsigned.push(n);
                        s.signed.push(signed(ty, n));
                    }
                }
            }
        }
        for s in out.values_mut() {
            s.unsigned.sort_unstable();
            s.signed.sort_unstable();
        }
        out
    }

    /// Works out the bounds of what a block defines once more. While they grow, parameters only get
    /// wider, and after a few times they jump to the next stop. The answer is what has changed.
    fn block(&mut self, i: usize, mut growing: Option<(&HashMap<Value, Stops>, &mut Vec<u8>)>) -> Vec<Value> {
        let mut changed = Vec::new();
        let b = self.ways.order[i];
        let block = &self.f.blocks[b.index()];
        // What each way in says is the same for all parameters.
        let said: Vec<Vec<Fact>> = if block.params.iter().any(|p| self.ty(*p).is_int()) { self.before[b.index()].iter().map(|&(from, way)| self.on_way(from, way)).collect() } else { Vec::new() };
        for (k, &p) in block.params.iter().enumerate() {
            let ty = self.ty(p);
            if !ty.is_int() {
                continue;
            }
            let mut new = if i == 0 { Some(of_facts(&self.f.signature.params[k].facts, ty)) } else { None };
            for (&(from, way), said) in self.before[b.index()].iter().zip(&said) {
                let arg = self.f.blocks[from.index()].end.target(way).args[k];
                if self.range[arg.index()].is_some() {
                    let mut r = self.at(arg, from);
                    for &fact in said {
                        let about = match fact {
                            Fact::Compare(_, x, y) => x == arg || y == arg,
                            Fact::In(x, _) | Fact::Exact(x) => x == arg,
                        };
                        if about {
                            r = self.refined(arg, r, &fact);
                        }
                    }
                    new = Some(new.map_or(r, |n: Range| n.or(r)));
                }
            }
            let Some(mut new) = new else { continue };
            let old = self.range[p.index()];
            if let (Some((stops, grown)), Some(old)) = (&mut growing, old) {
                new = new.or(old);
                if new != old {
                    let g = &mut grown[p.index()];
                    *g = g.saturating_add(1);
                    if *g > 2 {
                        new = wider(old, new, ty, stops.get(&p).filter(|_| *g < 12));
                    }
                }
            }
            if old != Some(new) {
                changed.push(p);
            }
            self.range[p.index()] = Some(new);
        }
        for x in &block.insts {
            if let [v] = x.results[..] && !matches!(x.op, Op::Call(..)) {
                let ty = self.ty(v);
                if ty.is_int() {
                    let r = Some(of_op(&x.op, ty, |v| self.at(v, b), |v| self.ty(v)));
                    if self.range[v.index()] != r {
                        changed.push(v);
                        self.range[v.index()] = r;
                    }
                }
                continue;
            }
            for (k, r) in self.results(&x.op, b, &x.results).into_iter().enumerate() {
                let v = x.results[k];
                if r.is_some() && self.range[v.index()] != r {
                    changed.push(v);
                    self.range[v.index()] = r;
                }
            }
        }
        changed
    }

    /// The bounds of what an operation gives in a block.
    fn results(&self, op: &Op, b: Block, results: &[Value]) -> Vec<Option<Range>> {
        let facts = |p: &[Param]| p.iter().map(|p| p.ty.is_int().then(|| of_facts(&p.facts, p.ty))).collect::<Vec<_>>();
        match op {
            Op::Call(Callee::Known(g), _) => facts(&self.m.functions[g.index()].signature.results),
            Op::Call(Callee::Pointer(_, s), _) => facts(&s.results),
            Op::Overflowing(o, a, c) => {
                let ty = self.ty(*a);
                let (x, y) = (self.at(*a, b), self.at(*c, b));
                match exact(*o, x, y, ty, false) {
                    Some(r) => vec![Some(r), Some(Range::one(Type::I8, 0))],
                    None => vec![Some(Range::all(ty)), Some(Range::unsigned(Type::I8, 0, 1))],
                }
            }
            // `block` does those with a single result.
            _ => results.iter().map(|r| self.ty(*r).is_int().then(|| Range::all(self.ty(*r)))).collect(),
        }
    }

    // ---- which of two numbers is smaller ----

    /// Whether `v` is at most `t + c` in a block, for numbers read without a sign or with one.
    fn at_most(&self, v: Value, t: Value, c: i128, b: Block, s: &Search) -> bool {
        if v == t {
            return c >= 0;
        }
        // What is being shown about each round of a loop may be used for the round before.
        if s.claims.borrow().iter().any(|x| x.0 == v && x.1 == t && c >= x.2) {
            return true;
        }
        if s.fuel.get() == 0 || s.depth.get() > 30 {
            return false;
        }
        s.fuel.set(s.fuel.get() - 1);
        let (x, y) = (self.at(v, b), self.at(t, b));
        let (hi, lo) = if s.sign { (x.shi, y.slo) } else { (x.uhi as i128, y.ulo as i128) };
        if hi - lo <= c {
            return true;
        }
        // What has failed fails again, and so does what is asked for again on the way to its own answer.
        let before = s.failed.borrow().get(&(v, t, b)).copied();
        if before.is_some_and(|f| c <= f) {
            return false;
        }
        s.failed.borrow_mut().insert((v, t, b), c);
        s.depth.set(s.depth.get() + 1);
        let found = self.through_definition(v, t, c, b, s) || self.through_target(v, t, c, b, s) || self.through_facts(v, t, c, b, s, false) || self.through_ways(v, t, c, s) || self.through_facts(v, t, c, b, s, true);
        s.depth.set(s.depth.get() - 1);
        if found {
            match before {
                Some(f) => s.failed.borrow_mut().insert((v, t, b), f),
                None => s.failed.borrow_mut().remove(&(v, t, b)),
            };
        }
        found
    }

    /// Uses what branches have tested: that two numbers are not equal, or everything else.
    fn through_facts(&self, v: Value, t: Value, c: i128, b: Block, s: &Search, unequal: bool) -> bool {
        use Compare::*;
        // A comparison says the same without a sign and with one if no number is negative.
        let usable = |p: Compare, x: Value, y: Value| match p {
            Equal | NotEqual => true,
            LessSigned | LessEqualSigned | GreaterSigned | GreaterEqualSigned if s.sign => true,
            LessUnsigned | LessEqualUnsigned | GreaterUnsigned | GreaterEqualUnsigned if !s.sign => true,
            _ => self.at(x, b).not_negative() && self.at(y, b).not_negative(),
        };
        let holds = |i: &&usize| self.ways.dominates(self.facts[**i].0, b);
        // `v` is at most another number, which is at most the target.
        for i in self.about[v.index()].iter().filter(holds) {
            let Fact::Compare(p, x, y) = self.facts[*i].1 else { continue };
            let (p, w) = if x == v { (p, y) } else { (crate::rules::exchanged(p), x) };
            if (p == NotEqual) != unequal || !usable(p, v, w) {
                continue;
            }
            let found = match p {
                LessSigned | LessUnsigned => self.at_most(w, t, c + 1, b, s),
                LessEqualSigned | LessEqualUnsigned | Equal => self.at_most(w, t, c, b, s),
                // At most and not equal is less.
                NotEqual => self.at_most(w, t, c + 1, b, s) && self.at_most(v, w, 0, b, s),
                _ => false,
            };
            if found {
                return true;
            }
        }
        // Another number is at most the target.
        for i in self.about[t.index()].iter().filter(holds) {
            let Fact::Compare(p, x, y) = self.facts[*i].1 else { continue };
            let (p, w) = if x == t { (p, y) } else { (crate::rules::exchanged(p), x) };
            if (p == NotEqual) != unequal || w == v && unequal || !usable(p, t, w) {
                continue;
            }
            let found = match p {
                GreaterSigned | GreaterUnsigned => self.at_most(v, w, c + 1, b, s),
                GreaterEqualSigned | GreaterEqualUnsigned | Equal => self.at_most(v, w, c, b, s),
                NotEqual => self.at_most(v, w, c + 1, b, s) && self.at_most(w, t, 0, b, s),
                _ => false,
            };
            if found {
                return true;
            }
        }
        false
    }

    /// A sum or a difference as the number that it is, if it has not wrapped around: a value and what
    /// is added to it, at least and at most. `below` says that the result is known to fit from above.
    fn sum(&self, v: Value, b: Block, sign: bool, below: bool) -> Vec<(Value, i128, i128)> {
        let known = || self.about[v.index()].iter().any(|i| matches!(self.facts[*i].1, Fact::Exact(_)) && self.ways.dominates(self.facts[*i].0, b));
        let ty = self.ty(v);
        let ends = |x: Value| {
            let r = self.at(x, b);
            if sign { (r.slo, r.shi) } else { (r.ulo as i128, r.uhi as i128) }
        };
        let (low, high) = if sign { (least(ty), most(ty)) } else { (0, mask(ty) as i128) };
        let fits = |lo: i128, hi: i128| lo >= low && (hi <= high || below);
        match self.op(v) {
            Some((Op::Binary(Binary::Add, x, y), _)) => {
                let (p, q) = (ends(*x), ends(*y));
                // A constant without a sign that is large takes away.
                if let Some(k) = self.constant(*y) {
                    let k = signed(ty, k);
                    return if fits(p.0 + k, p.1 + k) { vec![(*x, k, k)] } else { Vec::new() };
                }
                if fits(p.0 + q.0, p.1 + q.1) && p.1 + q.1 <= high { vec![(*x, q.0, q.1), (*y, p.0, p.1)] } else { Vec::new() }
            }
            Some((Op::Binary(Binary::Sub, x, y), _)) => {
                let (p, q) = (ends(*x), ends(*y));
                // What is taken away is not larger, as a branch has said.
                let tested = || self.about[x.index()].iter().map(|i| &self.facts[*i]).any(|f| match f.1 {
                    Fact::Compare(c, a, d) if (a, d) == (*x, *y) => matches!(c, Compare::GreaterUnsigned | Compare::GreaterEqualUnsigned) && self.ways.dominates(f.0, b),
                    Fact::Compare(c, a, d) if (a, d) == (*y, *x) => matches!(c, Compare::LessUnsigned | Compare::LessEqualUnsigned) && self.ways.dominates(f.0, b),
                    _ => false,
                });
                if fits(p.0 - q.1, p.1 - q.0) && p.1 - q.0 <= high || !sign && tested() { vec![(*x, -q.1, -q.0)] } else { Vec::new() }
            }
            Some((Op::Overflowing(o, x, y), 0)) if known() => {
                use Overflowing::*;
                let (p, q) = (ends(*x), ends(*y));
                match o {
                    AddSigned if sign => vec![(*x, q.0, q.1), (*y, p.0, p.1)],
                    AddUnsigned if !sign => vec![(*x, q.0, q.1), (*y, p.0, p.1)],
                    SubSigned if sign => vec![(*x, -q.1, -q.0)],
                    SubUnsigned if !sign => vec![(*x, -q.1, -q.0)],
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    fn through_definition(&self, v: Value, t: Value, c: i128, b: Block, s: &Search) -> bool {
        // If the sum is shown to be at most a number of the type, it has not wrapped around above.
        for (x, _, most) in self.sum(v, b, s.sign, c <= 0) {
            if self.at_most(x, t, c - most, b, s) {
                return true;
            }
        }
        let go = |x: Value| self.at_most(x, t, c, b, s);
        match self.op(v) {
            Some((Op::Binary(o, x, y), _)) => match o {
                Binary::MinSigned if s.sign => go(*x) || go(*y),
                Binary::MinUnsigned | Binary::And if !s.sign => go(*x) || go(*y),
                Binary::MaxSigned if s.sign => go(*x) && go(*y),
                Binary::MaxUnsigned if !s.sign => go(*x) && go(*y),
                Binary::ShrUnsigned | Binary::DivUnsigned if !s.sign => go(*x),
                Binary::RemUnsigned if !s.sign => self.at_most(*y, t, c + 1, b, s) || go(*x),
                _ => false,
            },
            Some((Op::Select(_, x, y), _)) => go(*x) && go(*y),
            Some((Op::Convert(Convert::ExtendUnsigned, x, _), _)) if !s.sign => go(*x),
            Some((Op::Convert(Convert::ExtendSigned, x, _), _)) if s.sign => go(*x),
            _ => false,
        }
    }

    fn through_target(&self, v: Value, t: Value, c: i128, b: Block, s: &Search) -> bool {
        for (x, least, _) in self.sum(t, b, s.sign, false) {
            if self.at_most(v, x, c + least, b, s) {
                return true;
            }
        }
        let go = |x: Value| self.at_most(v, x, c, b, s);
        match self.op(t) {
            Some((Op::Binary(o, x, y), _)) => match o {
                Binary::MaxSigned if s.sign => go(*x) || go(*y),
                Binary::MaxUnsigned | Binary::Or if !s.sign => go(*x) || go(*y),
                Binary::MinSigned if s.sign => go(*x) && go(*y),
                Binary::MinUnsigned if !s.sign => go(*x) && go(*y),
                _ => false,
            },
            Some((Op::Select(_, x, y), _)) => go(*x) && go(*y),
            Some((Op::Convert(Convert::ExtendUnsigned, x, _), _)) if !s.sign => go(*x),
            Some((Op::Convert(Convert::ExtendSigned, x, _), _)) if s.sign => go(*x),
            _ => false,
        }
    }

    /// A parameter of a block is at most the target if everything is that it gets. For a loop this is
    /// induction: what is to be shown may be used for the round before.
    fn through_ways(&self, v: Value, t: Value, c: i128, s: &Search) -> bool {
        let (of_v, of_t) = (self.home[v.index()], self.home[t.index()]);
        // One of the two is a parameter, and the other one is the same number in each round, or a
        // parameter that goes along.
        let stays = |x: Value, of: Block, home: Block| self.constant(x).is_some() || of != home && self.ways.dominates(of, home);
        let home = match (of_v, of_t) {
            ((b, None), (d, None)) if b == d => b,
            ((b, None), (d, _)) if stays(t, d, b) => b,
            ((b, _), (d, None)) if stays(v, b, d) => d,
            _ => return false,
        };
        if home.0 == 0 {
            return false;
        }
        let place = |x: Value| self.f.blocks[home.index()].params.iter().position(|p| *p == x);
        let (k, j) = (place(v), place(t));
        if s.claims.borrow().iter().any(|x| x.0 == v && x.1 == t) {
            return false;
        }
        s.claims.borrow_mut().push((v, t, c));
        let all = self.before[home.index()].iter().all(|&(from, way)| {
            let args = &self.f.blocks[from.index()].end.target(way).args;
            self.at_most(k.map_or(v, |k| args[k]), j.map_or(t, |j| args[j]), c, from, s)
        });
        s.claims.borrow_mut().pop();
        all
    }

    /// Whether `a` is at most `b + c` in a block.
    fn less(&self, a: Value, b: Value, c: i128, at: Block, sign: bool) -> bool {
        // Bounds of constants say all that there is to say about them.
        if self.ty(a).bits() > 64 || self.constant(a).is_some() && self.constant(b).is_some() {
            return false;
        }
        // The bounds of a number say nearly all about how it compares with a constant.
        let steps = if self.constant(a).is_some() || self.constant(b).is_some() { STEPS_TO_CONSTANT } else { STEPS };
        let s = Search { sign, fuel: Cell::new(steps), depth: Cell::new(0), claims: Default::default(), failed: Default::default() };
        self.at_most(a, b, c, at, &s)
    }

    /// Whether a comparison holds in a block, if that is known.
    pub fn decide(&self, p: Compare, a: Value, b: Value, at: Block) -> Option<bool> {
        use Compare::*;
        if !self.ty(a).is_int() {
            return None;
        }
        let (x, y) = (self.at(a, at), self.at(b, at));
        match p {
            Equal | NotEqual => {
                let differ = x.uhi < y.ulo || y.uhi < x.ulo || x.shi < y.slo || y.shi < x.slo || [false, true].iter().any(|s| self.less(a, b, -1, at, *s) || self.less(b, a, -1, at, *s));
                let same = x.number().is_some() && x.number() == y.number();
                if differ { Some(p == NotEqual) } else if same { Some(p == Equal) } else { None }
            }
            GreaterSigned | GreaterEqualSigned | GreaterUnsigned | GreaterEqualUnsigned => self.decide(crate::rules::exchanged(p), b, a, at),
            _ => {
                let sign = matches!(p, LessSigned | LessEqualSigned);
                let strict = matches!(p, LessSigned | LessUnsigned) as i128;
                if x.uhi < y.ulo && !sign || x.shi < y.slo && sign || self.less(a, b, -strict, at, sign) {
                    Some(true)
                } else if (x.ulo > y.uhi || x.ulo == y.uhi && strict == 1) && !sign || (x.slo > y.shi || x.slo == y.shi && strict == 1) && sign || self.less(b, a, strict - 1, at, sign) {
                    Some(false)
                } else {
                    None
                }
            }
        }
    }
}

/// How many steps a search for a proof has.
const STEPS: u32 = 120;
/// The same for a constant. In 286,000 searches of that kind, one found something, in its first step.
const STEPS_TO_CONSTANT: u32 = 6;

/// One search for a proof.
struct Search {
    sign: bool,
    /// How many steps are left.
    fuel: Cell<u32>,
    depth: Cell<u32>,
    /// What is being shown about parameters of blocks: the first is at most the second and a number.
    claims: RefCell<Vec<(Value, Value, i128)>>,
    /// What could not be shown in a block, with the largest number for which it was tried.
    failed: RefCell<HashMap<(Value, Value, Block), i128>>,
}

fn of_facts(f: &Facts, ty: Type) -> Range {
    f.range.map_or(Range::all(ty), |r| Range::unsigned(ty, r.0, r.1))
}

/// Where a number is that compares like this with one in a range.
pub fn bounds(p: Compare, x: Range, ty: Type) -> Range {
    use Compare::*;
    let all = Range::all(ty);
    match p {
        Equal => x,
        NotEqual => all,
        LessSigned => Range { shi: x.shi.saturating_sub(1), ..all }.agreed(ty),
        LessEqualSigned => Range { shi: x.shi, ..all }.agreed(ty),
        GreaterSigned => Range { slo: x.slo.saturating_add(1), ..all }.agreed(ty),
        GreaterEqualSigned => Range { slo: x.slo, ..all }.agreed(ty),
        LessUnsigned => Range { uhi: x.uhi.saturating_sub(1), ..all }.agreed(ty),
        LessEqualUnsigned => Range { uhi: x.uhi, ..all }.agreed(ty),
        GreaterUnsigned => Range { ulo: x.ulo.saturating_add(1), ..all }.agreed(ty),
        GreaterEqualUnsigned => Range { ulo: x.ulo, ..all }.agreed(ty),
    }
}

/// Jumps to the next bound that the number is compared with, or to the end.
fn wider(old: Range, new: Range, ty: Type, stops: Option<&Stops>) -> Range {
    let (all, none) = (Range::all(ty), Stops::default());
    let s = stops.unwrap_or(&none);
    let mut r = new;
    if new.ulo < old.ulo {
        r.ulo = s.unsigned.iter().rev().copied().find(|s| *s <= new.ulo).unwrap_or(all.ulo);
    }
    if new.uhi > old.uhi {
        r.uhi = s.unsigned.iter().copied().find(|s| *s >= new.uhi).unwrap_or(all.uhi);
    }
    if new.slo < old.slo {
        r.slo = s.signed.iter().rev().copied().find(|s| *s <= new.slo).unwrap_or(all.slo);
    }
    if new.shi > old.shi {
        r.shi = s.signed.iter().copied().find(|s| *s >= new.shi).unwrap_or(all.shi);
    }
    r
}

/// The bounds of the exact result if it fits the type for all numbers. If it is known that it `fits`,
/// what would not is left out.
fn exact(o: Overflowing, x: Range, y: Range, ty: Type, fits: bool) -> Option<Range> {
    use Overflowing::*;
    let corners = |f: fn(i128, i128) -> Option<i128>| {
        let all = [f(x.slo, y.slo)?, f(x.slo, y.shi)?, f(x.shi, y.slo)?, f(x.shi, y.shi)?];
        let (lo, hi) = (*all.iter().min()?, *all.iter().max()?);
        (fits && lo <= most(ty) && hi >= least(ty) || lo >= least(ty) && hi <= most(ty)).then(|| Range::signed(ty, lo.max(least(ty)), hi.min(most(ty))))
    };
    let whole = |lo: Option<Bits>, hi: Option<Bits>| {
        let hi = hi.filter(|h| *h <= mask(ty)).or(fits.then_some(mask(ty)))?;
        lo.filter(|l| *l <= hi).map(|l| Range::unsigned(ty, l, hi))
    };
    match o {
        AddSigned => corners(i128::checked_add),
        SubSigned => corners(i128::checked_sub),
        MulSigned => corners(i128::checked_mul),
        AddUnsigned => whole(x.ulo.checked_add(y.ulo), x.uhi.checked_add(y.uhi)),
        SubUnsigned if fits && x.uhi >= y.ulo => Some(Range::unsigned(ty, x.ulo.saturating_sub(y.uhi), x.uhi - y.ulo)),
        SubUnsigned => (x.ulo >= y.uhi).then(|| Range::unsigned(ty, x.ulo - y.uhi, x.uhi - y.ulo)),
        MulUnsigned => whole(x.ulo.checked_mul(y.ulo), x.uhi.checked_mul(y.uhi)),
    }
}

/// The bounds of the result of an operation with one.
fn of_op(op: &Op, ty: Type, at: impl Fn(Value) -> Range, of: impl Fn(Value) -> Type) -> Range {
    use Overflowing::*;
    let all = Range::all(ty);
    // The next number that has only ones.
    let ones = |n: Bits| if n == 0 { 0 } else { Bits::MAX >> n.leading_zeros() };
    match op {
        Op::Int(_, n) => Range::one(ty, *n),
        Op::Compare(..) | Op::FloatCompare(..) => Range::unsigned(ty, 0, 1),
        Op::Load(_, _, a) => a.range.map_or(all, |r| Range::unsigned(ty, r.0, r.1)),
        Op::Select(_, a, b) => at(*a).or(at(*b)),
        Op::Unary(o, a) => {
            let x = at(*a);
            match o {
                Unary::CountOnes | Unary::LeadingZeros | Unary::TrailingZeros => Range::unsigned(ty, 0, ty.bits() as Bits),
                Unary::Not => Range { ulo: !x.uhi & mask(ty), uhi: !x.ulo & mask(ty), slo: !x.shi, shi: !x.slo }.agreed(ty),
                Unary::Neg if x.slo > least(ty) => Range::signed(ty, -x.shi, -x.slo),
                _ => all,
            }
        }
        Op::Convert(how, a, _) => {
            let (x, from) = (at(*a), of(*a));
            if !from.is_int() {
                return all;
            }
            match how {
                Convert::ExtendUnsigned => Range::unsigned(ty, x.ulo, x.uhi),
                Convert::ExtendSigned => Range::signed(ty, x.slo, x.shi),
                Convert::Reduce => {
                    let mut r = all;
                    if x.uhi <= mask(ty) {
                        r = r.and(Range::unsigned(ty, x.ulo, x.uhi), ty);
                    }
                    if x.slo >= least(ty) && x.shi <= most(ty) {
                        r = r.and(Range::signed(ty, x.slo, x.shi), ty);
                    }
                    r
                }
                _ => all,
            }
        }
        Op::Binary(o, a, b) => {
            let (x, y) = (at(*a), at(*b));
            let either = |s, u| {
                let r = exact(s, x, y, ty, false).unwrap_or(all);
                exact(u, x, y, ty, false).map_or(r, |q| r.and(q, ty))
            };
            match o {
                Binary::Add => {
                    let r = either(AddSigned, AddUnsigned);
                    // It wraps around for all numbers, as when a constant is taken away.
                    match (x.ulo.checked_add(y.ulo), x.uhi.checked_add(y.uhi)) {
                        (Some(lo), Some(hi)) if ty.bits() < 128 && lo > mask(ty) => r.and(Range::unsigned(ty, lo & mask(ty), hi & mask(ty)), ty),
                        _ => r,
                    }
                }
                Binary::Sub => either(SubSigned, SubUnsigned),
                Binary::Mul => either(MulSigned, MulUnsigned),
                Binary::DivUnsigned => Range::unsigned(ty, x.ulo / y.uhi.max(1), x.uhi / y.ulo.max(1)),
                Binary::RemUnsigned => if x.uhi < y.ulo { x } else { Range::unsigned(ty, 0, x.uhi.min(y.uhi.max(1) - 1)) },
                Binary::DivSigned if y.slo > 0 => Range::signed(ty, (x.slo / y.slo).min(x.slo / y.shi), (x.shi / y.slo).max(x.shi / y.shi)),
                Binary::RemSigned if y.slo > 0 => Range::signed(ty, if x.slo >= 0 { 0 } else { x.slo.max(1 - y.shi) }, if x.shi <= 0 { 0 } else { x.shi.min(y.shi - 1) }),
                Binary::And => Range::unsigned(ty, 0, x.uhi.min(y.uhi)),
                Binary::Or => Range::unsigned(ty, x.ulo.max(y.ulo), ones(x.uhi | y.uhi)),
                Binary::Xor => Range::unsigned(ty, 0, ones(x.uhi | y.uhi)),
                Binary::Shl if let Some(k) = y.number() => {
                    let k = k as u32 % ty.bits();
                    if x.uhi <= mask(ty) >> k { Range::unsigned(ty, x.ulo << k, x.uhi << k) } else { all }
                }
                Binary::ShrUnsigned => match y.number() {
                    Some(k) => Range::unsigned(ty, x.ulo >> (k as u32 % ty.bits()), x.uhi >> (k as u32 % ty.bits())),
                    None => Range::unsigned(ty, 0, x.uhi),
                },
                Binary::ShrSigned => match y.number() {
                    Some(k) => Range::signed(ty, x.slo >> (k as u32 % ty.bits()), x.shi >> (k as u32 % ty.bits())),
                    None => Range::signed(ty, x.slo.min(0), x.shi.max(-1)),
                },
                Binary::MinUnsigned => Range::unsigned(ty, x.ulo.min(y.ulo), x.uhi.min(y.uhi)),
                Binary::MaxUnsigned => Range::unsigned(ty, x.ulo.max(y.ulo), x.uhi.max(y.uhi)),
                Binary::MinSigned => Range::signed(ty, x.slo.min(y.slo), x.shi.min(y.shi)),
                Binary::MaxSigned => Range::signed(ty, x.slo.max(y.slo), x.shi.max(y.shi)),
                _ => all,
            }
        }
        _ => all,
    }
}

/// Gives each way a block of its own if it comes from a block with several ways and leads to one with
/// several. What the way says is known in that block. `flow` removes those that stay empty.
fn split(f: &mut Function) {
    let ways = crate::flow::ways_in(f);
    for p in 0..f.blocks.len() {
        let targets = f.blocks[p].end.targets();
        if targets.len() < 2 {
            continue;
        }
        let shared: Vec<usize> = targets.iter().enumerate().filter(|t| ways[t.1.block.index()] > 1).map(|t| t.0).collect();
        for k in shared {
            crate::memory::on_way(f, p, k, Vec::new());
        }
    }
}

/// Uses what is known about numbers.
pub fn ranges(f: &mut Function, m: &Module) {
    split(f);
    let ways = Dominance::new(f);
    let mut found: Vec<(Block, usize, Better)> = Vec::new();
    let mut decided: Vec<(Block, usize)> = Vec::new();
    {
        let r = Ranges::new(f, m, &ways);
        for &b in &ways.order {
            // A comparison may be open where it is made, and decided where it is used.
            if let End::Branch(c, ..) = f.blocks[b.index()].end
                && r.home[c.index()].0 != b
                && let Some((Op::Compare(p, x, y), _)) = r.op(c)
                && let Some(yes) = r.decide(*p, *x, *y, b) {
                    decided.push((b, !yes as usize));
                }
            for (i, x) in f.blocks[b.index()].insts.iter().enumerate() {
                if let Some(better) = r.better(x, b) {
                    found.push((b, i, better));
                }
            }
        }
    }
    for (b, way) in decided {
        let end = &mut f.blocks[b.index()].end;
        *end = End::Jump(end.targets()[way].clone());
    }
    // From the end of each block, so that places stay right.
    for (b, i, better) in found.into_iter().rev() {
        let block = &mut f.blocks[b.index()];
        let at = block.insts[i].at;
        match better {
            Better::Op(op) => block.insts[i].op = op,
            Better::Flag(over) => {
                let Op::Overflowing(o, x, y) = block.insts[i].op else { unreachable!("it has a flag") };
                use Overflowing::*;
                let plain = match o {
                    AddSigned | AddUnsigned => Binary::Add,
                    SubSigned | SubUnsigned => Binary::Sub,
                    MulSigned | MulUnsigned => Binary::Mul,
                };
                let flag = block.insts[i].results.pop().expect("the flag");
                block.insts[i].op = Op::Binary(plain, x, y);
                block.insts.insert(i + 1, Inst { results: vec![flag], op: Op::Int(Type::I8, over as Bits), at });
            }
            // The same in half the width, where a processor has an instruction for it.
            Better::Half(o, x, y) => {
                let n = f.values.len() as u32;
                f.values.extend([Type::I64; 3]);
                let (p, q, r) = (Value(n), Value(n + 1), Value(n + 2));
                block.insts[i].op = Op::Convert(Convert::ExtendUnsigned, r, Type::I128);
                let inst = |v, op| Inst { results: vec![v], op, at };
                block.insts.splice(i..i, [inst(p, Op::Convert(Convert::Reduce, x, Type::I64)), inst(q, Op::Convert(Convert::Reduce, y, Type::I64)), inst(r, Op::Binary(o, p, q))]);
            }
        }
    }
    promote::remove_unreached(f);
}

enum Better {
    Op(Op),
    /// It overflows, or it does not.
    Flag(bool),
    Half(Binary, Value, Value),
}

impl Ranges<'_> {
    fn better(&self, x: &Inst, b: Block) -> Option<Better> {
        let ty = self.ty(*x.results.first()?);
        if !ty.is_int() || matches!(x.op, Op::Int(..)) {
            return None;
        }
        let small = |v: &Value| self.at(*v, b);
        let op = match &x.op {
            Op::Overflowing(o, a, c) => {
                use Overflowing::*;
                let never = exact(*o, small(a), small(c), ty, false).is_some() || self.counts(*o, *a, *c, b) || *o == SubUnsigned && self.less(*c, *a, 0, b, false);
                let always = *o == SubUnsigned && self.less(*a, *c, -1, b, false) || *o == AddUnsigned && ty.bits() < 128 && small(a).ulo + small(c).ulo > mask(ty);
                return if never { Some(Better::Flag(false)) } else if always { Some(Better::Flag(true)) } else { None };
            }
            Op::Compare(p, a, c) => Op::Int(Type::I8, self.decide(*p, *a, *c, b)? as Bits),
            op if op.does() == Does::Nothing && self.range[x.results[0].index()].is_some_and(|r| r.number().is_some()) => Op::Int(ty, self.range[x.results[0].index()]?.number()?),
            Op::Binary(o, a, c) => {
                let (p, q) = (small(a), small(c));
                let positive = p.not_negative() && q.not_negative();
                match o {
                    Binary::DivUnsigned | Binary::RemUnsigned | Binary::Mul if ty == Type::I128 && p.uhi.max(q.uhi) <= u64::MAX as Bits && (*o != Binary::Mul || p.uhi.saturating_mul(q.uhi) <= u64::MAX as Bits) => return Some(Better::Half(*o, *a, *c)),
                    Binary::DivSigned if positive => Op::Binary(Binary::DivUnsigned, *a, *c),
                    Binary::RemSigned if positive => Op::Binary(Binary::RemUnsigned, *a, *c),
                    Binary::ShrSigned if p.not_negative() => Op::Binary(Binary::ShrUnsigned, *a, *c),
                    Binary::RemUnsigned if p.uhi < q.ulo => self.copy(*a),
                    // Everything that the mask lets through is all there is.
                    Binary::And if q.number().is_some_and(|n| n & (n + 1) == 0 && n < mask(ty) && p.uhi <= n) => self.copy(*a),
                    Binary::MinUnsigned | Binary::MinSigned | Binary::MaxUnsigned | Binary::MaxSigned => {
                        let less = if matches!(o, Binary::MinUnsigned | Binary::MaxUnsigned) { Compare::LessEqualUnsigned } else { Compare::LessEqualSigned };
                        let first = self.decide(less, *a, *c, b)?;
                        self.copy(if first == matches!(o, Binary::MinUnsigned | Binary::MinSigned) { *a } else { *c })
                    }
                    _ => return None,
                }
            }
            Op::Convert(Convert::ExtendSigned, a, to) if small(a).not_negative() => Op::Convert(Convert::ExtendUnsigned, *a, *to),
            _ => return None,
        };
        Some(Better::Op(op))
    }
    /// Whether a counter cannot overflow, because it is never more than another number of its loop that is
    /// far from the end.
    fn counts(&self, o: Overflowing, a: Value, by: Value, b: Block) -> bool {
        let sign = match o {
            Overflowing::AddSigned => true,
            Overflowing::AddUnsigned => false,
            _ => return false,
        };
        let (home, None) = self.home[a.index()] else { return false };
        let (ty, by) = (self.ty(a), self.at(by, b));
        if home.0 == 0 || ty.bits() > 64 || by.slo < 0 || by.shi > 1 << 16 {
            return false;
        }
        self.f.blocks[home.index()].params.iter().any(|q| {
            if *q == a || self.ty(*q) != ty {
                return false;
            }
            let r = self.at(*q, b);
            let room = if sign { r.shi <= most(ty) - by.shi } else { r.uhi <= mask(ty) - by.uhi };
            // For a number without a sign, `by` is small and not negative either way.
            room && self.less(a, *q, 0, b, sign)
        })
    }

    /// An operation that gives a value again. `simplify` puts the value in its place.
    fn copy(&self, v: Value) -> Op {
        Op::Binary(Binary::Or, v, v)
    }
}

/// For tests: the bounds of the result of a pure operation on numbers in these bounds.
pub fn bounds_of(op: &Op, ty: Type, at: impl Fn(Value) -> Range, of: impl Fn(Value) -> Type) -> Range {
    of_op(op, ty, at, of)
}
/// The same for the exact result of an operation that may overflow: if it never does, or if it is known
/// that it has not.
pub fn exact_bounds(o: Overflowing, x: Range, y: Range, ty: Type, fits: bool) -> Option<Range> {
    exact(o, x, y, ty, fits)
}
