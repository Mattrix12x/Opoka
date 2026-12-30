//! Goes through a function once, from the entry on, and makes each operation as simple as it can be
//! where it stands. Numbers that are known are calculated, rules are applied, what has been calculated
//! on every way to a place is used again, addresses are taken together, data that never changes is read
//! now, and what a branch has tested is known behind it.

use crate::rules::{commutes, exchanged, opposite, Becomes, Rules, Site};
use opoka_lir::dominance::Dominance;
use opoka_lir::fold::{self, signed, Bits};
use opoka_lir::*;
use rustc_hash::FxHashMap as HashMap;

/// Simplifies a function.
pub fn simplify(f: &mut Function, m: &Module, rules: &Rules) {
    let ways = Dominance::new(f);
    let mut before = vec![Vec::new(); f.blocks.len()];
    for b in &ways.order {
        for t in f.blocks[b.index()].end.targets() {
            before[t.block.index()].push(*b);
        }
    }
    let count = f.values.len();
    let mut w = Walk {
        m,
        rules,
        slots: f.slots.clone(),
        ways,
        ops: vec![None; count],
        boolean: booleans(f, m),
        solid: vec![false; count],
        values: std::mem::take(&mut f.values),
        table: HashMap::default(),
        instead: (0..count as u32).map(Value).collect(),
        known: HashMap::default(),
        here: Block(0),
        loc: Loc::default(),
        out: Vec::new(),
        depth: 0,
    };
    for (v, p) in f.blocks[0].params.iter().zip(&f.signature.params) {
        w.solid[v.index()] = p.facts.non_null;
    }
    for i in 0..w.ways.order.len() {
        let b = w.ways.order[i];
        w.here = b;
        w.loc = Loc::default();
        if let [p] = before[b.index()][..] {
            w.entered(&f.blocks[p.index()].end, b);
        }
        for inst in std::mem::take(&mut f.blocks[b.index()].insts) {
            w.inst(inst);
        }
        let block = &mut f.blocks[b.index()];
        w.loc = block.at;
        let end = std::mem::replace(&mut block.end, End::Unreachable);
        block.end = w.end(end);
        block.insts = std::mem::take(&mut w.out);
    }
    f.values = w.values;
    // Blocks that nothing leads to any more still name values that are gone.
    promote::remove_unreached(f);
}

/// The smallest and the largest number with a sign whose product with `n` fits the type.
pub fn fits_times(n: i128, ty: Type) -> (i128, i128) {
    // Division rounds toward zero, which is inwards at both ends.
    let (a, b) = (fold::least(ty) / n, fold::most(ty) / n);
    if n > 0 { (a, b) } else { (b, a.min(fold::most(ty))) }
}

/// Which values are always 0 or 1. Parameters of blocks are if everything that they get is.
fn booleans(f: &Function, m: &Module) -> Vec<bool> {
    let mut is = vec![false; f.values.len()];
    let in_range = |r: Option<(u128, u128)>| r.is_some_and(|r| r.1 <= 1);
    // Those that depend on others start as true, and lose it if one of the others is not.
    let mut open: Vec<(Value, Vec<Value>)> = Vec::new();
    for (i, b) in f.blocks.iter().enumerate() {
        for (k, p) in b.params.iter().enumerate() {
            is[p.index()] = f.ty(*p) == Type::I8 && (i > 0 || in_range(f.signature.params[k].facts.range));
        }
        for x in &b.insts {
            match &x.op {
                Op::Call(c, _) => {
                    let s = match c {
                        Callee::Known(g) => &m.functions[g.index()].signature,
                        Callee::Pointer(_, s) => s,
                    };
                    for (r, p) in x.results.iter().zip(&s.results) {
                        is[r.index()] = in_range(p.facts.range);
                    }
                }
                Op::Overflowing(..) => is[x.results[1].index()] = true,
                op => {
                    let Some(r) = x.results.first() else { continue };
                    if let Some(of) = boolean(op, f.ty(*r)) {
                        is[r.index()] = true;
                        open.push((*r, of));
                    }
                }
            }
        }
        for t in b.end.targets() {
            open.extend(f.blocks[t.block.index()].params.iter().zip(&t.args).map(|(p, a)| (*p, vec![*a])));
        }
    }
    let mut again = true;
    while std::mem::take(&mut again) {
        for (v, of) in &open {
            if is[v.index()] && of.iter().any(|x| !is[x.index()]) {
                is[v.index()] = false;
                again = true;
            }
        }
    }
    is
}

/// Whether the result is always 0 or 1, if these values are.
fn boolean(op: &Op, ty: Type) -> Option<Vec<Value>> {
    if ty != Type::I8 {
        return None;
    }
    match op {
        Op::Int(_, 0 | 1) | Op::Compare(..) | Op::FloatCompare(..) => Some(Vec::new()),
        Op::Binary(Binary::And | Binary::Or | Binary::Xor, a, b) => Some(vec![*a, *b]),
        Op::Select(_, a, b) => Some(vec![*a, *b]),
        Op::Load(_, _, a) => a.range.filter(|r| r.1 <= 1).map(|_| Vec::new()),
        _ => None,
    }
}

/// What a comparison of two numbers that holds says about another one of the same two.
pub fn implied(p: Compare, q: Compare) -> Option<bool> {
    // All ways in which two numbers can be ordered, with and without sign.
    const PAIRS: [(Bits, Bits); 5] = [(1, 1), (0, 1), (1, 0), (0, 0x80), (0x80, 0)];
    let mut answers = PAIRS.iter().filter(|x| fold::holds(p, Type::I8, x.0, x.1)).map(|x| fold::holds(q, Type::I8, x.0, x.1));
    let first = answers.next()?;
    answers.all(|x| x == first).then_some(first)
}

#[derive(Clone)]
enum Found {
    Values(Vec<Value>),
    /// A comparison that holds, or does not.
    Bit(bool),
}

struct Walk<'a> {
    m: &'a Module,
    rules: &'a Rules,
    slots: Vec<SlotData>,
    ways: Dominance,
    values: Vec<Type>,
    /// The operation of each value that is the only result of a pure one.
    ops: Vec<Option<Op>>,
    /// Always 0 or 1.
    boolean: Vec<bool>,
    /// Never null.
    solid: Vec<bool>,
    /// What has been calculated, and where; or what is known about it there.
    table: HashMap<Op, Vec<(Block, Found)>>,
    /// What stands for each value that is gone.
    instead: Vec<Value>,
    /// Numbers that values are equal to in a block and in all that it dominates.
    known: HashMap<Value, Vec<(Block, Bits)>>,
    here: Block,
    loc: Loc,
    out: Vec<Inst>,
    depth: u32,
}

impl Site for Walk<'_> {
    fn ty(&self, v: Value) -> Type {
        self.values[v.index()]
    }
    fn op(&self, v: Value) -> Option<&Op> {
        self.ops[v.index()].as_ref()
    }
    fn make(&mut self, op: Op, ty: Type) -> Value {
        self.pure(op, &[ty])[0]
    }
}

impl Walk<'_> {
    /// What stands for a value where the walk is.
    fn now(&mut self, v: Value) -> Value {
        let v = self.instead[v.index()];
        let known = self.known.get(&v).and_then(|list| list.iter().rev().find(|k| self.ways.dominates(k.0, self.here)));
        match known {
            Some(&(_, n)) => self.int(self.ty(v), n),
            None => v,
        }
    }
    fn constant(&self, v: Value) -> Option<Bits> {
        match self.ops[v.index()] {
            Some(Op::Int(_, n)) => Some(n),
            Some(Op::Float(_, n)) => Some(n as Bits),
            _ => None,
        }
    }
    fn int(&mut self, ty: Type, n: Bits) -> Value {
        self.make(Op::Int(ty, n & fold::mask(ty)), ty)
    }
    fn bit(&mut self, b: bool) -> Value {
        self.int(Type::I8, b as Bits)
    }

    fn inst(&mut self, inst: Inst) {
        let mut op = inst.op;
        op.uses_mut(&mut |v| *v = self.now(*v));
        self.loc = inst.at;
        let pure = match &mut op {
            Op::Load(ty, a, how) if !how.volatile => {
                *a = self.address(*a, ty.size());
                match self.data(*ty, *a) {
                    Some(op) => return self.replace(&inst.results, op),
                    // What never changes is the same each time.
                    None => how.constant,
                }
            }
            op => matches!(op.does(), Does::Nothing | Does::NothingHere) && !matches!(op, Op::Asm(_)),
        };
        if pure {
            return self.replace(&inst.results, op);
        }
        let size = match &op {
            Op::Load(ty, ..) | Op::AtomicLoad(ty, ..) => ty.size(),
            Op::Store(v, ..) | Op::AtomicStore(v, ..) | Op::AtomicUpdate(_, _, v, _) | Op::AtomicExchange(_, v, ..) => self.ty(*v).size(),
            _ => 0,
        };
        if let Some(&a) = op.address() {
            *op.address_mut().expect("it has one") = self.address(a, size);
        }
        // A call through a pointer to a function that is known.
        if let Op::Call(Callee::Pointer(p, s), args) = &op
            && let Some(Op::Func(g)) = self.ops[p.index()] {
                let of = &self.m.functions[g.index()].signature;
                if s.fits(of) {
                    op = Op::Call(Callee::Known(g), args.clone());
                }
            }
        self.out.push(Inst { op, ..inst });
    }

    fn replace(&mut self, results: &[Value], op: Op) {
        let types: Vec<Type> = results.iter().map(|r| self.ty(*r)).collect();
        let new = self.pure(op, &types);
        for (r, v) in results.iter().zip(new) {
            self.instead[r.index()] = v;
        }
    }

    /// The results of a pure operation: what it is equal to, or itself as a new instruction.
    fn pure(&mut self, op: Op, types: &[Type]) -> Vec<Value> {
        self.depth += 1;
        let results = self.find(op, types);
        self.depth -= 1;
        results
    }
    fn find(&mut self, mut op: Op, types: &[Type]) -> Vec<Value> {
        self.sort(&mut op);
        // Rules get simpler each time; the limit is there for rules that others have written.
        if self.depth < 50 {
            let known = |v: Value| self.constant(v);
            if !matches!(op, Op::Int(..) | Op::Float(..))
                && let Some((low, more)) = fold::evaluate(&op, |v| self.values[v.index()], known)
                && !types.iter().any(|t| matches!(t, Type::Vector(..))) {
                    let first = self.number(types[0], low);
                    return match more {
                        Some(n) => vec![first, self.int(types[1], n)],
                        None => vec![first],
                    };
                }
            if let Some(found) = self.special(&op, types) {
                return found;
            }
            if let [ty] = types {
                let rules = self.rules;
                match rules.apply(&op, *ty, self) {
                    Some((_, Becomes::Value(v))) => return vec![v],
                    Some((_, Becomes::Op(op))) => return self.pure(op, types),
                    None => {}
                }
            }
        }
        // The last one says the most: that of a branch comes after the comparison itself.
        if let Some(found) = self.table.get(&op).and_then(|l| l.iter().rev().find(|x| self.ways.dominates(x.0, self.here))) {
            return match found.1.clone() {
                Found::Values(v) => v.into_iter().map(|v| self.now(v)).collect(),
                Found::Bit(b) => vec![self.bit(b)],
            };
        }
        let results: Vec<Value> = types.iter().map(|t| {
            self.values.push(*t);
            Value(self.values.len() as u32 - 1)
        }).collect();
        for r in &results {
            self.ops.push(None);
            self.instead.push(*r);
            self.boolean.push(false);
            self.solid.push(false);
        }
        if let [r] = results[..] {
            self.boolean[r.index()] = boolean(&op, types[0]).is_some_and(|of| of.iter().all(|v| self.boolean[v.index()]));
            self.solid[r.index()] = matches!(op, Op::Func(_) | Op::Address(Address { base: Base::Slot(_) | Base::Data(_), .. }));
            self.ops[r.index()] = Some(op.clone());
        } else if let Op::Overflowing(..) = op {
            self.boolean[results[1].index()] = true;
        }
        self.table.entry(op.clone()).or_default().push((self.here, Found::Values(results.clone())));
        self.out.push(Inst { results: results.clone(), op, at: self.loc });
        results
    }
    fn number(&mut self, ty: Type, n: Bits) -> Value {
        self.make(if ty.is_float() { Op::Float(ty, n as u64) } else { Op::Int(ty, n) }, ty)
    }

    /// Brings operands whose order does not matter into one order: constants to the right.
    fn sort(&self, op: &mut Op) {
        let later = |v: Value| (self.constant(v).is_some(), v);
        match op {
            Op::Binary(o, a, b) if commutes(*o) && later(*a) > later(*b) => std::mem::swap(a, b),
            Op::Overflowing(Overflowing::AddSigned | Overflowing::AddUnsigned | Overflowing::MulSigned | Overflowing::MulUnsigned, a, b) if later(*a) > later(*b) => std::mem::swap(a, b),
            Op::Compare(o, a, b) if later(*a) > later(*b) => {
                *o = exchanged(*o);
                std::mem::swap(a, b);
            }
            _ => {}
        }
    }

    /// An address with everything that is known about its base, if that stays inside.
    fn address(&self, mut a: Address, bytes: u32) -> Address {
        while let Base::Value(v) = a.base
            && let Some(Op::Address(b)) = &self.ops[v.index()]
            && let Some(offset) = b.offset.checked_add(a.offset) {
                let next = Address { base: b.base, offset };
                if !self.inside(next, bytes) {
                    break;
                }
                a = next;
            }
        a
    }
    /// Whether the verifier lets so many bytes be reached there.
    fn inside(&self, a: Address, bytes: u32) -> bool {
        let size = match a.base {
            Base::Value(_) => return true,
            Base::Slot(s) => self.slots[s.index()].size as i64,
            Base::Data(d) => {
                let d = &self.m.data[d.index()];
                if d.linkage == Linkage::Import { i64::MAX } else { d.bytes.len() as i64 }
            }
        };
        a.offset >= 0 && a.offset as i64 + bytes as i64 <= size
    }

    /// What a load gives if it reads data that never changes.
    fn data(&self, ty: Type, a: Address) -> Option<Op> {
        let Base::Data(d) = a.base else { return None };
        let d = &self.m.data[d.index()];
        if d.writable || d.linkage == Linkage::Import || !self.inside(a, ty.size()) || matches!(ty, Type::Vector(..)) {
            return None;
        }
        let (from, to) = (a.offset as u32, a.offset as u32 + ty.size());
        if let Some((at, symbol)) = d.addresses.iter().find(|x| x.0 < to && from < x.0 + 8) {
            if *at != from || ty != PTR {
                return None;
            }
            return match symbol {
                Symbol::Func(f) => Some(Op::Func(*f)),
                Symbol::Data(d, k) => Some(Address { base: Base::Data(*d), offset: *k }).filter(|a| self.inside(*a, 0)).map(Op::Address),
            };
        }
        let n = d.bytes[from as usize..to as usize].iter().rev().fold(0, |n: Bits, b| n << 8 | *b as Bits);
        Some(if ty.is_float() { Op::Float(ty, n as u64) } else { Op::Int(ty, n) })
    }

    /// What rules do not say: about pointers, addresses, floats and two results.
    fn special(&mut self, op: &Op, types: &[Type]) -> Option<Vec<Value>> {
        let one = |v: Value| Some(vec![v]);
        match *op {
            Op::Address(a) => {
                let better = self.address(a, 0);
                match better {
                    Address { base: Base::Value(v), offset: 0 } => one(v),
                    a2 if a2 != a => Some(self.pure(Op::Address(a2), types)),
                    _ => None,
                }
            }
            Op::Offset(p, n, step) => self.offset(p, n, step, types),
            Op::Select(c, a, b) => {
                if a == b {
                    return one(a);
                }
                if let Some(c) = self.constant(c) {
                    return one(if c != 0 { a } else { b });
                }
                // Null if it is null, and else itself.
                if let Some(Op::Compare(p @ (Compare::Equal | Compare::NotEqual), x, y)) = self.ops[c.index()]
                    && self.ty(x).is_ptr() && [(x, y), (y, x)].contains(&if p == Compare::Equal { (a, b) } else { (b, a) }) {
                        return one(if p == Compare::Equal { b } else { a });
                    }
                if types[0] == Type::I8 && self.boolean[c.index()] {
                    match (self.constant(a), self.constant(b)) {
                        (Some(1), Some(0)) => return one(c),
                        (Some(0), Some(1)) => return one(self.not(c)),
                        // `c and b`, `c or b`, of numbers that are 0 or 1.
                        (None, Some(0)) if self.boolean[a.index()] => return Some(self.pure(Op::Binary(Binary::And, c, a), types)),
                        (Some(1), None) if self.boolean[b.index()] => return Some(self.pure(Op::Binary(Binary::Or, c, b), types)),
                        _ => {}
                    }
                }
                None
            }
            Op::Compare(p, a, b) if !matches!(self.ty(a), Type::Vector(..)) => self.compare(p, a, b),
            Op::Binary(o, a, b) if self.ty(a).is_float() => {
                // The bits of 1.0, of a zero with a sign, and a factor whose reciprocal is exact.
                let (ty, n) = (self.ty(a), self.constant(b)?);
                let (one_, sign) = if ty == Type::F32 { (1.0f32.to_bits() as Bits, 1 << 31) } else { (1.0f64.to_bits() as Bits, 1 << 63) };
                match o {
                    Binary::FloatMul | Binary::FloatDiv if n == one_ => one(a),
                    Binary::FloatAdd if n == sign => one(a),
                    Binary::FloatSub if n == 0 => one(a),
                    Binary::FloatDiv => {
                        let inverse = fold::binary(Binary::FloatDiv, ty, one_, n)?;
                        // A power of two: no other number has only zeros behind the exponent. The
                        // reciprocal has to be normal too.
                        let (fraction, exponent) = if ty == Type::F32 { (n & 0x7f_ffff, inverse >> 23 & 0xff) } else { (n & 0xf_ffff_ffff_ffff, inverse >> 52 & 0x7ff) };
                        let normal = exponent != 0 && exponent != if ty == Type::F32 { 0xff } else { 0x7ff };
                        if fraction != 0 || !normal || n & !sign == 0 {
                            return None;
                        }
                        let inverse = self.number(ty, inverse);
                        Some(self.pure(Op::Binary(Binary::FloatMul, a, inverse), types))
                    }
                    _ => None,
                }
            }
            Op::Binary(Binary::And, a, b) if self.constant(b) == Some(1) && self.boolean[a.index()] => one(a),
            Op::Unary(Unary::FloatNeg, a) if let Some(Op::Unary(Unary::FloatNeg, x)) = self.ops[a.index()] => one(x),
            Op::Convert(how, a, to) => match (how, &self.ops[a.index()]) {
                (Convert::Bits, Some(Op::Convert(Convert::Bits, x, _))) => {
                    let x = *x;
                    if self.ty(x) == to { one(x) } else { Some(self.pure(Op::Convert(Convert::Bits, x, to), types)) }
                }
                (Convert::PtrToInt, Some(Op::Convert(Convert::IntToPtr, x, _))) if self.ty(*x) == to => one(*x),
                _ => None,
            },
            Op::Lane(a, i) => match self.ops[a.index()] {
                Some(Op::Splat(x, _)) => one(x),
                Some(Op::WithLane(_, k, x)) if k == i => one(x),
                Some(Op::WithLane(v, _, _)) => Some(self.pure(Op::Lane(v, i), types)),
                _ => None,
            },
            Op::Overflowing(o, a, b) => {
                use Overflowing::*;
                let same = a == b && matches!(o, SubSigned | SubUnsigned);
                match (o, self.constant(b)) {
                    (AddSigned | AddUnsigned | SubSigned | SubUnsigned, Some(0)) | (MulSigned | MulUnsigned, Some(1)) => Some(vec![a, self.bit(false)]),
                    (MulSigned | MulUnsigned, Some(0)) => Some(vec![b, self.bit(false)]),
                    // The largest number whose product fits is known, so no wide product is needed.
                    (MulUnsigned, Some(n)) => {
                        let ty = types[0];
                        let most = self.int(ty, fold::mask(ty) / n);
                        let low = self.make(Op::Binary(Binary::Mul, a, b), ty);
                        Some(vec![low, self.make(Op::Compare(Compare::GreaterUnsigned, a, most), Type::I8)])
                    }
                    (MulSigned, Some(n)) if types[0] != Type::I128 => {
                        let ty = types[0];
                        let (from, to) = fits_times(signed(ty, n), ty);
                        let (start, width) = (self.int(ty, (from as Bits).wrapping_neg()), self.int(ty, (to - from) as Bits));
                        let low = self.make(Op::Binary(Binary::Mul, a, b), ty);
                        // Both ends with one comparison: what is below the first wraps around.
                        let moved = self.make(Op::Binary(Binary::Add, a, start), ty);
                        Some(vec![low, self.make(Op::Compare(Compare::GreaterUnsigned, moved, width), Type::I8)])
                    }
                    _ if same => Some(vec![self.int(types[0], 0), self.bit(false)]),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The other one of 0 and 1.
    fn not(&mut self, c: Value) -> Value {
        let one = self.bit(true);
        self.make(Op::Binary(Binary::Xor, c, one), Type::I8)
    }

    fn offset(&mut self, p: Value, n: Value, step: u32, types: &[Type]) -> Option<Vec<Value>> {
        let moved = |by: i128| i32::try_from(by).ok();
        // A step that is always the same is part of the address.
        if let Some(n) = self.constant(n) {
            let by = moved(signed(Type::I64, n).checked_mul(step as i128)?)?;
            return Some(self.pure(Op::Address(Address { base: Base::Value(p), offset: by }), types));
        }
        // Constants come last, so that what stands before them can be shared.
        if let Some(Op::Binary(Binary::Add, m, c)) = self.ops[n.index()]
            && let Some(c) = self.constant(c)
            && let Some(by) = moved(signed(Type::I64, c) * step as i128) {
                let base = self.make(Op::Offset(p, m, step), types[0]);
                return Some(self.pure(Op::Address(Address { base: Base::Value(base), offset: by }), types));
            }
        if let Some(Op::Address(a)) = self.ops[p.index()]
            && a.offset != 0 {
                let start = self.make(Op::Address(Address { offset: 0, ..a }), types[0]);
                let base = self.make(Op::Offset(start, n, step), types[0]);
                return Some(self.pure(Op::Address(Address { base: Base::Value(base), offset: a.offset }), types));
            }
        // A factor is part of the step.
        let (m, factor) = match self.ops[n.index()] {
            Some(Op::Binary(Binary::Mul, m, c)) => (m, self.constant(c)?),
            Some(Op::Binary(Binary::Shl, m, c)) => (m, 1 << self.constant(c).filter(|c| *c < 31)?),
            _ => return None,
        };
        let step = factor.checked_mul(step as Bits).filter(|s| *s < 1 << 31)?;
        Some(self.pure(Op::Offset(p, m, step as u32), types))
    }

    fn compare(&mut self, p: Compare, a: Value, b: Value) -> Option<Vec<Value>> {
        let answer = |w: &mut Self, yes: bool| Some(vec![w.bit(yes)]);
        if a == b {
            return answer(self, fold::holds(p, Type::I8, 0, 0));
        }
        // Whether an address is null can be asked without making a number of it.
        if let Some(Op::Convert(Convert::PtrToInt, x, _)) = self.ops[a.index()] {
            let y = match self.ops[b.index()] {
                Some(Op::Convert(Convert::PtrToInt, y, _)) if self.ty(y) == self.ty(x) => Some(y),
                Some(Op::Int(_, n)) => Some(self.int(self.ty(x), n)),
                _ => None,
            };
            if let Some(y) = y {
                return Some(self.pure(Op::Compare(p, x, y), &[Type::I8]));
            }
        }
        if self.ty(a).is_ptr() {
            let place = |v: Value| match self.ops[v.index()] {
                Some(Op::Address(a)) => a,
                _ => v.into(),
            };
            let (x, y) = (place(a), place(b));
            // Different distances from one place are different addresses.
            if x.base == y.base && matches!(p, Compare::Equal | Compare::NotEqual) {
                return answer(self, (x.offset == y.offset) == (p == Compare::Equal));
            }
            if self.constant(b) == Some(0) && self.solid[a.index()] {
                return answer(self, fold::holds(p, Type::I8, 1, 0));
            }
            return None;
        }
        // A number that is 0 or 1, compared with one of them.
        if self.boolean[a.index()]
            && let Some(n @ (0 | 1)) = self.constant(b) {
                match p {
                    Compare::Equal | Compare::NotEqual => return Some(vec![if (n == 1) == (p == Compare::Equal) { a } else { self.not(a) }]),
                    _ => {}
                }
            }
        None
    }

    // ---- branches ----

    /// A condition without what only turns it around, and whether it is turned around.
    fn condition(&self, mut c: Value) -> (Value, bool) {
        let mut turned = false;
        loop {
            let (x, turn) = match self.ops[c.index()] {
                Some(Op::Compare(p @ (Compare::Equal | Compare::NotEqual), x, z)) if self.ty(x) == Type::I8 && self.constant(z) == Some(0) => (x, p == Compare::Equal),
                Some(Op::Binary(Binary::Xor, x, one)) if self.boolean[x.index()] && self.constant(one) == Some(1) => (x, true),
                _ => return (c, turned),
            };
            c = x;
            turned ^= turn;
        }
    }

    fn end(&mut self, mut end: End) -> End {
        end.uses_mut(&mut |v| *v = self.now(*v));
        match end {
            End::Branch(c, yes, no, likely) => {
                let (better, turned) = self.condition(c);
                let (yes, no, likely) = if turned { (no, yes, likely.map(|l| !l)) } else { (yes, no, likely) };
                match self.constant(better) {
                    Some(n) => End::Jump(if n != 0 { yes } else { no }),
                    None => End::Branch(better, yes, no, likely),
                }
            }
            End::Switch(v, cases, other) => match self.constant(v) {
                Some(n) => End::Jump(cases.into_iter().find(|c| c.0 == n).map_or(other, |c| c.1)),
                None => End::Switch(v, cases, other),
            },
            end => end,
        }
    }

    /// Learns what the only way into a block says.
    fn entered(&mut self, before: &End, b: Block) {
        match before {
            End::Branch(c, yes, no, _) if yes.block != no.block => self.holds(*c, yes.block == b, 0),
            End::Switch(v, cases, other) if other.block != b => {
                let mut here = cases.iter().filter(|c| c.1.block == b);
                if let (Some(c), None) = (here.next(), here.next()) {
                    self.equal(*v, c.0);
                }
            }
            _ => {}
        }
    }
    fn equal(&mut self, v: Value, n: Bits) {
        let ty = self.ty(v);
        if self.constant(v).is_none() && !ty.is_float() {
            self.known.entry(v).or_default().push((self.here, n));
        }
    }
    /// Learns that a condition is not 0, or that it is.
    fn holds(&mut self, c: Value, yes: bool, depth: u32) {
        if !yes || self.boolean[c.index()] {
            self.equal(c, yes as Bits);
        }
        match self.ops[c.index()].clone() {
            Some(Op::Compare(p, a, b)) if !matches!(self.ty(a), Type::Vector(..)) => {
                let p = if yes { p } else { opposite(p) };
                for &q in Compare::ALL {
                    if let Some(yes) = implied(p, q) {
                        let mut op = Op::Compare(q, a, b);
                        self.sort(&mut op);
                        self.table.entry(op).or_default().push((self.here, Found::Bit(yes)));
                    }
                }
                if p == Compare::Equal
                    && let Some(n) = self.constant(b) {
                        self.equal(a, n);
                    }
            }
            Some(Op::Binary(Binary::And, a, b)) if yes && depth < 8 => [a, b].iter().for_each(|x| self.holds(*x, true, depth + 1)),
            Some(Op::Binary(Binary::Or, a, b)) if !yes && depth < 8 => [a, b].iter().for_each(|x| self.holds(*x, false, depth + 1)),
            _ => {}
        }
    }
}
