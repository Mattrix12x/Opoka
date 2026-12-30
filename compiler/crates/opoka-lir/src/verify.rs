//! Says whether a module is valid. Each rule has a number; `docs/IR.md` says what each is good for.
//! Nothing that breaks a rule reaches a backend.

use crate::dominance::Dominance;
use crate::*;
use crate::effects::{of_op, Pointers};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::cell::OnceCell;
use std::fmt;

/// A rule that is broken, and where.
#[derive(Clone, PartialEq, Debug)]
pub struct Invalid {
    pub rule: u8,
    pub function: Option<Func>,
    pub block: Option<Block>,
    /// The instruction in the block; none for its parameters and its end.
    pub inst: Option<usize>,
    pub what: String,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "LIR-{}", self.rule)?;
        if let Some(x) = self.function {
            write!(f, " function {}", x.0)?;
        }
        if let Some(b) = self.block {
            write!(f, " {b}")?;
        }
        if let Some(i) = self.inst {
            write!(f, " instruction {i}")?;
        }
        write!(f, ": {}", self.what)
    }
}

/// Everything that is wrong with a module; nothing if it is valid.
pub fn verify(m: &Module) -> Vec<Invalid> {
    let mut found = Vec::new();
    module(m, &mut found);
    let pointers = OnceCell::new();
    for (i, f) in m.functions.iter().enumerate() {
        let mut c = Checker { m, f, pointers: &pointers, function: Func(i as u32), block: None, inst: None, found: Vec::new() };
        c.function();
        found.append(&mut c.found);
    }
    found
}

/// Everything that is wrong with one function of a module.
pub fn verify_function(m: &Module, f: &Function) -> Vec<Invalid> {
    let mut c = Checker { m, f, pointers: &OnceCell::new(), function: Func(u32::MAX), block: None, inst: None, found: Vec::new() };
    c.function();
    c.found
}

fn power(n: u32) -> bool {
    n.is_power_of_two()
}

/// Rule 9: the names and the data of a module.
fn module(m: &Module, found: &mut Vec<Invalid>) {
    let mut wrong = |what: String| found.push(Invalid { rule: 9, function: None, block: None, inst: None, what });
    let mut names = HashSet::default();
    for name in m.functions.iter().map(|f| &f.name).chain(m.data.iter().map(|d| &d.name)) {
        if name.is_empty() {
            wrong("something has no name".into());
        } else if !names.insert(name) {
            wrong(format!("`@{name}` is there twice"));
        }
    }
    let section = |s: &Option<String>| s.as_ref().is_none_or(|s| !s.is_empty() && !s.contains(['"', '\\', '\n', '\0']));
    for f in &m.functions {
        let a = &f.attributes;
        if f.is_defined() == (f.linkage == Linkage::Import) {
            wrong(format!("`@{}` {}", f.name, if f.is_defined() { "is imported and has a body" } else { "has no body and is not imported" }));
        }
        if f.is_defined() && f.signature.named.is_some() {
            wrong(format!("`@{}` has a body, which cannot name all of its parameters", f.name));
        }
        if !f.is_defined() && (a.section.is_some() || a.align != 0 || a.naked) {
            wrong(format!("`@{}` is imported, and its place is not decided here", f.name));
        }
        if !section(&a.section) || !(a.align == 0 || power(a.align)) {
            wrong(format!("the section or the alignment of `@{}` is none", f.name));
        }
    }
    let bytes: u64 = m.data.iter().map(|d| d.bytes.len() as u64).sum();
    if bytes > MOST_BYTES {
        wrong(format!("the data has {bytes} bytes, and at most {MOST_BYTES} are allowed"));
    }
    for d in &m.data {
        let name = &d.name;
        if !power(d.align) {
            wrong(format!("the alignment of `@{name}` is no power of two"));
        }
        if d.linkage == Linkage::Import && !(d.bytes.is_empty() && d.addresses.is_empty() && d.section.is_none()) {
            wrong(format!("`@{name}` is imported and has content"));
        }
        if !section(&d.section) {
            wrong(format!("the section of `@{name}` has no possible name"));
        }
        let mut last = 0;
        for (at, s) in &d.addresses {
            let (at, end) = (*at as u64, *at as u64 + 8);
            if at < last || end > d.bytes.len() as u64 {
                wrong(format!("an address at {at} in `@{name}` is out of place"));
            }
            last = end;
            if !is_there(m, s) {
                wrong(format!("the address at {at} in `@{name}` is that of nothing"));
            }
        }
    }
}

fn is_there(m: &Module, s: &Symbol) -> bool {
    match s {
        Symbol::Func(f) => f.index() < m.functions.len(),
        Symbol::Data(d, _) => d.index() < m.data.len(),
    }
}

struct Checker<'m> {
    m: &'m Module,
    f: &'m Function,
    /// What calls through pointers may do, once somebody asks.
    pointers: &'m OnceCell<Pointers>,
    function: Func,
    block: Option<Block>,
    inst: Option<usize>,
    found: Vec<Invalid>,
}

/// Where a value is defined: the block, and the instruction plus one, or 0 for a parameter.
type Place = (Block, usize);

impl Checker<'_> {
    fn wrong(&mut self, rule: u8, what: impl Into<String>) {
        self.found.push(Invalid { rule, function: Some(self.function), block: self.block, inst: self.inst, what: what.into() });
    }
    fn check(&mut self, ok: bool, rule: u8, what: impl FnOnce() -> String) {
        if !ok {
            self.wrong(rule, what());
        }
    }

    fn function(&mut self) {
        let f = self.f;
        self.signature(&f.signature);
        if let Some((file, _)) = f.place {
            self.check((file as usize) < self.m.files.len(), 1, || format!("there is no file {file}"));
        }
        for (i, s) in f.slots.iter().enumerate() {
            self.check(power(s.align) && s.size as u64 <= MOST_BYTES, 6, || format!("slot s{i} has no possible size or alignment"));
        }
        if !f.is_defined() {
            return;
        }
        if self.m.target.kernel {
            self.check(!f.values.iter().any(|t| t.is_float() || matches!(t, Type::Vector(..))), 3, || format!("code for {} has no floats and no vectors", self.m.target));
        }
        let Some(places) = self.names() else { return };
        self.places(&places);
        self.entry();
        for (b, block) in f.blocks.iter().enumerate() {
            self.block = Some(Block(b as u32));
            for (i, inst) in block.insts.iter().enumerate() {
                self.inst = Some(i);
                self.check(inst.at.line == 0 || (inst.at.file as usize) < self.m.files.len(), 1, || format!("there is no file {}", inst.at.file));
                self.instruction(inst);
                // What stands on the way to a trap is part of it.
                if !matches!(block.end, End::Trap) {
                    self.effects(&inst.op);
                }
                if let Op::Asm(a) = &inst.op
                    && a.options.no_return
                    && (i + 1 != block.insts.len() || !matches!(block.end, End::Unreachable | End::Trap)) {
                        self.wrong(8, "assembly that does not return is followed by something");
                    }
            }
            self.inst = None;
            self.end(&block.end);
            self.check(!matches!(block.end, End::Trap) || f.signature.may.trap, 10, || "this traps, and the function does not say that it may".into());
        }
        self.block = None;
        if f.attributes.naked {
            let alone = |a: &Asm| a.options.no_return && a.operands.iter().all(|o| matches!(o.register, Register::Symbol(_)));
            let only = f.slots.is_empty() && matches!(&f.blocks[..], [b] if matches!(&b.insts[..], [x] if matches!(&x.op, Op::Asm(a) if alone(a))));
            self.check(only, 8, || "a naked function is one block of assembly that names only functions and data, and does not return".into());
        }
    }

    // ---- rules 1 and 2: names ----

    /// Rule 1: whatever is named exists. Without that, nothing else can be checked.
    fn names(&mut self) -> Option<Vec<Option<Place>>> {
        let f = self.f;
        let before = self.found.len();
        let mut places: Vec<Option<Place>> = vec![None; f.values.len()];
        for (b, block) in f.blocks.iter().enumerate() {
            self.block = Some(Block(b as u32));
            let results = block.insts.iter().enumerate().flat_map(|(i, x)| x.results.iter().map(move |r| (i + 1, r)));
            for (at, v) in block.params.iter().map(|p| (0, p)).chain(results) {
                self.inst = at.checked_sub(1);
                match places.get(v.index()) {
                    None => self.wrong(1, format!("{v} has no type")),
                    Some(Some(_)) => self.wrong(2, format!("{v} is defined twice")),
                    Some(None) => places[v.index()] = Some((Block(b as u32), at)),
                }
            }
        }
        for (b, block) in f.blocks.iter().enumerate() {
            self.block = Some(Block(b as u32));
            for (i, inst) in block.insts.iter().enumerate() {
                self.inst = Some(i);
                inst.op.uses(&mut |v| self.exists(&places, v));
                let data = |d: DataId| d.index() < self.m.data.len();
                let missing = match (&inst.op, inst.op.address().map(|a| a.base)) {
                    (_, Some(Base::Slot(s))) if s.index() >= f.slots.len() => Some(format!("there is no slot s{}", s.0)),
                    (_, Some(Base::Data(d))) if !data(d) => Some(format!("there is no data {}", d.0)),
                    (Op::Func(x) | Op::Call(Callee::Known(x), _), _) if x.index() >= self.m.functions.len() => Some(format!("there is no function {}", x.0)),
                    (Op::Asm(a), _) if !a.symbols().all(|s| is_there(self.m, s)) => Some("the assembly names something that is not there".into()),
                    _ => None,
                };
                if let Some(what) = missing {
                    self.wrong(1, what);
                }
            }
            self.inst = None;
            block.end.uses(&mut |v| self.exists(&places, v));
            for t in block.end.targets() {
                self.check(t.block.index() < f.blocks.len(), 1, || format!("there is no block {}", t.block));
            }
        }
        self.block = None;
        (self.found.len() == before).then_some(places)
    }
    fn exists(&mut self, places: &[Option<Place>], v: Value) {
        self.check(places.get(v.index()).is_some_and(Option::is_some), 1, || format!("{v} is defined nowhere"));
    }

    /// Rule 2: on every way to a use, the definition comes first.
    fn places(&mut self, places: &[Option<Place>]) {
        let f = self.f;
        let ways = Dominance::new(f);
        for (b, block) in f.blocks.iter().enumerate() {
            let here = Block(b as u32);
            self.block = Some(here);
            // Every way to a block that nothing leads to is fine; in the block itself, the order counts.
            let reached = ways.reached(here);
            let used = |c: &mut Self, at: usize, v: Value| {
                let (db, da) = places[v.index()].expect("checked by rule 1");
                let ok = if db == here { da <= at } else { !reached || ways.dominates(db, here) };
                c.check(ok, 2, || format!("{v} is used where it need not be defined"));
            };
            for (i, inst) in block.insts.iter().enumerate() {
                self.inst = Some(i);
                inst.op.uses(&mut |v| used(self, i, v));
            }
            self.inst = None;
            block.end.uses(&mut |v| used(self, block.insts.len(), v));
        }
        self.block = None;
    }

    // ---- rule 4: blocks ----

    fn entry(&mut self) {
        let f = self.f;
        self.block = Some(Block(0));
        let given: Vec<Type> = f.blocks[0].params.iter().map(|v| f.ty(*v)).collect();
        let said: Vec<Type> = f.signature.params.iter().map(|p| p.ty).collect();
        self.check(given == said, 4, || "the parameters of the first block are not those of the function".into());
        self.block = None;
    }

    fn end(&mut self, end: &End) {
        let f = self.f;
        for t in end.targets() {
            let given: Vec<Type> = t.args.iter().map(|v| f.ty(*v)).collect();
            let wanted: Vec<Type> = f.blocks[t.block.index()].params.iter().map(|v| f.ty(*v)).collect();
            self.check(t.block != Block(0), 4, || "nothing may lead to the first block".into());
            self.check(given == wanted, 4, || format!("{} does not take these values", t.block));
        }
        match end {
            End::Branch(c, ..) => self.is(*c, Type::I8),
            End::Switch(v, cases, _) => {
                let ty = f.ty(*v);
                self.check(ty.is_int(), 3, || format!("a switch is over integers, and {v} is an {ty}"));
                let mut seen = HashSet::default();
                for (c, _) in cases {
                    self.check(fits(ty, *c) && seen.insert(*c), 4, || format!("the case {c} is there twice, or no {ty}"));
                }
            }
            End::Return(values) => {
                let given: Vec<Type> = values.iter().map(|v| f.ty(*v)).collect();
                let said: Vec<Type> = f.signature.results.iter().map(|r| r.ty).collect();
                self.check(given == said, 5, || "these are not the results of the function".into());
                self.check(!f.attributes.never_returns, 5, || "the function never returns, and this returns".into());
            }
            _ => {}
        }
    }

    // ---- rule 10: effects ----

    fn effects(&mut self, op: &Op) {
        let m = self.m;
        let does = match op {
            Op::Call(Callee::Known(x), _) => m.functions[x.index()].signature.may,
            Op::Call(Callee::Pointer(_, s), _) => {
                let more = self.pointers.get_or_init(|| Pointers::of(m)).lead_to(s).without(s.may);
                self.check(more == Effects::NONE, 10, || format!("a function of these types may do `{}`, and the call does not say so", more.names().join("`, `")));
                s.may
            }
            _ => of_op(op),
        };
        let more = does.without(self.f.signature.may);
        self.check(more == Effects::NONE, 10, || format!("this may do `{}`, and the function does not say so", more.names().join("`, `")));
    }

    // ---- rules 3, 5 and 6: operations ----

    fn is(&mut self, v: Value, ty: Type) {
        let is = self.f.ty(v);
        self.check(is == ty, 3, || format!("{v} is an {is}, and must be an {ty}"));
    }
    fn same(&mut self, a: Value, b: Value) {
        self.is(b, self.f.ty(a));
    }
    fn pointer(&mut self, v: Value) {
        let is = self.f.ty(v);
        self.check(is.is_ptr(), 3, || format!("{v} is an {is}, and must be a pointer"));
    }
    fn kind(&mut self, ok: bool, v: Value) {
        let is = self.f.ty(v);
        self.check(ok, 3, || format!("this does not work with an {is}"));
    }

    fn instruction(&mut self, inst: &Inst) {
        let f = self.f;
        let ty = |v: &Value| f.ty(*v);
        let scalar_int = |v: &Value| ty(v).is_int();
        let int = |v: &Value| ty(v).lane().is_int();
        let float = |v: &Value| ty(v).lane().is_float();
        match &inst.op {
            Op::Int(t, v) => self.check((t.is_int() || t.is_ptr()) && fits(*t, *v), 3, || format!("no {t} is {v}")),
            Op::Float(t, v) => self.check(t.is_float() && (*t == Type::F64 || v >> 32 == 0), 3, || format!("these are no bits of an {t}")),
            Op::Func(_) | Op::Pause => {}
            Op::Address(a) => self.address(a, None),
            Op::Offset(p, n, _) => {
                self.pointer(*p);
                self.is(*n, Type::I64);
            }
            Op::Unary(k, a) => {
                let ok = match k {
                    Unary::Neg | Unary::Not => int(a),
                    Unary::CountOnes | Unary::LeadingZeros | Unary::TrailingZeros | Unary::SwapBytes | Unary::ReverseBits => scalar_int(a),
                    Unary::FloatNeg | Unary::FloatAbs | Unary::Sqrt | Unary::Floor | Unary::Ceil | Unary::Truncate | Unary::Nearest => float(a),
                };
                self.kind(ok, *a);
            }
            Op::Binary(k, a, b) => {
                use Binary::*;
                let ok = match k {
                    Add | Sub | Mul | And | Or | Xor | MinSigned | MinUnsigned | MaxSigned | MaxUnsigned => int(a),
                    DivSigned | DivUnsigned | RemSigned | RemUnsigned | Shl | ShrSigned | ShrUnsigned => scalar_int(a),
                    FloatAdd | FloatSub | FloatMul | FloatDiv => float(a),
                    FloatRem | CopySign => ty(a).is_float(),
                };
                self.kind(ok, *a);
                self.same(*a, *b);
            }
            Op::Overflowing(_, a, b) => {
                self.kind(scalar_int(a), *a);
                self.same(*a, *b);
            }
            Op::Compare(_, a, b) => {
                self.kind(int(a) || ty(a).is_ptr(), *a);
                self.same(*a, *b);
            }
            Op::FloatCompare(_, a, b) => {
                self.kind(float(a), *a);
                self.same(*a, *b);
            }
            Op::Select(c, a, b) => {
                self.is(*c, Type::I8);
                self.same(*a, *b);
            }
            Op::Convert(k, a, to) => {
                let from = ty(a);
                let ok = match k {
                    Convert::Reduce => from.is_int() && to.is_int() && to.size() < from.size(),
                    Convert::ExtendSigned | Convert::ExtendUnsigned => from.is_int() && to.is_int() && to.size() > from.size(),
                    Convert::Promote => (from, *to) == (Type::F32, Type::F64),
                    Convert::Demote => (from, *to) == (Type::F64, Type::F32),
                    Convert::FromSigned | Convert::FromUnsigned => from.is_int() && to.is_float(),
                    Convert::ToSigned | Convert::ToUnsigned => from.is_float() && to.is_int(),
                    Convert::Bits => from.size() == to.size() && !from.is_ptr() && !to.is_ptr(),
                    Convert::PtrToInt => from.is_ptr() && *to == Type::I64,
                    Convert::IntToPtr => from == Type::I64 && to.is_ptr(),
                    Convert::Space => from.is_ptr() && to.is_ptr() && from != *to,
                };
                self.check(ok, 3, || format!("`{}` does not make an {to} from an {from}", k.name()));
            }
            Op::Load(t, a, how) => {
                self.address(a, Some(*t));
                self.access(*t, how);
            }
            Op::Store(v, a, how) => {
                self.address(a, Some(ty(v)));
                self.access(ty(v), how);
                self.check(!how.constant && !how.written && how.range.is_none(), 6, || "only a load can say what is in memory".into());
                self.written(a);
            }
            Op::Copy { to, from, bytes, align, .. } => {
                self.is(*to, PTR);
                self.is(*from, PTR);
                self.is(*bytes, Type::I64);
                self.aligned(*align);
            }
            Op::Fill { to, byte, bytes, align } => {
                self.is(*to, PTR);
                self.is(*byte, Type::I8);
                self.is(*bytes, Type::I64);
                self.aligned(*align);
            }
            Op::AtomicLoad(t, a, order) => {
                self.address(a, Some(*t));
                self.atomic(*t);
                self.check(matches!(order, Order::Relaxed | Order::Acquire | Order::Sequential), 6, || format!("a load cannot be `{}`", order.name()));
            }
            Op::AtomicStore(v, a, order) => {
                self.address(a, Some(ty(v)));
                self.atomic(ty(v));
                self.check(matches!(order, Order::Relaxed | Order::Release | Order::Sequential), 6, || format!("a store cannot be `{}`", order.name()));
                self.written(a);
            }
            Op::AtomicUpdate(k, a, v, _) => {
                self.address(a, Some(ty(v)));
                self.atomic(ty(v));
                self.kind(scalar_int(v) || *k == Update::Swap, *v);
                self.written(a);
            }
            Op::AtomicExchange(a, v, w, _, failure) => {
                self.address(a, Some(ty(v)));
                self.atomic(ty(v));
                self.same(*v, *w);
                self.check(matches!(failure, Order::Relaxed | Order::Acquire | Order::Sequential), 6, || format!("a failure only loads, and cannot be `{}`", failure.name()));
                self.written(a);
            }
            Op::Fence(order, _) => self.check(*order != Order::Relaxed, 6, || "a relaxed fence orders nothing".into()),
            Op::Call(callee, args) => {
                let signature = match callee {
                    Callee::Known(x) => &self.m.functions[x.index()].signature,
                    Callee::Pointer(p, s) => {
                        self.is(*p, PTR);
                        self.signature(s);
                        s
                    }
                };
                let given: Vec<Type> = args.iter().map(ty).collect();
                let wanted: Vec<Type> = signature.params.iter().map(|p| p.ty).collect();
                self.check(given == wanted, 5, || "the function does not take these values".into());
            }
            Op::Splat(a, n) => {
                self.kind(lane_of(ty(a)).is_some(), *a);
                self.lanes(*n as usize);
            }
            Op::Lane(a, i) | Op::WithLane(a, i, _) => {
                let Type::Vector(l, n) = ty(a) else { return self.kind(false, *a) };
                self.check(i < &n, 3, || format!("there is no lane {i}"));
                if let Op::WithLane(_, _, x) = &inst.op {
                    self.is(*x, l.of());
                }
            }
            Op::Shuffle(a, b, lanes) => {
                let Type::Vector(_, n) = ty(a) else { return self.kind(false, *a) };
                self.same(*a, *b);
                self.lanes(lanes.len());
                self.check(lanes.iter().all(|i| *i < 2 * n), 3, || "there is no such lane".into());
            }
            Op::Asm(a) => self.asm(a),
        }
        let given: Vec<Type> = inst.results.iter().map(ty).collect();
        let is = f.results_of(self.m, &inst.op);
        let rule = if matches!(inst.op, Op::Call(..)) { 5 } else { 3 };
        self.check(is.as_ref() == Some(&given), rule, || "these are not the results of the operation".into());
        for t in given {
            if let Type::Vector(_, n) = t {
                self.lanes(n as usize);
            }
        }
    }

    fn lanes(&mut self, n: usize) {
        self.check((2..=64).contains(&n) && n.is_power_of_two(), 3, || format!("no vector has {n} lanes"));
    }
    fn aligned(&mut self, align: u32) {
        self.check(power(align), 6, || format!("the alignment {align} is no power of two"));
    }
    fn access(&mut self, ty: Type, a: &Access) {
        self.aligned(a.align);
        self.range(ty, a.range);
    }
    fn address(&mut self, a: &Address, access: Option<Type>) {
        match a.base {
            Base::Value(v) => self.pointer(v),
            Base::Slot(s) => {
                let size = self.f.slots[s.index()].size as i64;
                let end = a.offset as i64 + access.map_or(0, |t| t.size() as i64);
                self.check(a.offset >= 0 && end <= size, 6, || format!("this is outside of slot s{}", s.0));
            }
            Base::Data(d) => {
                let d = &self.m.data[d.index()];
                let end = a.offset as i64 + access.map_or(0, |t| t.size() as i64);
                self.check(d.linkage == Linkage::Import || a.offset >= 0 && end <= d.bytes.len() as i64, 6, || format!("this is outside of `@{}`", d.name));
            }
        }
    }
    fn written(&mut self, a: &Address) {
        if let Base::Data(d) = a.base {
            let d = &self.m.data[d.index()];
            self.check(d.writable, 6, || format!("`@{}` cannot be written", d.name));
        }
    }
    fn atomic(&mut self, ty: Type) {
        self.check((ty.is_int() || ty.is_ptr()) && ty.size() <= 8, 6, || format!("no atomic access has the type {ty}"));
    }

    // ---- rule 7: facts ----

    fn range(&mut self, ty: Type, range: Option<(u128, u128)>) {
        if let Some((a, b)) = range {
            self.check(ty.is_int() && a <= b && fits(ty, b), 7, || format!("no {ty} has the range {a}..{b}"));
        }
    }
    fn signature(&mut self, s: &Signature) {
        for p in s.params.iter().chain(&s.results) {
            let (ty, f) = (p.ty, &p.facts);
            self.range(ty, f.range);
            let pointer = f.no_alias || f.read_only || f.non_null || f.bytes != 0 || f.align != 0;
            self.check(!pointer || ty.is_ptr(), 7, || format!("an {ty} is no pointer, and has facts about one"));
            self.check(f.align == 0 || power(f.align), 7, || format!("the alignment {} is no power of two", f.align));
            self.check(f.extend == Extend::No || s.c && ty.is_int() && ty.size() < 8, 7, || format!("an {ty} is not extended here"));
            let known = s.c && ty == PTR && f.bytes > 0 && f.align > 0;
            self.check(f.passing != Passing::Copy || known && f.align <= 16 && f.bytes.is_multiple_of(8), 7, || "only C copies values to the stack, 8 bytes at a time and aligned to 8 or 16".into());
            self.check(f.passing != Passing::Result || known, 7, || "only a function of C gets an address for its result, whose size is known".into());
        }
        self.check(s.named.is_none_or(|n| s.c && n as usize <= s.params.len()), 7, || "only a function of C takes more than it names".into());
        let results = s.params.iter().skip(1).chain(&s.results).any(|p| p.facts.passing == Passing::Result);
        let first = s.params.first().is_some_and(|p| p.facts.passing == Passing::Result);
        self.check(!results && !(first && !s.results.is_empty()) && !s.results.iter().any(|p| p.facts.passing != Passing::Value), 7, || "the address for a result is the first parameter, and there are no other results".into());
    }

    // ---- rule 8: assembly ----

    fn asm(&mut self, a: &Asm) {
        let mut named = HashMap::default();
        for (i, o) in a.operands.iter().enumerate() {
            let name = match &o.register {
                Register::Symbol(_) => {
                    self.check(o.input.is_none() && o.output.is_none() && !o.late, 8, || format!("operand {i} is a name, and takes and gives nothing"));
                    continue;
                }
                Register::Class(c) => {
                    self.check(o.input.is_some() || o.output.is_some(), 8, || format!("operand {i} takes and gives nothing"));
                    c
                }
                Register::Named(n) => {
                    let (reads, writes) = named.entry(n).or_insert((false, false));
                    let twice = *reads && o.input.is_some() || *writes && (o.output.is_some() || o.input.is_none());
                    *reads |= o.input.is_some();
                    *writes |= o.output.is_some() || o.input.is_none();
                    self.check(!twice, 8, || format!("the register {n} is used twice"));
                    n
                }
            };
            self.check(!name.is_empty(), 8, || format!("operand {i} has no register"));
            self.check(!o.late || o.output.is_some() || o.input.is_none(), 8, || format!("operand {i} is only read, and so not written late"));
        }
        match placeholders(&a.template) {
            Ok(used) => {
                for i in used {
                    self.check(i < a.operands.len(), 8, || format!("there is no operand {i}"));
                }
            }
            Err(what) => self.wrong(8, what),
        }
        let (o, gives) = (&a.options, a.operands.iter().any(|o| o.output.is_some()));
        self.check(!o.pure || gives && (o.no_memory || o.read_only) && !o.no_return, 8, || "pure assembly gives a result, returns, and writes no memory".into());
        self.check(!(o.no_memory && o.read_only), 8, || "assembly that uses no memory does not read it".into());
        self.check(!o.no_return || !gives, 8, || "assembly that does not return gives nothing".into());
    }
}

/// Whether a number is one of an integer type or an address.
fn fits(ty: Type, v: u128) -> bool {
    ty.bits() >= 128 || v >> ty.bits() == 0
}

/// The operands that a template mentions.
pub fn placeholders(template: &str) -> Result<Vec<usize>, String> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        let (brace, after) = rest[i..].split_at(1);
        if let Some(after) = after.strip_prefix(brace) {
            rest = after;
            continue;
        }
        let (number, after) = after.split_once('}').filter(|_| brace == "{").ok_or("a brace in the template has no partner")?;
        // What follows a colon says which part of the register is meant.
        let number = number.split(':').next().unwrap_or("");
        out.push(number.parse().map_err(|_| format!("`{{{number}}}` is no operand"))?);
        rest = after;
    }
    Ok(out)
}
