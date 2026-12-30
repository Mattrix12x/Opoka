//! Random functions give the same results before and after they are optimised. They have loops, checks,
//! arithmetic at the edges of its types, calls, some of themselves, and memory that is reached in several
//! ways: by slots and data, by parameters, by pointers that were stored, as other types, in pieces, and with
//! parts that are never or only sometimes written. `RANDOM=n`
//! makes n modules instead of a few.

use opoka_lir::fold::{mask, Bits};
use opoka_lir::run::{Machine, Stop, C};
use opoka_lir::*;
use opoka_opt::{optimise, Options};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 33) as usize % n
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn of<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())]
    }
    /// A number that is likely to matter: small, or at an edge of the type.
    fn number(&mut self, ty: Type) -> Bits {
        let m = mask(ty);
        let small = self.below(12) as Bits;
        match self.below(10) {
            0..=4 => small,
            5 => m - small,
            6 => (m >> 1).wrapping_sub(small / 2) & m,
            7 => (m >> 1) + 1 + small,
            8 => (1 << self.below(ty.bits() as usize)) & m,
            _ => (self.next() as Bits | (self.next() as Bits) << 64) & m,
        }
    }
}

const TYPES: [Type; 4] = [Type::I8, Type::I16, Type::I32, Type::I64];

/// Makes one function. Variables are slots, as in what `opoka-lower` makes.
struct Gen<'r> {
    rng: &'r mut Rng,
    b: Builder,
    vars: Vec<(Slot, Type)>,
    /// Variables that loops count with. Only they change them, so that loops end.
    fixed: Vec<Slot>,
    /// Numbers next to each other. Some are the same memory as other types.
    arrays: Vec<Array>,
    /// Pointers that the function got, to eight `i32`.
    pointers: Vec<Value>,
    /// A slot with the address of an array of eight `i32`.
    stored: Option<Slot>,
    /// The functions that can be called: those before this one, and itself.
    others: Vec<Signature>,
    me: usize,
    calls_itself: u32,
    exits: u32,
}

#[derive(Clone, Copy)]
struct Array {
    base: Base,
    count: u32,
    ty: Type,
    /// Nothing writes to it.
    fixed: bool,
}

/// The data of each module: numbers that never change, and some that do.
const NUMBERS: DataId = DataId(0);
const GLOBAL: DataId = DataId(1);
/// The functions of C that each module has first.
const MALLOC: Func = Func(0);
const FREE: Func = Func(1);
const FIRST: usize = 2;

impl Gen<'_> {
    /// Reads something that has been written, and most times says so.
    fn read(&mut self, ty: Type, a: impl Into<Address>) -> Value {
        let how = Access { written: self.rng.chance(85), ..Access::aligned(ty.size()) };
        self.b.load(ty, a, how)
    }
    fn load(&mut self, ty: Type) -> Value {
        let of: Vec<Slot> = self.vars.iter().filter(|v| v.1 == ty).map(|v| v.0).collect();
        if of.is_empty() || self.rng.chance(15) {
            let n = self.rng.number(ty);
            return self.b.int(ty, n);
        }
        let s = self.rng.of(&of);
        self.read(ty, s)
    }
    fn expression(&mut self, ty: Type, depth: u32) -> Value {
        if depth == 0 || self.rng.chance(25) {
            return self.load(ty);
        }
        match self.rng.below(12) {
            0..=5 => {
                let (a, b) = (self.expression(ty, depth - 1), self.expression(ty, depth - 1));
                use Binary::*;
                let op = self.rng.of(&[Add, Add, Sub, Mul, And, Or, Xor, Shl, ShrSigned, ShrUnsigned, MinSigned, MinUnsigned, MaxSigned, MaxUnsigned]);
                self.b.binary(op, a, b)
            }
            6 => {
                // A division whose divisor is not 0 or -1.
                let a = self.expression(ty, depth - 1);
                let n = self.rng.number(ty) & mask(ty) >> 1 | 1;
                let b = if self.rng.chance(50) { self.b.int(ty, n) } else { let x = self.load(ty); let x = self.b.binary_with(Binary::And, x, 15); self.b.binary_with(Binary::Add, x, 1) };
                use Binary::*;
                let op = self.rng.of(&[DivSigned, DivUnsigned, RemSigned, RemUnsigned]);
                self.b.binary(op, a, b)
            }
            7 => {
                let from = self.rng.of(&TYPES);
                let a = self.expression(from, depth - 1);
                if from.size() < ty.size() {
                    let how = self.rng.of(&[Convert::ExtendSigned, Convert::ExtendUnsigned]);
                    self.b.convert(how, a, ty)
                } else if from.size() > ty.size() {
                    self.b.convert(Convert::Reduce, a, ty)
                } else {
                    a
                }
            }
            8 => {
                let c = self.condition(depth - 1);
                let (a, b) = (self.expression(ty, depth - 1), self.expression(ty, depth - 1));
                self.b.select(c, a, b)
            }
            9 => {
                let a = self.expression(ty, depth - 1);
                let op = self.rng.of(&[Unary::Neg, Unary::Not, Unary::CountOnes, Unary::LeadingZeros, Unary::TrailingZeros]);
                self.b.unary(op, a)
            }
            10 if ty == Type::I8 => self.condition(depth - 1),
            _ => self.element(ty, None),
        }
    }
    fn condition(&mut self, depth: u32) -> Value {
        let ty = self.rng.of(&TYPES);
        if depth > 0 && self.rng.chance(20) {
            let (a, b) = (self.condition(depth - 1), self.condition(depth - 1));
            let op = self.rng.of(&[Binary::And, Binary::Or, Binary::Xor]);
            return self.b.binary(op, a, b);
        }
        let a = self.expression(ty, depth.min(1));
        let b = if self.rng.chance(50) { let n = self.rng.number(ty); self.b.int(ty, n) } else { self.expression(ty, depth.min(1)) };
        let p = self.rng.of(Compare::ALL);
        self.b.compare(p, a, b)
    }
    /// Leaves the function with a number that says where.
    fn exit_unless(&mut self, c: Value) {
        let (out, next) = (if self.rng.chance(50) { self.b.cold_block() } else { self.b.block() }, self.b.block());
        self.b.branch(c, next, out, None);
        self.b.switch_to(out);
        self.exits += 1;
        let n = self.b.int(Type::I64, 1000 + self.exits as Bits);
        self.b.end(End::Return(vec![n]));
        self.b.switch_to(next);
    }
    /// An element of an array, read or written, after a check of the index.
    fn element(&mut self, ty: Type, store: Option<Value>) -> Value {
        let of: Vec<Array> = self.arrays.iter().filter(|a| a.ty == ty && !(a.fixed && store.is_some())).copied().collect();
        if of.is_empty() {
            return self.load(ty);
        }
        let mut a = self.rng.of(&of);
        let mut p = None;
        if ty == Type::I32 && self.rng.chance(50) {
            // Through a pointer that came from elsewhere.
            if let Some(place) = self.stored.filter(|_| self.rng.chance(50)) {
                // Sometimes nobody can know which address it is.
                p = Some(self.b.load(PTR, place, Access { volatile: self.rng.chance(50), ..Access::aligned(8) }));
                a.count = 8;
            } else if !self.pointers.is_empty() {
                p = Some(self.rng.of(&self.pointers.clone()));
                a.count = 8;
            }
        }
        let start = Address { base: p.map_or(a.base, Base::Value), offset: 0 };
        if self.rng.chance(35) {
            // A place that is known.
            let few = if p.is_some() { 2 } else { a.count as usize };
            let at = start.plus((self.rng.below(few) as u32 * ty.size()) as i32);
            return match store {
                Some(v) => {
                    self.b.store(v, at, Access::aligned(ty.size()));
                    v
                }
                None => self.read(ty, at),
            };
        }
        let i = self.expression(Type::I64, 1);
        let i = if self.rng.chance(30) { self.b.binary_with(Binary::And, i, 7) } else { i };
        let n = self.b.int(Type::I64, a.count as Bits);
        let c = self.b.compare(Compare::LessUnsigned, i, n);
        self.exit_unless(c);
        let p = self.b.address(start);
        let at = self.b.offset(p, i, ty.size() as u64);
        match store {
            Some(v) => {
                self.b.store(v, at, Access::aligned(ty.size()));
                v
            }
            None => self.read(ty, at),
        }
    }
    fn assign(&mut self) {
        let of: Vec<(Slot, Type)> = self.vars.iter().filter(|v| !self.fixed.contains(&v.0)).copied().collect();
        let (s, ty) = self.rng.of(&of);
        let v = if self.rng.chance(35) {
            // A sum that is checked.
            use Overflowing::*;
            let (a, b) = (self.expression(ty, 1), self.expression(ty, 1));
            let op = self.rng.of(&[AddSigned, AddUnsigned, SubSigned, SubUnsigned, MulSigned, MulUnsigned]);
            let (v, over) = self.b.overflowing(op, a, b);
            if self.rng.chance(85) {
                let zero = self.b.int(Type::I8, 0);
                let fine = self.b.compare(Compare::Equal, over, zero);
                self.exit_unless(fine);
            }
            v
        } else {
            self.expression(ty, 2)
        };
        self.b.store(v, s, Access::aligned(ty.size()));
    }
    fn statements(&mut self, depth: u32) {
        for _ in 0..1 + self.rng.below(4) {
            match self.rng.below(14) {
                0..=4 => self.assign(),
                5..=6 if depth > 0 => {
                    let c = self.condition(1);
                    let (yes, no, next) = (self.b.block(), self.b.block(), self.b.block());
                    self.b.branch(c, yes, no, None);
                    self.b.switch_to(yes);
                    self.statements(depth - 1);
                    self.b.jump(next);
                    self.b.switch_to(no);
                    if self.rng.chance(60) {
                        self.statements(depth - 1);
                    }
                    self.b.jump(next);
                    self.b.switch_to(next);
                }
                7..=8 if depth > 0 => self.repeat(depth),
                9 if depth > 0 && self.rng.chance(40) => self.heap(depth),
                8 => self.walk(),
                9 => {
                    let ty = self.rng.of(&[Type::I32, Type::I64]);
                    let v = self.expression(ty, 1);
                    self.element(ty, Some(v));
                }
                10 if depth > 0 => {
                    let ty = self.rng.of(&TYPES);
                    let v = self.expression(ty, 1);
                    let next = self.b.block();
                    let mut cases: Vec<(u128, Target)> = Vec::new();
                    for n in 0..1 + self.rng.below(3) as u128 {
                        cases.push((n * 2, self.b.block().into()));
                    }
                    let other = if self.rng.chance(50) { next } else { self.b.block() };
                    self.b.end(End::Switch(v, cases.clone(), other.into()));
                    for b in cases.iter().map(|c| c.1.block).chain((other != next).then_some(other)) {
                        self.b.switch_to(b);
                        self.assign();
                        self.b.jump(next);
                    }
                    self.b.switch_to(next);
                }
                11 => self.call(),
                12 => self.fields(),
                13 => self.perhaps(),
                _ if self.rng.chance(60) => self.assign(),
                _ => self.bytes(),
            }
        }
    }
    /// A loop over an array whose checks can all be made before it, or not: the last index can be outside.
    fn walk(&mut self) {
        let of: Vec<Array> = self.arrays.iter().filter(|a| !a.fixed).copied().collect();
        let (to, ty) = (self.rng.of(&of), self.rng.of(&[Type::I32, Type::I64, Type::I64]));
        let from = self.rng.of(&self.arrays.clone());
        let small = |g: &mut Self, most: Bits| if g.rng.chance(60) { let n = g.rng.below(most as usize) as Bits; g.b.int(ty, n) } else { let x = g.load(ty); g.b.binary_with(Binary::And, x, most as i128 - 1) };
        let (start, limit, more) = (small(self, 4), small(self, 8), small(self, 4));
        // A number that does not fit now and then.
        let more = if self.rng.chance(15) { self.load(ty) } else { more };
        let zero = self.b.int(Type::I32, 0);
        let (head, body, next, latch) = (self.b.block(), self.b.block(), self.b.block(), self.b.block());
        let (i, sum) = (self.b.param(head, ty), self.b.param(head, Type::I32));
        let (at_end, signed) = (self.rng.chance(50), self.rng.chance(30));
        let left = self.b.param(next, Type::I32);
        let last = self.b.binary_with(Binary::Sub, limit, 1);
        if at_end {
            // Without this test, the loop can start behind its end, and then only a check stops it.
            let c = if self.rng.chance(70) { self.b.compare(Compare::LessEqualUnsigned, start, last) } else { self.b.int(Type::I8, 1) };
            self.b.branch(c, Target { block: head, args: vec![start, zero] }, Target { block: next, args: vec![zero] }, None);
            self.b.switch_to(head);
            self.b.jump(body);
        } else {
            self.b.jump(Target { block: head, args: vec![start, zero] });
            self.b.switch_to(head);
            let c = self.b.compare(if signed { Compare::LessSigned } else { Compare::LessUnsigned }, i, limit);
            self.b.branch(c, body, Target { block: next, args: vec![sum] }, None);
        }
        self.b.switch_to(body);
        let mut sum = sum;
        for a in [from, to] {
            let k = match self.rng.below(3) {
                0 => i,
                1 => self.b.binary(Binary::Add, i, more),
                _ => {
                    let (k, over) = self.b.overflowing(Overflowing::AddUnsigned, more, i);
                    let zero = self.b.int(Type::I8, 0);
                    let fine = self.b.compare(Compare::Equal, over, zero);
                    self.exit_unless(fine);
                    k
                }
            };
            let n = self.b.int(ty, a.count as Bits);
            let c = self.b.compare(Compare::LessUnsigned, k, n);
            self.exit_unless(c);
            let k = if ty == Type::I64 { k } else { self.b.convert(Convert::ExtendUnsigned, k, Type::I64) };
            let p = self.b.address(Address { base: a.base, offset: 0 });
            let p = self.b.offset(p, k, a.ty.size() as u64);
            if a.base == to.base && a.ty == to.ty {
                let v = if a.ty == Type::I32 { sum } else { self.b.convert(Convert::ExtendUnsigned, sum, Type::I64) };
                self.b.store(v, p, Access::aligned(a.ty.size()));
            }
            let v = self.read(a.ty, p);
            let v = if a.ty == Type::I32 { v } else { self.b.convert(Convert::Reduce, v, Type::I32) };
            let v = self.b.binary_with(Binary::Mul, v, 31);
            sum = self.b.binary(Binary::Add, sum, v);
        }
        if at_end {
            let c = self.b.compare(Compare::Equal, i, last);
            self.b.branch(c, Target { block: next, args: vec![sum] }, latch, None);
        } else {
            self.b.jump(latch);
        }
        self.b.switch_to(latch);
        let j = self.b.binary_with(Binary::Add, i, 1);
        self.b.jump(Target { block: head, args: vec![j, sum] });
        self.b.switch_to(next);
        let var = self.vars.iter().find(|v| v.1 == Type::I32 && !self.fixed.contains(&v.0)).expect("there is one").0;
        self.b.store(left, var, Access::aligned(4));
    }
    /// Calls another function, or itself with a first number that gets smaller.
    fn call(&mut self) {
        let k = FIRST + self.rng.below(self.others.len() - FIRST);
        let (s, itself) = (self.others[k].clone(), k == self.me);
        if itself && self.calls_itself > 1 {
            return self.assign();
        }
        let next = self.b.block();
        let mut first = None;
        if itself {
            self.calls_itself += 1;
            let p = self.b.params(Block(0))[0];
            let left = self.b.binary_with(Binary::And, p, 3);
            let (c, go) = (self.b.compare_with(Compare::NotEqual, left, 0), self.b.block());
            self.b.branch(c, go, next, None);
            self.b.switch_to(go);
            first = Some(self.b.binary_with(Binary::Sub, left, 1));
        }
        // A pointer that says `noalias` leads to memory of its own. Others can lead to the same.
        let mut memory = self.eights();
        let mut given: Vec<Option<Address>> = s.params.iter().map(|p| (p.ty.is_ptr() && p.facts.no_alias).then(|| memory.swap_remove(self.rng.below(memory.len())))).collect();
        memory.push(GLOBAL.into());
        for (g, p) in given.iter_mut().zip(&s.params) {
            if p.ty.is_ptr() && g.is_none() {
                *g = Some(memory[self.rng.below(memory.len())]);
            }
        }
        let args = s.params.iter().enumerate().map(|(i, p)| if let Some(a) = given[i] {
            self.b.address(a)
        } else if let Some(first) = first.filter(|_| i == 0) {
            first
        } else {
            self.expression(p.ty, 1)
        }).collect();
        let r = self.b.call(Callee::Known(Func(k as u32)), args, &[Type::I64])[0];
        let to = self.vars.iter().find(|v| v.1 == Type::I64 && !self.fixed.contains(&v.0)).expect("there is one").0;
        self.b.store(r, to, Access::aligned(8));
        self.b.jump(next);
        self.b.switch_to(next);
    }
    /// The memory for eight `i32` that nobody else has.
    fn eights(&self) -> Vec<Address> {
        let mine = self.arrays.iter().filter(|a| a.ty == Type::I32 && a.count == 8 && !a.fixed && matches!(a.base, Base::Slot(_))).map(|a| Address { base: a.base, offset: 0 });
        // Of parameters that may lead to the same memory, one is enough.
        let own = &self.b.f.signature.params;
        let of = |p: &Value| self.b.params(Block(0)).iter().position(|q| q == p).is_some_and(|i| own[i].facts.no_alias);
        mine.chain(self.pointers.iter().filter(|p| of(p)).map(|p| Address::from(*p))).collect()
    }
    /// Eight numbers from `malloc` that some statements use. Sometimes others know them for a while.
    fn heap(&mut self, depth: u32) {
        let n = self.b.size(32);
        let p = self.b.call(Callee::Known(MALLOC), vec![n], &[PTR])[0];
        let there = self.b.compare_with(Compare::NotEqual, p, 0);
        self.exit_unless(there);
        let zero = self.b.int(Type::I64, 0);
        (0..4).for_each(|i| self.b.store(zero, Address::from(p).plus(8 * i), Access::aligned(8)));
        let known = self.stored.filter(|_| self.rng.chance(20));
        if let Some(place) = known {
            self.b.store(p, place, Access::aligned(8));
        }
        self.arrays.push(Array { base: Base::Value(p), count: 8, ty: Type::I32, fixed: false });
        self.statements(depth - 1);
        let v = self.element(Type::I32, None);
        let to = self.vars.iter().find(|v| v.1 == Type::I32 && !self.fixed.contains(&v.0)).expect("there is one").0;
        self.b.store(v, to, Access::aligned(4));
        self.arrays.pop();
        if let Some(place) = known {
            let a = self.eights()[0];
            let q = self.b.address(a);
            self.b.store(q, place, Access::aligned(8));
        }
        self.b.call(Callee::Known(FREE), vec![p], &[]);
    }
    /// Reads a number, writes one by another pointer, and reads the first again.
    fn again(&mut self) {
        let mut of: Vec<Address> = self.arrays.iter().filter(|a| a.ty == Type::I32 && !a.fixed).map(|a| Address { base: a.base, offset: 0 }).collect();
        of.extend(self.pointers.iter().map(|p| Address::from(*p)));
        if let Some(place) = self.stored {
            of.push(self.b.load(PTR, place, Access { volatile: self.rng.chance(50), ..Access::aligned(8) }).into());
        }
        let at = 4 * self.rng.below(2) as i32;
        let (p, q) = (self.rng.of(&of).plus(at), self.rng.of(&of).plus(at));
        let v = self.read(Type::I32, p);
        let w = self.b.binary_with(Binary::Add, v, 77);
        self.b.store(w, q, Access::aligned(4));
        let v = self.read(Type::I32, p);
        let to = self.vars.iter().find(|v| v.1 == Type::I32 && !self.fixed.contains(&v.0)).expect("there is one").0;
        self.b.store(v, to, Access::aligned(4));
    }
    /// Copies or fills some numbers, or stores another address.
    fn bytes(&mut self) {
        if self.rng.chance(40) {
            return self.again();
        }
        if let Some(place) = self.stored.filter(|_| self.rng.chance(35)) {
            let a = self.rng.of(&self.eights());
            let p = self.b.address(a);
            return self.b.store(p, place, Access::aligned(8));
        }
        let of: Vec<Array> = self.arrays.iter().filter(|a| !a.fixed).copied().collect();
        let (to, from) = (self.rng.of(&of), self.rng.of(&self.arrays.clone()));
        let size = |a: Array| a.count * a.ty.size();
        let n = self.rng.of(&[4, 8, 16, size(to).min(size(from))]).min(size(to)).min(size(from));
        let p = self.b.address(Address { base: to.base, offset: 0 });
        let n = self.b.size(n as u64);
        if self.rng.chance(60) && to.base != from.base {
            let q = self.b.address(Address { base: from.base, offset: 0 });
            self.b.push(Op::Copy { to: p, from: q, bytes: n, align: 4, overlap: self.rng.chance(30) }, &[]);
        } else {
            let byte = self.load(Type::I8);
            self.b.push(Op::Fill { to: p, byte, bytes: n, align: 4 }, &[]);
        }
    }

    /// A struct whose fields are written one by one, and which is read in other pieces. What nothing has
    /// written does not count, because nobody knows it.
    fn fields(&mut self) {
        let size = self.rng.of(&[8, 16, 24, 40]);
        let s = self.b.slot(size as u64, 16);
        let mut written = vec![false; size];
        let to = self.vars.iter().find(|v| v.1 == Type::I64 && !self.fixed.contains(&v.0)).expect("there is one").0;
        for _ in 0..4 + self.rng.below(10) {
            let ty = self.rng.of(&[Type::I8, Type::I8, Type::I16, Type::I32, Type::I32, Type::I64, Type::I64, Type::I128, Type::F32, Type::F64]);
            let n = ty.size() as usize;
            if n > size {
                continue;
            }
            let from = n * self.rng.below(size / n);
            let (a, how) = (Address::from(s).plus(from as i32), Access::aligned(n as u32));
            let same = if n == 4 { Type::I32 } else { Type::I64 };
            match self.rng.below(12) {
                0..=6 => {
                    let v = match ty {
                        Type::F32 | Type::F64 if self.rng.chance(30) => self.b.float(ty, 1.5),
                        Type::F32 | Type::F64 => { let v = self.expression(same, 1); self.b.convert(Convert::Bits, v, ty) }
                        Type::I128 => { let v = self.expression(Type::I64, 1); self.b.convert(Convert::ExtendSigned, v, ty) }
                        _ if self.rng.chance(30) => { let v = self.rng.number(ty); self.b.int(ty, v) }
                        _ => self.expression(ty, 1),
                    };
                    self.b.store(v, a, how);
                    written[from..from + n].fill(true);
                }
                7..=10 => {
                    let all = !written[from..from + n].contains(&false);
                    let mut v = self.b.load(ty, a, Access { written: all && self.rng.chance(85), ..how });
                    if matches!(ty, Type::F32 | Type::F64) {
                        v = self.b.convert(Convert::Bits, v, same);
                    }
                    let known = (0..n).filter(|k| written[from + k]).fold(0, |m, k| m | 0xFF << (8 * k));
                    let known = self.b.int(self.b.ty(v), known);
                    v = self.b.binary(Binary::And, v, known);
                    if ty == Type::I128 {
                        let high = self.b.binary_with(Binary::ShrUnsigned, v, 61);
                        v = self.b.binary(Binary::Xor, v, high);
                        v = self.b.convert(Convert::Reduce, v, Type::I64);
                    } else if n < 8 {
                        v = self.b.convert(Convert::ExtendUnsigned, v, Type::I64);
                    }
                    let sum = self.read(Type::I64, to);
                    let sum = self.b.binary_with(Binary::Mul, sum, 31);
                    let sum = self.b.binary(Binary::Add, sum, v);
                    self.b.store(sum, to, Access::aligned(8));
                }
                _ if self.rng.chance(30) => self.call(),
                _ => {
                    // By another way.
                    let (p, byte, bytes) = (self.b.address(a), self.load(Type::I8), self.b.size(n as u64));
                    self.b.push(Op::Fill { to: p, byte, bytes, align: n as u32 }, &[]);
                    written[from..from + n].fill(true);
                }
            }
        }
    }

    /// Memory that is only written, and only read, under a condition.
    fn perhaps(&mut self) {
        let ty = self.rng.of(&[Type::I32, Type::I64]);
        let how = Access::aligned(ty.size());
        let s = self.b.slot(8, 8);
        let mut heap = None;
        let a: Address = match self.rng.below(3) {
            0 => s.into(),
            1 => {
                // One of two places.
                let t = self.b.slot(8, 8);
                let (p, q, c) = (self.b.address(s), self.b.address(t), self.condition(0));
                self.b.select(c, p, q).into()
            }
            _ => {
                let n = self.b.size(8);
                let p = self.b.call(Callee::Known(MALLOC), vec![n], &[PTR])[0];
                let there = self.b.compare_with(Compare::NotEqual, p, 0);
                self.exit_unless(there);
                heap = Some(p);
                p.into()
            }
        };
        let x = self.load(ty);
        let rounds = self.b.binary_with(Binary::And, x, 7);
        let some = self.b.compare_with(Compare::NotEqual, rounds, 0);
        let (write, next) = (self.b.block(), self.b.block());
        self.b.branch(some, write, next, None);
        self.b.switch_to(write);
        let v = self.load(ty);
        self.b.store(v, a, how);
        self.b.jump(next);
        self.b.switch_to(next);
        if self.rng.chance(50) {
            self.assign();
        }
        let zero = self.b.int(ty, 0);
        let (head, body, done) = (self.b.block(), self.b.block(), self.b.block());
        let (i, sum) = (self.b.param(head, ty), self.b.param(head, ty));
        self.b.jump(Target { block: head, args: vec![zero, zero] });
        self.b.switch_to(head);
        let more = self.b.compare(Compare::LessUnsigned, i, rounds);
        self.b.branch(more, body, done, None);
        self.b.switch_to(body);
        let v = self.b.load(ty, a, Access { written: true, ..how });
        let three = self.b.binary_with(Binary::Mul, sum, 3);
        let next = self.b.binary(Binary::Add, three, v);
        if self.rng.chance(25) {
            self.b.store(next, a, how);
        }
        let j = self.b.binary_with(Binary::Add, i, 1);
        self.b.jump(Target { block: head, args: vec![j, next] });
        self.b.switch_to(done);
        let to = self.vars.iter().find(|v| v.1 == ty && !self.fixed.contains(&v.0)).expect("there is one").0;
        self.b.store(sum, to, how);
        if let Some(p) = heap {
            self.b.call(Callee::Known(FREE), vec![p], &[]);
        }
    }

    /// A loop that counts, in one of the ways in which programs do.
    fn repeat(&mut self, depth: u32) {
        let ty = self.rng.of(&[Type::I8, Type::I32, Type::I64, Type::I64]);
        let (i, zero_first) = (self.b.slot(ty.size() as u64, ty.size() as u64), self.rng.chance(60));
        let a = Access::aligned(ty.size());
        let start = if zero_first { self.b.int(ty, 0) } else { self.load(ty) };
        let limit = if self.rng.chance(50) { let n = self.rng.below(12) as Bits; self.b.int(ty, n) } else { let x = self.load(ty); if self.rng.chance(70) { self.b.binary_with(Binary::And, x, 15) } else { x } };
        self.b.store(start, i, a);
        self.vars.push((i, ty));
        self.fixed.push(i);
        let signed = self.rng.chance(50);
        let (less, step) = (if signed { Compare::LessSigned } else { Compare::LessUnsigned }, self.rng.of(&[1, 1, 1, 2, 3]));
        let (body, next) = (self.b.block(), self.b.block());
        match self.rng.below(3) {
            // `for i in start..limit`: tests whether it was the last one.
            0 => {
                let c = self.b.compare(less, start, limit);
                self.b.branch(c, body, next, None);
                self.b.switch_to(body);
                self.statements(depth - 1);
                let (v, last) = (self.read(ty, i), self.b.binary_with(Binary::Sub, limit, 1));
                let (done, more) = (self.b.compare(Compare::Equal, v, last), self.b.block());
                self.b.branch(done, next, more, None);
                self.b.switch_to(more);
                let v = self.b.binary_with(Binary::Add, v, 1);
                self.b.store(v, i, a);
                self.b.jump(body);
            }
            // `while i < limit`.
            1 => {
                let head = self.b.block();
                self.b.jump(head);
                self.b.switch_to(head);
                let v = self.read(ty, i);
                let c = self.b.compare(less, v, limit);
                self.b.branch(c, body, next, None);
                self.b.switch_to(body);
                self.statements(depth - 1);
                let v = self.read(ty, i);
                let v = self.b.binary_with(Binary::Add, v, step);
                self.b.store(v, i, a);
                self.b.jump(head);
            }
            // Downwards.
            _ => {
                self.b.store(limit, i, a);
                let head = self.b.block();
                self.b.jump(head);
                self.b.switch_to(head);
                let v = self.read(ty, i);
                let c = self.b.compare_with(if signed { Compare::GreaterSigned } else { Compare::NotEqual }, v, 0);
                self.b.branch(c, body, next, None);
                self.b.switch_to(body);
                let v = self.read(ty, i);
                let v = self.b.binary_with(Binary::Sub, v, 1);
                self.b.store(v, i, a);
                self.statements(depth - 1);
                self.b.jump(head);
            }
        }
        self.b.switch_to(next);
        self.fixed.pop();
        self.vars.pop();
    }
}

fn function(rng: &mut Rng, name: String, others: &[Signature], export: bool) -> Function {
    let mut params: Vec<Param> = (0..1 + rng.below(4)).map(|_| Param::new(rng.of(&TYPES))).collect();
    for i in 0..rng.below(4) {
        // Each function has two arrays of its own that it can hand over as `noalias`.
        params.push(Param { ty: PTR, facts: Facts { non_null: true, bytes: 32, align: 4, no_alias: i < 2 && rng.chance(60), ..Facts::default() } });
    }
    if rng.chance(20) {
        params.push(Param { ty: Type::I8, facts: Facts { range: Some((0, 1)), ..Facts::default() } });
    }
    let signature = Signature { params: params.clone(), results: vec![Param::new(Type::I64)], ..Signature::own() };
    let declared = Function { name: name.clone(), shown: name, linkage: if export { Linkage::Export } else { Linkage::Local }, signature, ..Function::default() };
    let all: Vec<Signature> = others.iter().cloned().chain([signature_of(&declared)]).collect();
    let mut g = Gen { rng, b: Builder::new(declared), vars: Vec::new(), fixed: Vec::new(), arrays: Vec::new(), pointers: Vec::new(), stored: None, me: others.len(), others: all, calls_itself: 0, exits: 0 };
    for (i, p) in params.iter().enumerate() {
        let v = g.b.params(Block(0))[i];
        if p.ty.is_ptr() {
            g.pointers.push(v);
            continue;
        }
        let s = g.b.slot(p.ty.size() as u64, p.ty.size() as u64);
        g.b.store(v, s, Access::aligned(p.ty.size()));
        g.vars.push((s, p.ty));
    }
    for ty in [Type::I64, Type::I32] {
        let s = g.b.slot(ty.size() as u64, ty.size() as u64);
        let v = g.expression(ty, 1);
        g.b.store(v, s, Access::aligned(ty.size()));
        g.vars.push((s, ty));
        let s = g.b.slot(8 * ty.size() as u64, 8);
        for i in 0..8 {
            let v = g.load(ty);
            g.b.store(v, Address::from(s).plus(i * ty.size() as i32), Access::aligned(ty.size()));
        }
        g.arrays.push(Array { base: Base::Slot(s), count: 8, ty, fixed: false });
        if ty == Type::I64 {
            g.arrays.push(Array { base: Base::Slot(s), count: 16, ty: Type::I32, fixed: false });
        }
    }
    // Another array of `i32`, whose address is stored too, and one that is a copy of data.
    let (other, place, copy) = (g.b.slot(32, 8), g.b.slot(8, 8), g.b.slot(64, 8));
    let zero = g.b.int(Type::I64, 0);
    (0..4).for_each(|i| g.b.store(zero, Address::from(other).plus(8 * i), Access::aligned(8)));
    let p = g.b.address(other);
    g.b.store(p, place, Access::aligned(8));
    g.stored = Some(place);
    let (to, from, n) = (g.b.address(copy), g.b.address(NUMBERS), g.b.size(64));
    g.b.push(Op::Copy { to, from, bytes: n, align: 8, overlap: false }, &[]);
    g.arrays.push(Array { base: Base::Slot(other), count: 8, ty: Type::I32, fixed: false });
    // Sometimes the copy is written too.
    let fixed = g.rng.chance(70);
    g.arrays.push(Array { base: Base::Slot(copy), count: 8, ty: Type::I64, fixed });
    g.arrays.push(Array { base: Base::Data(NUMBERS), count: 16, ty: Type::I32, fixed: true });
    g.arrays.push(Array { base: Base::Data(GLOBAL), count: 8, ty: Type::I64, fixed: false });
    g.arrays.push(Array { base: Base::Data(GLOBAL), count: 16, ty: Type::I32, fixed: false });
    g.statements(3);
    // Everything that is left counts.
    let mut sum = g.b.int(Type::I64, 7);
    let vars = g.vars.clone();
    let mut mix = |b: &mut Builder, v: Value| {
        let v = if b.ty(v) == Type::I64 { v } else { b.convert(Convert::ExtendUnsigned, v, Type::I64) };
        sum = b.binary_with(Binary::Mul, sum, 1_000_003);
        sum = b.binary(Binary::Xor, sum, v);
    };
    for (s, ty) in vars {
        let v = g.b.load(ty, s, Access::aligned(ty.size()));
        mix(&mut g.b, v);
    }
    // Not all, so that some stores are for nothing.
    for a in g.arrays.clone() {
        for i in (0..a.count).filter(|i| i % 3 != 1) {
            let v = g.b.load(a.ty, Address { base: a.base, offset: (i * a.ty.size()) as i32 }, Access::aligned(a.ty.size()));
            mix(&mut g.b, v);
        }
    }
    g.b.end(End::Return(vec![sum]));
    g.b.f
}

fn signature_of(f: &Function) -> Signature {
    f.signature.clone()
}

/// Runs the exported function, with an array of eight numbers behind each pointer. What it leaves there
/// counts too.
fn result(m: &Module, args: &[Bits]) -> Result<Vec<Bits>, Stop> {
    let mut c = C::default();
    let mut machine = Machine::new(m, &mut c);
    machine.steps = 200_000;
    let f = m.functions.iter().position(|f| f.linkage == Linkage::Export).expect("one is exported");
    let mut arrays = Vec::new();
    let mut loose = None;
    let args: Vec<Bits> = m.functions[f].signature.params.iter().zip(args).map(|(p, a)| {
        if !p.ty.is_ptr() {
            return *a;
        }
        // Two that do not say `noalias` are the same sometimes.
        if let Some(same) = loose.filter(|_| !p.facts.no_alias && *a & 4 == 0) {
            return same;
        }
        let at = machine.memory.allocate(32, 8);
        for i in 0..8 {
            machine.memory.set(at + 4 * i, 4, (*a >> i) & 0xffff_ffff).expect("it is there");
        }
        arrays.push(at);
        if !p.facts.no_alias {
            loose = Some(at as Bits);
        }
        at as Bits
    }).collect();
    let mut out = machine.call(Func(f as u32), &args)?;
    for at in arrays {
        for i in 0..8 {
            out.push(machine.memory.number(at + 4 * i, 4).map_err(Stop::Undefined)?);
        }
    }
    Ok(out)
}

#[test]
fn random_functions_do_the_same() {
    let count: u64 = std::env::var("RANDOM").map_or(400, |n| n.parse().expect("a number"));
    let first: u64 = std::env::var("SEED").map_or(1, |n| n.parse().expect("a number"));
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    let sums = std::sync::Mutex::new((0u64, 0u64, 0u64, 0u64));
    std::thread::scope(|s| {
        for t in 0..threads {
            let sums = &sums;
            s.spawn(move || {
                for seed in (first..first + count).filter(|n| n % threads == t) {
                    let (ran, stopped, guards) = one(seed);
                    let mut s = sums.lock().unwrap();
                    *s = (s.0 + 1, s.1 + ran, s.2 + stopped, s.3 + guards);
                }
            });
        }
    });
    let s = sums.into_inner().unwrap();
    println!("{} modules, {} runs that ended, {} that did not; {} loops with guards", s.0, s.1, s.2, s.3);
    assert!(s.3 > 0 || count < 100);
    assert!(s.1 > s.2 || count < 100);
}

fn one(seed: u64) -> (u64, u64, u64) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut m = Module::default();
    for (name, writable) in [("numbers", false), ("global", true)] {
        let bytes = (0..64).map(|_| rng.next() as u8 & if rng.chance(50) { 1 } else { 0xff }).collect();
        m.data.push(Data { name: name.into(), linkage: Linkage::Local, writable, align: 16, bytes, ..Data::default() });
    }
    for (name, params, results) in [("malloc", Type::I64, vec![Param::new(PTR)]), ("free", PTR, Vec::new())] {
        let may = Effects { alloc: name == "malloc", ..Effects::NONE };
        m.functions.push(Function { name: name.into(), linkage: Linkage::Import, signature: Signature { c: true, named: None, params: vec![Param::new(params)], results, may }, ..Function::default() });
    }
    for i in 0..1 + rng.below(3) {
        let others: Vec<Signature> = m.functions.iter().map(|f: &Function| f.signature.clone()).collect();
        let f = function(&mut rng, format!("f{i}"), &others, false);
        m.functions.push(f);
    }
    m.functions.last_mut().expect("there is one").linkage = Linkage::Export;
    m.functions.iter_mut().for_each(|f| f.renumber());
    effects::infer(&mut m);
    if let Some(e) = verify(&m).first() {
        panic!("seed {seed}: the generator is wrong: {e}\n{m}");
    }
    let mut o = Options { verify: true, ..Options::default() };
    o.without.extend(std::env::var("WITHOUT").iter().flat_map(|w| w.split(',')).map(String::from));
    // Passes do not depend on each other: sometimes one or two are left out.
    if rng.chance(20) {
        o.without.extend((0..2).map(|_| rng.of(opoka_opt::PASSES).to_string()));
    }
    let mut better = m.clone();
    if let Err(e) = optimise(&mut better, &mut o) {
        panic!("seed {seed}: {e}");
    }
    let types: Vec<Param> = m.functions.last().expect("there is one").signature.params.clone();
    let (mut ran, mut stopped) = (0, 0);
    for _ in 0..12 {
        let args: Vec<Bits> = types.iter().map(|p| match (p.ty, p.facts.range) {
            (_, Some(r)) => rng.number(p.ty) % (r.1 + 1),
            (Type::Ptr(_), _) => rng.next() as Bits,
            (ty, _) => rng.number(ty),
        }).collect();
        match result(&m, &args) {
            Ok(v) => {
                let now = result(&better, &args);
                assert_eq!(now, Ok(v), "seed {seed}, arguments {args:?}\n{m}\n// ---- optimised ----\n{better}");
                ran += 1;
            }
            // It would be undefined, or it takes too long.
            Err(_) => stopped += 1,
        }
    }
    let guards = o.decisions.log().iter().filter(|d| d.key.starts_with("guard") && d.answer == "yes").count() as u64;
    (ran, stopped, guards)
}
