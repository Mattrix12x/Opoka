//! The body of one function. Every local gets a slot in the stack frame, and every use of it is a load
//! or a store; [`opoka_lir::promote`] turns what needs no memory into values afterwards.

use crate::c::{Plan, Way};
use crate::unit::{by_address, nowhere, Answer, Class, Leaf, Unit};
use opoka_lir as lir;
use opoka_lir::{Access, Address, Binary, Builder, Compare, End, Func, Function, Loc, Op, Order, Passing, Signature, Slot, Type, Update, Value, PTR};
use opoka_mir::mir::*;
use opoka_mir::{describe, is_object, Shape};
use opoka_types::ty::{FnTy, Int, Ty, TyKind};
use std::rc::Rc;

/// Where a local is kept.
#[derive(Clone, Copy)]
enum Home {
    Nothing,
    Slot(Slot),
    /// In memory that the caller gives.
    Given(Value),
}

/// Where a place is.
#[derive(Clone, Copy)]
enum Spot {
    Nothing,
    /// An address, a number that it is a multiple of, and what came with the pointer to a trait
    /// object.
    Memory(Address, u64, Option<Value>),
    /// Bits of an integer in memory: its type, the first bit and the number of bits.
    Bits(Address, Type, u32, u32),
}

/// A value as scalars, or the place of one in memory with a number that its address is a multiple of.
#[derive(Clone, Copy)]
pub(crate) enum Val {
    Nothing,
    One(Value),
    Two(Value, Value),
    Memory(Address, u64),
}

pub(crate) struct Body<'x, 'p, 'a> {
    pub unit: &'x mut Unit<'p, 'a>,
    pub b: Builder,
    /// Shared, since what is changed beside it holds borrows of other things.
    mir: Rc<Mir>,
    homes: Vec<Home>,
    blocks: Vec<lir::Block>,
    /// The hidden parameters: where the result and the error go.
    result: Option<Value>,
    error: Option<Value>,
    /// Blocks that report traps, which are written after everything else.
    traps: Vec<(lir::Block, String, Pos)>,
    /// The module whose text positions refer to.
    module: Option<u32>,
    /// The last position that was looked up.
    last: (u32, Loc),
    /// How the function gets its parameters and gives its result, if C calls it.
    plan: Option<Plan>,
}

/// Translates a function that has been declared.
pub(crate) fn define(unit: &mut Unit, i: &Instance, id: Func, mir: Mir) -> Answer<Function> {
    let b = Builder::new(unit.module.functions[id.index()].clone());
    let module = unit.source(i).map(|s| s.0 as u32);
    let plan = match i {
        Instance::Fn(d, _) if unit.is_c(i) => Some(unit.plan(&unit.layouts.cx.sig(*d).ty)?),
        _ => None,
    };
    let mut f = Body { unit, b, mir: Rc::new(mir), homes: Vec::new(), blocks: Vec::new(), result: None, error: None, traps: Vec::new(), module, last: Default::default(), plan };
    f.whole()?;
    Ok(f.b.f)
}

/// What an address is a multiple of, some bytes after one that is a multiple of `align`.
fn after(align: u64, offset: u64) -> u64 {
    if offset == 0 { align } else { align.min(1 << offset.trailing_zeros()) }
}

impl<'p, 'a> Body<'_, 'p, 'a> {
    pub fn kind(&self, t: Ty) -> Rc<TyKind> {
        self.unit.kind(t)
    }
    pub fn int_of(&self, t: Ty) -> Option<Int> {
        opoka_mir::layout::int_of(&self.kind(t))
    }
    /// The type behind a pointer or a borrow.
    fn behind(&self, t: Ty) -> Answer<Ty> {
        match &*self.kind(t) {
            TyKind::Ref(e) | TyKind::RefMut(e) | TyKind::Ptr(e) | TyKind::PtrMut(e) => Ok(*e),
            _ => Err(self.unit.failed("something behind a value that is no pointer")),
        }
    }

    fn whole(&mut self) -> Answer<()> {
        let entry = self.b.at;
        self.blocks = self.mir.blocks.iter().map(|_| self.b.block()).collect();
        let mut given = self.b.params(entry).to_vec().into_iter();
        if let Some(plan) = &self.plan {
            if plan.result == Way::Address {
                self.result = given.next();
            }
        } else if by_address(self.unit.class(self.mir.locals[0].ty)?, self.mir.error.is_some()) {
            self.result = given.next();
        }
        if let Some(e) = self.mir.error
            && self.unit.class(self.mir.locals[e as usize].ty)? != Class::Empty {
                self.error = given.next();
            }
        let mir = self.mir.clone();
        for (i, l) in mir.locals.iter().enumerate() {
            let is_param = (1..=self.mir.params).contains(&i);
            let layout = self.unit.layout(l.ty)?;
            let way = if is_param { self.plan.as_ref().map(|p| p.params[i - 1].clone()) } else { None };
            if let Some((fill, _)) = way {
                for _ in 0..fill {
                    given.next();
                }
            }
            let home = match self.unit.class(l.ty)? {
                Class::Empty => Home::Nothing,
                _ if let Some((_, Way::Pieces(pieces))) = &way => {
                    let align = layout.align.max(8);
                    let s = self.b.slot(layout.size.next_multiple_of(8), align);
                    for (ty, at) in pieces {
                        let v = given.next().expect("one value for each piece");
                        self.b.store(v, Address::from(s).plus(*at as i32), access(*ty, after(align, *at)));
                    }
                    Home::Slot(s)
                }
                _ if matches!(way, Some((_, Way::Copy { .. } | Way::Address))) => Home::Given(given.next().expect("an address for the parameter")),
                // What the caller gives in memory is used where it is.
                Class::Memory(..) if is_param => Home::Given(given.next().expect("one value for each parameter")),
                Class::Memory(..) if i == 0 && self.result.is_some() => Home::Given(self.result.expect("it has an address")),
                class => {
                    // C can read 8 bytes at a time from a result.
                    let pieces = i == 0 && matches!(&self.plan, Some(Plan { result: Way::Pieces(_), .. }));
                    let s = if pieces { self.b.slot(layout.size.next_multiple_of(8), layout.align.max(8)) } else { self.b.slot(layout.size, layout.align) };
                    if is_param {
                        for leaf in class.leaves() {
                            let v = given.next().expect("one value for each scalar of a parameter");
                            self.store_leaf(s.into(), layout.align, leaf, v);
                        }
                    }
                    Home::Slot(s)
                }
            };
            self.homes.push(home);
        }
        if self.unit.variables {
            self.name_variables();
        }
        self.b.jump(self.blocks[0]);
        for (i, block) in mir.blocks.iter().enumerate() {
            self.b.switch_to(self.blocks[i]);
            for s in &block.stmts {
                self.at(s.pos);
                self.stmt(&s.kind, s.pos)?;
            }
            self.at(block.pos);
            self.term(&block.term, block.pos)?;
        }
        self.write_traps()
    }

    /// Notes where the variables of the program are, for debuggers.
    fn name_variables(&mut self) {
        let Some(module) = self.module else { return };
        for (i, l) in self.mir.locals.iter().enumerate() {
            let Some(name) = l.name.clone().filter(|_| l.pos.end != 0 && l.pos.module == module) else { continue };
            let (slot, through) = match self.homes[i] {
                Home::Nothing => continue,
                Home::Slot(s) => (s, false),
                Home::Given(at) => {
                    let s = self.b.slot(8, 8);
                    self.b.store(at, s, access(PTR, 8));
                    (s, true)
                }
            };
            let line = self.unit.layouts.cx.position(module as usize, l.pos.start).0;
            let ty = self.unit.shown_type(l.ty);
            self.b.f.variables.push(lir::names::Variable { name, ty, line, slot, through, parameter: (1..=self.mir.params).contains(&i) });
        }
    }

    /// Says where the code that follows comes from. Code that the compiler adds has no place.
    fn at(&mut self, pos: Pos) {
        self.b.loc = if pos.end == 0 || self.module != Some(pos.module) {
            Loc::default()
        } else if self.last.0 == pos.start && self.last.1 != Loc::default() {
            self.last.1
        } else {
            let (line, column) = self.unit.layouts.cx.position(pos.module as usize, pos.start);
            let file = self.b.f.place.expect("its module has a file").0;
            self.last = (pos.start, Loc { file, line, column });
            self.last.1
        };
    }

    pub fn zero(&mut self, t: Type) -> Value {
        if t.is_float() { self.b.float(t, 0.0) } else { self.b.int(t, 0) }
    }

    // ---- places ----

    fn spot(&mut self, p: &Place) -> Answer<Spot> {
        let mut ty = self.mir.locals[p.local as usize].ty;
        let align = self.unit.layout(ty)?.align;
        let mut spot = match self.homes[p.local as usize] {
            Home::Nothing => Spot::Nothing,
            Home::Slot(s) => Spot::Memory(s.into(), align, None),
            Home::Given(v) => Spot::Memory(v.into(), align, None),
        };
        let mut variant = 0;
        for (step, to) in &p.steps {
            match step {
                Proj::Deref => {
                    let Spot::Memory(mut a, mut n, _) = spot else { return Err(self.unit.failed("a pointer is followed that is nowhere")) };
                    if let (TyKind::Adt(..), Shape::Parts(o)) = (&*self.kind(ty), &self.unit.layout(ty)?.shape) {
                        // The pointer of a box is its first field.
                        (a, n) = (a.plus(o[0] as i32), after(n, o[0]));
                    }
                    let pointer = self.b.load(PTR, a, known(PTR, n));
                    let fat = is_object(self.unit.layouts.cx, *to);
                    let extra = if fat { Some(self.b.load(PTR, a.plus(8), known(PTR, n))) } else { None };
                    let align = if fat { 1 } else { self.unit.layout(*to)?.align };
                    spot = Spot::Memory(pointer.into(), align, extra);
                }
                Proj::Variant(v) => variant = *v,
                Proj::Field(i) => {
                    let layout = self.unit.layout(ty)?;
                    let offset = match &layout.shape {
                        Shape::Parts(o) => o[*i as usize],
                        Shape::Tagged { variants, .. } => variants[variant as usize][*i as usize],
                        Shape::Nullable { parts, .. } => parts[*i as usize],
                        Shape::Bits(parts) => {
                            let (first, width) = parts[*i as usize];
                            let Spot::Memory(a, ..) = spot else { return Err(self.unit.failed("a bit field is nowhere")) };
                            let whole = Type::int(layout.size).expect("the size of an integer");
                            spot = Spot::Bits(a, whole, first, width);
                            ty = *to;
                            continue;
                        }
                        _ => return Err(self.unit.failed("a field of something without fields")),
                    };
                    variant = 0;
                    if let Spot::Memory(a, n, _) = spot {
                        spot = Spot::Memory(a.plus(offset as i32), after(n, offset), None);
                    }
                }
                Proj::Index(l) => {
                    let element = self.unit.layout(*to)?;
                    let start = match (spot, &*self.kind(ty)) {
                        (Spot::Nothing, _) => None,
                        (Spot::Memory(a, n, _), TyKind::Array(..)) => Some((self.b.address(a), n)),
                        (Spot::Memory(a, n, _), _) => Some((self.b.load(PTR, a, known(PTR, n)), element.align)),
                        _ => return Err(self.unit.failed("a view is nowhere")),
                    };
                    spot = match start {
                        Some((a, n)) => {
                            let i = self.read(&Place::of(*l))?;
                            let Val::One(i) = i else { return Err(self.unit.failed("an index is no number")) };
                            Spot::Memory(self.b.offset(a, i, element.size).into(), after(n, element.size), None)
                        }
                        None => Spot::Nothing,
                    };
                }
            }
            ty = *to;
        }
        Ok(spot)
    }

    /// The address of a place, as one value.
    fn address(&mut self, p: &Place) -> Answer<(Value, Option<Value>)> {
        Ok(match self.spot(p)? {
            Spot::Memory(a, _, extra) => (self.b.address(a), extra),
            // Something without bytes is anywhere that is aligned.
            Spot::Nothing => {
                let align = self.unit.layout(p.ty(&self.mir)).map_or(1, |l| l.align);
                (nowhere(&mut self.b, align), None)
            }
            Spot::Bits(..) => return Err(self.unit.failed("the address of bits")),
        })
    }

    fn load_leaf(&mut self, a: Address, align: u64, l: Leaf) -> Value {
        let how = Access { range: l.range, written: l.there, ..access(l.ty, after(align, l.at as u64)) };
        self.b.load(l.ty, a.plus(l.at as i32), how)
    }
    fn store_leaf(&mut self, a: Address, align: u64, l: Leaf, v: Value) {
        self.b.store(v, a.plus(l.at as i32), access(l.ty, after(align, l.at as u64)));
    }
    pub fn load(&mut self, a: Address, align: u64, ty: Ty) -> Answer<Val> {
        Ok(match self.unit.class(ty)? {
            Class::Empty => Val::Nothing,
            Class::One(l) => Val::One(self.load_leaf(a, align, l)),
            Class::Two(l, m) => Val::Two(self.load_leaf(a, align, l), self.load_leaf(a, align, m)),
            Class::Memory(..) => Val::Memory(a, align),
        })
    }
    pub fn store(&mut self, a: Address, align: u64, v: Val, ty: Ty) -> Answer<()> {
        match (v, self.unit.class(ty)?) {
            (Val::Nothing, _) | (_, Class::Empty) => {}
            (Val::One(v), Class::One(l)) => self.store_leaf(a, align, l, v),
            (Val::Two(v, w), Class::Two(l, m)) => {
                self.store_leaf(a, align, l, v);
                self.store_leaf(a, align, m, w);
            }
            (Val::Memory(from, n), Class::Memory(..)) => self.copy(a, align, from, n, ty)?,
            _ => return Err(self.unit.failed("a value does not fit its place")),
        }
        Ok(())
    }
    /// Copies a value between places that do not overlap, or are the same.
    fn copy(&mut self, to: Address, n: u64, from: Address, m: u64, ty: Ty) -> Answer<()> {
        if to == from {
            return Ok(());
        }
        let size = self.unit.layout(ty)?.size;
        let leaves = match self.unit.leaves(ty)? {
            Some(l) => l.to_vec(),
            None if size <= 64 => {
                let mut at = 0;
                let mut out = Vec::new();
                for bytes in [8, 4, 2, 1] {
                    while size - at >= bytes {
                        out.push(Leaf { at: at as u32, ty: Type::int(bytes).expect("the size of an integer"), range: None, there: false });
                        at += bytes;
                    }
                }
                out
            }
            None => {
                let (to, from, bytes) = (self.b.address(to), self.b.address(from), self.b.size(size));
                self.b.push(Op::Copy { to, from, bytes, align: n.min(m) as u32, overlap: true }, &[]);
                return Ok(());
            }
        };
        // Everything is read before anything is written.
        let values: Vec<Value> = leaves.iter().map(|l| self.load_leaf(from, m, *l)).collect();
        for (l, v) in leaves.iter().zip(values) {
            self.store_leaf(to, n, *l, v);
        }
        Ok(())
    }

    pub fn read(&mut self, p: &Place) -> Answer<Val> {
        let ty = p.ty(&self.mir);
        match self.spot(p)? {
            Spot::Nothing => Ok(Val::Nothing),
            Spot::Memory(a, n, _) => self.load(a, n, ty),
            Spot::Bits(a, whole, first, width) => {
                let v = self.b.load(whole, a, known(whole, u64::MAX));
                let v = self.shift_right(v, first, false);
                let Class::One(l) = self.unit.class(ty)? else { return Err(self.unit.failed("a bit field is no number")) };
                let v = self.resize(v, l.ty, false);
                Ok(Val::One(self.extend(v, width, self.int_of(ty).is_some_and(Int::signed))))
            }
        }
    }

    pub fn write(&mut self, p: &Place, v: Val) -> Answer<()> {
        match (self.spot(p)?, v) {
            (Spot::Nothing, _) | (_, Val::Nothing) => Ok(()),
            (Spot::Memory(a, n, _), v) => self.store(a, n, v, p.ty(&self.mir)),
            (Spot::Bits(a, whole, first, width), Val::One(v)) => {
                let how = access(whole, u64::MAX);
                let old = self.b.load(whole, a, how);
                let ones = low(width);
                let v = self.resize(v, whole, false);
                let v = self.b.binary_with(Binary::And, v, ones as i128);
                let v = self.shift_left(v, first);
                let rest = self.b.binary_with(Binary::And, old, !(ones << first) as i128);
                let v = self.b.binary(Binary::Or, rest, v);
                self.b.store(v, a, how);
                Ok(())
            }
            _ => Err(self.unit.failed("a value does not fit its place")),
        }
    }

    // ---- operands ----

    pub fn operand_ty(&self, o: &Operand) -> Ty {
        match o {
            Operand::Copy(p) | Operand::Move(p) => p.ty(&self.mir),
            Operand::Const(_, t) => *t,
        }
    }

    pub fn value(&mut self, o: &Operand) -> Answer<Val> {
        let (c, ty) = match o {
            Operand::Copy(p) | Operand::Move(p) => return self.read(p),
            Operand::Const(c, ty) => (c, *ty),
        };
        Ok(match c {
            Constant::Int(v) => match self.unit.class(ty)? {
                Class::One(l) => Val::One(self.b.int(l.ty, *v)),
                _ => Val::Nothing,
            },
            Constant::Float(v) => match self.unit.class(ty)? {
                Class::One(l) => Val::One(self.b.float(l.ty, *v)),
                _ => return Err(self.unit.failed("a float that is no number")),
            },
            Constant::Str(s) => self.text(s.as_bytes()),
            Constant::Bytes(s) => self.text(s),
            Constant::Fn(i) => {
                let f = self.unit.function(i)?;
                Val::One(self.b.func(f))
            }
            Constant::Static(d) => {
                let d = self.unit.static_data(*d)?;
                Val::One(self.b.address(d))
            }
            Constant::Variant(v) => {
                let (Shape::Tagged { tags, .. }, Class::One(l)) = (&self.unit.layout(ty)?.shape, self.unit.class(ty)?) else {
                    return Err(self.unit.failed("a variant of something that is more than a choice"));
                };
                Val::One(self.b.int(l.ty, tags[*v as usize]))
            }
            Constant::Unknown => return Err(self.unit.failed("a constant that is not known")),
        })
    }
    fn text(&mut self, bytes: &[u8]) -> Val {
        let d = self.unit.string(bytes);
        Val::Two(self.b.address(d), self.b.size(bytes.len() as u64))
    }
    pub fn one(&mut self, o: &Operand) -> Answer<Value> {
        match self.value(o)? {
            Val::One(v) => Ok(v),
            _ => Err(self.unit.failed("a number was expected")),
        }
    }
    fn two(&mut self, o: &Operand) -> Answer<(Value, Value)> {
        match self.value(o)? {
            Val::Two(v, w) => Ok((v, w)),
            _ => Err(self.unit.failed("a pair was expected")),
        }
    }
    /// The address half of a pointer.
    fn thin(&mut self, o: &Operand) -> Answer<Value> {
        match self.value(o)? {
            Val::One(v) | Val::Two(v, _) => Ok(v),
            _ => Err(self.unit.failed("a pointer was expected")),
        }
    }

    // ---- traps ----

    /// Goes on if a condition holds, and reports a trap if not.
    pub fn assert(&mut self, holds: Value, what: String, pos: Pos) {
        let (bad, fine) = (self.trap_block(what, pos), self.b.block());
        self.b.branch(holds, fine, bad, Some(true));
        self.b.switch_to(fine);
    }
    /// Reports a trap if a condition holds.
    pub fn refuse(&mut self, wrong: Value, what: String, pos: Pos) {
        let (bad, fine) = (self.trap_block(what, pos), self.b.block());
        self.b.branch(wrong, bad, fine, Some(false));
        self.b.switch_to(fine);
    }
    fn trap_block(&mut self, what: String, pos: Pos) -> lir::Block {
        if let Some(t) = self.traps.iter().find(|t| t.1 == what && t.2 == pos) {
            return t.0;
        }
        let b = self.b.cold_block();
        self.traps.push((b, what, pos));
        b
    }
    fn write_traps(&mut self) -> Answer<()> {
        for (b, what, pos) in std::mem::take(&mut self.traps) {
            self.b.switch_to(b);
            self.at(pos);
            let text = self.text(what.as_bytes());
            self.report(text, pos)?;
        }
        Ok(())
    }
    fn report(&mut self, what: Val, pos: Pos) -> Answer<()> {
        let place = describe(self.unit.layouts.cx, pos);
        let place = self.text(place.as_bytes());
        let report = if self.unit.module.target.hosted() { "std.rt.report_trap" } else { "core.trap.report_trap" };
        let f = self.unit.function(&self.unit.library(report, Vec::new()))?;
        let (Val::Two(a, b), Val::Two(c, d)) = (what, place) else { return Err(self.unit.failed("a message is no text")) };
        self.b.call(lir::Callee::Known(f), vec![a, b, c, d], &[]);
        self.b.end(End::Trap);
        Ok(())
    }

    // ---- statements ----

    fn stmt(&mut self, s: &StmtKind, pos: Pos) -> Answer<()> {
        match s {
            StmtKind::Assign(to, r) => self.assign(to, r, pos),
            StmtKind::Overflowing { op, a, b, value, overflow } => {
                let i = self.int_of(self.operand_ty(a)).ok_or_else(|| self.unit.failed("arithmetic on something that is not a number"))?;
                let (a, b) = (self.one(a)?, self.one(b)?);
                let (v, o) = self.overflowing(*op, a, b, i)?;
                self.write(value, Val::One(v))?;
                self.write(overflow, Val::One(o))
            }
            StmtKind::Assert(c, t) => {
                let c = self.one(c)?;
                self.assert(c, t.text(), pos);
                Ok(())
            }
            StmtKind::CopyMemory { to, from, count, ty } => {
                let l = self.unit.layout(*ty)?;
                let (to, from, count) = (self.thin(to)?, self.thin(from)?, self.one(count)?);
                let bytes = self.b.binary_with(Binary::Mul, count, l.size as i128);
                self.b.push(Op::Copy { to, from, bytes, align: l.align as u32, overlap: true }, &[]);
                Ok(())
            }
            StmtKind::FillMemory { to, byte, count, ty } => {
                let l = self.unit.layout(*ty)?;
                let (to, byte, count) = (self.thin(to)?, self.one(byte)?, self.one(count)?);
                let bytes = self.b.binary_with(Binary::Mul, count, l.size as i128);
                self.b.push(Op::Fill { to, byte, bytes, align: l.align as u32 }, &[]);
                Ok(())
            }
            StmtKind::End(_) | StmtKind::Open(..) | StmtKind::Watch(..) => Ok(()),
            StmtKind::SpinHint => {
                self.b.push(Op::Pause, &[]);
                Ok(())
            }
            StmtKind::AtomicStore(p, v, order) => {
                let (p, v) = (self.thin(p)?, self.one(v)?);
                self.b.push(Op::AtomicStore(v, p.into(), given_order(order)), &[]);
                Ok(())
            }
            StmtKind::VolatileStore(p, v) => {
                let (p, v) = (self.thin(p)?, self.one(v)?);
                let how = Access { volatile: true, ..access(self.b.ty(v), u64::MAX) };
                self.b.store(v, p, how);
                Ok(())
            }
            StmtKind::Asm(a) => {
                let (mut operands, mut types, mut places) = (Vec::new(), Vec::new(), Vec::new());
                for o in &a.operands {
                    let register = match (&o.register, &o.input) {
                        (Register::Class(c), _) => lir::Register::Class(c.clone()),
                        (Register::Named(n), _) => lir::Register::Named(n.clone()),
                        (Register::Symbol, Some(Operand::Const(Constant::Fn(i), _))) => lir::Register::Symbol(lir::Symbol::Func(self.unit.function(i)?)),
                        (Register::Symbol, Some(Operand::Const(Constant::Static(d), _))) => lir::Register::Symbol(lir::Symbol::Data(self.unit.static_data(*d)?, 0)),
                        (Register::Symbol, _) => return Err(self.unit.failed("assembly names something that is no function and no static")),
                    };
                    if let lir::Register::Symbol(_) = register {
                        operands.push(lir::AsmOperand { register, input: None, output: None, late: false });
                        continue;
                    }
                    let input = o.input.as_ref().map(|v| self.one(v)).transpose()?;
                    let output = match o.output {
                        Some(l) => {
                            let Class::One(leaf) = self.unit.class(self.mir.locals[l as usize].ty)? else { return Err(self.unit.failed("a result of assembly that is no number")) };
                            types.push(leaf.ty);
                            places.push(l);
                            Some(leaf.ty)
                        }
                        None => None,
                    };
                    operands.push(lir::AsmOperand { register, input, output, late: o.late });
                }
                let block = lir::Asm { template: a.template.to_string(), operands, options: a.options };
                let results = self.b.push(Op::Asm(Box::new(block)), &types);
                for (l, v) in places.into_iter().zip(results) {
                    self.write(&Place::of(l), Val::One(v))?;
                }
                Ok(())
            }
            StmtKind::Fence(order, signal) => {
                self.b.push(Op::Fence(given_order(order), *signal), &[]);
                Ok(())
            }
        }
    }

    fn assign(&mut self, to: &Place, r: &Rvalue, pos: Pos) -> Answer<()> {
        let ty = to.ty(&self.mir);
        let v = match r {
            Rvalue::Use(o) => self.value(o)?,
            Rvalue::Reborrow(p) => self.read(p)?,
            Rvalue::Ref(_, p) | Rvalue::Address(p) => match self.address(p)? {
                (a, Some(extra)) => Val::Two(a, extra),
                (a, None) => Val::One(a),
            },
            Rvalue::Binary(op, a, b) => self.binary(*op, a, b, None)?,
            Rvalue::Checked(op, a, b) => self.binary(*op, a, b, Some(pos))?,
            Rvalue::Neg(a) => {
                let (t, v) = (self.operand_ty(a), self.one(a)?);
                match self.int_of(t) {
                    Some(i) => {
                        let v = self.b.unary(lir::Unary::Neg, v);
                        Val::One(self.wrap(v, i))
                    }
                    None => Val::One(self.b.unary(lir::Unary::FloatNeg, v)),
                }
            }
            Rvalue::CheckedNeg(a) => {
                let i = self.int_of(self.operand_ty(a)).ok_or_else(|| self.unit.failed("arithmetic on something that is not a number"))?;
                let v = self.one(a)?;
                let wrong = self.b.compare_with(Compare::Equal, v, i.min());
                self.refuse(wrong, Trap::NegateOverflow.text(), pos);
                Val::One(self.b.unary(lir::Unary::Neg, v))
            }
            Rvalue::Not(a) => {
                let v = self.one(a)?;
                Val::One(match &*self.kind(ty) {
                    TyKind::Bool => self.b.binary_with(Binary::Xor, v, 1),
                    _ => {
                        let i = self.int_of(ty).ok_or_else(|| self.unit.failed("the bits of something that is not a number"))?;
                        let v = self.b.unary(lir::Unary::Not, v);
                        self.wrap(v, i)
                    }
                })
            }
            Rvalue::Convert(how, a) => self.convert(*how, a, ty)?,
            Rvalue::Math(op, a) => Val::One(self.math(*op, a, ty)?),
            Rvalue::New(variant, parts) => return self.make(to, *variant, parts),
            Rvalue::Array(parts) => {
                let Spot::Memory(a, n, _) = self.spot(to)? else { return Ok(()) };
                let mut at = 0;
                for p in parts {
                    let t = self.operand_ty(p);
                    let v = self.value(p)?;
                    self.store(a.plus(at as i32), after(n, at), v, t)?;
                    at += self.unit.layout(t)?.size;
                }
                return Ok(());
            }
            Rvalue::Repeat(x, count) => {
                let zero = matches!(x, Operand::Const(Constant::Int(0), _)) || matches!(x, Operand::Const(Constant::Float(f), _) if f.to_bits() == 0);
                let t = self.operand_ty(x);
                let v = if zero && self.is_long(t, *count)? { None } else { Some(self.value(x)?) };
                return self.repeat(to, v, t, *count);
            }
            Rvalue::Constants(i, count) => {
                let TyKind::Array(t, _) = &*self.kind(ty) else { return Err(self.unit.failed("an array of constants that is none")) };
                let d = self.unit.constant(i, *t)?;
                let data = &self.unit.module.data[d.index()];
                let zero = data.addresses.is_empty() && data.bytes.iter().all(|b| *b == 0);
                let v = if zero && self.is_long(*t, *count)? { None } else { Some(self.stored(d, *t)?) };
                return self.repeat(to, v, *t, *count);
            }
            Rvalue::Variant(p) => Val::One(self.variant(p)?),
            Rvalue::View(p, n) => Val::Two(self.thin(p)?, self.one(n)?),
            Rvalue::ViewPtr(v) => Val::One(self.two(v)?.0),
            Rvalue::ViewLen(v) => Val::One(self.two(v)?.1),
            Rvalue::Dyn(p, r) => {
                let object = self.behind(ty)?;
                let me = self.unit.layouts.cx.types.plain(r.self_ty());
                let table = self.unit.table(me, object)?;
                Val::Two(self.thin(p)?, self.b.address(table))
            }
            Rvalue::Callable(p, what) => {
                let f = self.unit.function(&Instance::Call(*what))?;
                Val::Two(self.thin(p)?, self.b.func(f))
            }
            Rvalue::SizeOf(p) | Rvalue::AlignOf(p) => {
                let align = matches!(r, Rvalue::AlignOf(_));
                let behind = self.behind(self.operand_ty(p))?;
                Val::One(if is_object(self.unit.layouts.cx, behind) {
                    let table = self.two(p)?.1;
                    self.b.load(Type::I64, Address::from(table).plus(if align { 16 } else { 8 }), FIXED)
                } else {
                    let l = self.unit.layout(behind)?;
                    self.b.size(if align { l.align } else { l.size })
                })
            }
            Rvalue::HasFeature(x) => {
                let (f, number) = (self.unit.library("core.arch.detected", Vec::new()), self.b.int(Type::I32, x.number() as u128));
                let f = self.unit.function(&f)?;
                Val::One(self.b.call(opoka_lir::Callee::Known(f), vec![number], &[Type::I8])[0])
            }
            Rvalue::Offset(p, n) => {
                let size = self.unit.layout(self.behind(self.operand_ty(p))?)?.size;
                let (p, n) = (self.thin(p)?, self.one(n)?);
                Val::One(self.b.offset(p, n, size))
            }
            Rvalue::AtomicLoad(p, order) => {
                let p = self.thin(p)?;
                match self.unit.class(ty)? {
                    Class::One(l) => Val::One(self.b.push(Op::AtomicLoad(l.ty, p.into(), given_order(order)), &[l.ty])[0]),
                    Class::Empty => Val::Nothing,
                    _ => return Err(self.unit.failed("an atomic value is a number or a pointer")),
                }
            }
            Rvalue::VolatileLoad(p) => {
                let p = self.thin(p)?;
                let Class::One(l) = self.unit.class(ty)? else { return Err(self.unit.failed("a volatile value is a number")) };
                Val::One(self.b.load(l.ty, p, Access { volatile: true, ..access(l.ty, u64::MAX) }))
            }
            Rvalue::Atomic(op, p, v, order) => {
                let i = self.int_of(ty).ok_or_else(|| self.unit.failed("an atomic operation on something that is not a number"))?;
                let (p, v) = (self.thin(p)?, self.one(v)?);
                Val::One(self.update(*op, p, v, i, given_order(order)))
            }
            Rvalue::AtomicExchangeIf(list) => {
                let [p, a, b, success, failure] = &**list;
                let (p, a, b) = (self.thin(p)?, self.one(a)?, self.one(b)?);
                let t = self.b.ty(a);
                Val::One(self.b.push(Op::AtomicExchange(p.into(), a, b, given_order(success), given_order(failure)), &[t])[0])
            }
        };
        self.write(to, v)
    }

    /// Changes a number in memory at once. Gives the value before.
    fn update(&mut self, op: AtomicOp, p: Value, v: Value, i: Int, order: Order) -> Value {
        let t = self.b.ty(v);
        let how = match op {
            AtomicOp::Swap => Update::Swap,
            AtomicOp::Add => Update::Add,
            AtomicOp::Sub => Update::Sub,
            AtomicOp::And => Update::And,
            AtomicOp::Or => Update::Or,
            AtomicOp::Xor => Update::Xor,
            AtomicOp::Min => if i.signed() { Update::MinSigned } else { Update::MinUnsigned },
            AtomicOp::Max => if i.signed() { Update::MaxSigned } else { Update::MaxUnsigned },
        };
        let leaves_range = matches!(op, AtomicOp::Add | AtomicOp::Sub) && i.bits() < t.bits();
        if !leaves_range {
            return self.b.push(Op::AtomicUpdate(how, p.into(), v, order), &[t])[0];
        }
        // The number is narrower than what holds it, so the result has to be wrapped before anyone
        // sees it: it is exchanged as soon as nothing has changed in between.
        let (again, done) = (self.b.block(), self.b.block());
        let old = self.b.param(again, t);
        let first = self.b.push(Op::AtomicLoad(t, p.into(), Order::Relaxed), &[t])[0];
        self.b.jump(lir::Target { block: again, args: vec![first] });
        self.b.switch_to(again);
        let new = self.b.binary(if op == AtomicOp::Add { Binary::Add } else { Binary::Sub }, old, v);
        let new = self.wrap(new, i);
        let seen = self.b.push(Op::AtomicExchange(p.into(), old, new, order, Order::Relaxed), &[t])[0];
        let same = self.b.compare(Compare::Equal, seen, old);
        self.b.branch(same, done, lir::Target { block: again, args: vec![seen] }, Some(true));
        self.b.switch_to(done);
        old
    }

    fn make(&mut self, to: &Place, variant: u32, parts: &[(u32, Operand)]) -> Answer<()> {
        let layout = self.unit.layout(to.ty(&self.mir))?;
        let Spot::Memory(a, n, _) = self.spot(to)? else {
            // Nothing is stored, and the operands do nothing.
            return Ok(());
        };
        let (offsets, tag, null) = match &layout.shape {
            Shape::Parts(x) => (x, None, None),
            Shape::Tagged { tag, tags, variants } => (&variants[variant as usize], Some((*tag, tags[variant as usize])), None),
            Shape::Nullable { payload, parts, pointer } => (parts, None, (*payload != variant).then_some(*pointer)),
            Shape::Bits(places) => {
                let whole = Type::int(layout.size).expect("the size of an integer");
                let mut v = self.zero(whole);
                for (i, p) in parts {
                    let (first, width) = places[*i as usize];
                    let x = self.one(p)?;
                    let x = self.resize(x, whole, false);
                    let x = self.b.binary_with(Binary::And, x, low(width) as i128);
                    let x = self.shift_left(x, first);
                    v = self.b.binary(Binary::Or, v, x);
                }
                self.b.store(v, a, access(whole, n));
                return Ok(());
            }
            _ => return Err(self.unit.failed("a value made of parts that has none")),
        };
        for (i, p) in parts {
            let v = self.value(p)?;
            let o = offsets[*i as usize];
            self.store(a.plus(o as i32), after(n, o), v, self.operand_ty(p))?;
        }
        if let Some((size, tag)) = tag {
            let t = Type::int(size).expect("the size of an integer");
            let v = self.b.int(t, tag);
            self.b.store(v, a, access(t, n));
        }
        if let Some(pointer) = null {
            let v = self.zero(PTR);
            self.b.store(v, a.plus(pointer as i32), access(PTR, after(n, pointer)));
        }
        Ok(())
    }

    /// The value that data holds.
    fn stored(&mut self, d: lir::DataId, t: Ty) -> Answer<Val> {
        let align = self.unit.layout(t)?.align;
        match self.unit.class(t)? {
            Class::Memory(..) => Ok(Val::Memory(d.into(), align)),
            _ => self.load(d.into(), align, t),
        }
    }
    /// Whether an array is filled at once with zeros. Shorter ones are stored element by element, so
    /// that the elements can become values.
    fn is_long(&self, t: Ty, count: u64) -> Answer<bool> {
        Ok(self.unit.layout(t)?.size * count > 64)
    }
    /// Fills an array with a value, or with zeros.
    fn repeat(&mut self, to: &Place, v: Option<Val>, t: Ty, count: u64) -> Answer<()> {
        let size = self.unit.layout(t)?.size;
        let Spot::Memory(a, n, _) = self.spot(to)? else { return Ok(()) };
        let Some(v) = v else {
            let (to, byte, bytes) = (self.b.address(a), self.b.int(Type::I8, 0), self.b.size(size * count));
            self.b.push(Op::Fill { to, byte, bytes, align: n as u32 }, &[]);
            return Ok(());
        };
        if count <= 16 {
            for i in 0..count {
                self.store(a.plus((i * size) as i32), after(n, i * size), v, t)?;
            }
            return Ok(());
        }
        let (body, done) = (self.b.block(), self.b.block());
        let next = self.b.param(body, Type::I64);
        let start = self.b.address(a);
        let first = self.b.size(0);
        self.b.jump(lir::Target { block: body, args: vec![first] });
        self.b.switch_to(body);
        let at = self.b.offset(start, next, size);
        self.store(at.into(), after(n, size), v, t)?;
        let next = self.b.binary_with(Binary::Add, next, 1);
        let more = self.b.compare_with(Compare::LessUnsigned, next, count as i128);
        self.b.branch(more, lir::Target { block: body, args: vec![next] }, done, None);
        self.b.switch_to(done);
        Ok(())
    }

    /// The position of the variant that a place holds, as an `i32`.
    fn variant(&mut self, p: &Place) -> Answer<Value> {
        let layout = self.unit.layout(p.ty(&self.mir))?;
        let spot = self.spot(p)?;
        let Spot::Memory(a, n, _) = spot else { return Err(self.unit.failed("an enum is nowhere")) };
        match &layout.shape {
            Shape::Tagged { tag, tags, .. } => {
                let t = Type::int(*tag).expect("the size of an integer");
                let range = tags.iter().min().copied().zip(tags.iter().max().copied());
                let v = self.b.load(t, a, Access { range, ..known(t, n) });
                if tags.iter().enumerate().all(|(i, t)| i as u128 == *t) {
                    return Ok(self.resize(v, Type::I32, false));
                }
                let mut out = self.b.int(Type::I32, 0);
                for (i, tag) in tags.iter().enumerate() {
                    let same = self.b.compare_with(Compare::Equal, v, *tag as i128);
                    let i = self.b.int(Type::I32, i as u128);
                    out = self.b.select(same, i, out);
                }
                Ok(out)
            }
            Shape::Nullable { payload, pointer, .. } => {
                let v = self.b.load(PTR, a.plus(*pointer as i32), known(PTR, after(n, *pointer)));
                let v = self.b.compare_with(if *payload == 1 { Compare::NotEqual } else { Compare::Equal }, v, 0);
                Ok(self.b.convert(lir::Convert::ExtendUnsigned, v, Type::I32))
            }
            _ => Err(self.unit.failed("the variant of something that is not an enum")),
        }
    }

    // ---- the ends of blocks ----

    fn term(&mut self, t: &Term, pos: Pos) -> Answer<()> {
        match t {
            Term::Goto(b) => self.b.jump(self.blocks[*b as usize]),
            Term::Switch(o, cases, other) => {
                let v = self.one(o)?;
                let other = self.blocks[*other as usize];
                match (&cases[..], self.b.ty(v)) {
                    ([(0, no)], Type::I8) => self.b.branch(v, other, self.blocks[*no as usize], None),
                    (_, t) => {
                        let ones = low(t.bits());
                        let cases = cases.iter().map(|(c, to)| (c & ones, self.blocks[*to as usize].into())).collect();
                        self.b.end(End::Switch(v, cases, other.into()));
                    }
                }
            }
            Term::Return => self.give_back(false)?,
            Term::Fail => self.give_back(true)?,
            Term::Unreachable => self.b.end(End::Unreachable),
            Term::Trap(t) => {
                let what = match t {
                    Trap::Message(o) => {
                        let (a, b) = self.two(o)?;
                        Val::Two(a, b)
                    }
                    t => self.text(t.text().as_bytes()),
                };
                self.report(what, pos)?;
            }
            Term::Drop(p, next) => {
                let (a, extra) = self.address(p)?;
                let next = self.blocks[*next as usize];
                let callee = match extra {
                    Some(table) => {
                        let f = self.b.load(PTR, table, FIXED);
                        let some = self.b.block();
                        let is = self.b.compare_with(Compare::NotEqual, f, 0);
                        self.b.branch(is, some, next, None);
                        self.b.switch_to(some);
                        lir::Callee::Pointer(f, Box::new(Signature { params: vec![lir::Param::new(PTR)], ..Signature::own() }))
                    }
                    None => lir::Callee::Known(self.unit.function(&Instance::Drop(p.ty(&self.mir)))?),
                };
                self.b.call(callee, vec![a], &[]);
                self.b.jump(next);
            }
            Term::Call(c) => self.call(c)?,
        }
        Ok(())
    }

    fn give_back(&mut self, failed: bool) -> Answer<()> {
        let ret = self.mir.locals[0].ty;
        if let Some(Plan { result: Way::Pieces(pieces), .. }) = &self.plan {
            let pieces = pieces.clone();
            let Spot::Memory(a, n, _) = self.spot(&Place::of(0))? else { return Err(self.unit.failed("a result that is nowhere")) };
            let out = self.pieces(a, n.max(8), &pieces);
            self.b.end(End::Return(out));
            return Ok(());
        }
        let class = self.unit.class(ret)?;
        let mut out = Vec::new();
        if self.mir.error.is_some() {
            out.push(self.b.int(Type::I8, failed as u128));
        }
        if failed {
            if let (Some(e), Some(at)) = (self.mir.error, self.error) {
                let ty = self.mir.locals[e as usize].ty;
                let v = self.read(&Place::of(e))?;
                self.store(at.into(), self.unit.layout(ty)?.align, v, ty)?;
            }
            if self.result.is_none() {
                // Nobody looks at the result.
                out.extend(class.leaves().map(|l| self.zero(l.ty)).collect::<Vec<_>>());
            }
        } else {
            match (self.read(&Place::of(0))?, self.result) {
                // A result in memory is there already.
                (Val::Memory(..) | Val::Nothing, _) => {}
                (v, Some(at)) => self.store(at.into(), self.unit.layout(ret)?.align, v, ret)?,
                (Val::One(v), None) => out.push(v),
                (Val::Two(v, w), None) => out.extend([v, w]),
            }
        }
        self.b.end(End::Return(out));
        Ok(())
    }

    /// An argument that is given by its address. The callee may change it, so a copy is made of what
    /// the caller keeps, and of what the result of the call replaces.
    fn lend(&mut self, o: &Operand, dest: &Place) -> Answer<Value> {
        let ty = self.operand_ty(o);
        let l = self.unit.layout(ty)?;
        if let Operand::Move(p) = o
            && p.local != dest.local
            && p.steps.iter().all(|s| matches!(s.0, Proj::Field(_) | Proj::Variant(_)))
            && let Spot::Memory(a, n, _) = self.spot(p)?
            && n >= l.align {
                return Ok(self.b.address(a));
            }
        let v = self.value(o)?;
        let s = self.b.slot(l.size, l.align);
        self.store(s.into(), l.align, v, ty)?;
        Ok(self.b.address(s))
    }

    /// Reads a value in pieces.
    fn pieces(&mut self, a: Address, align: u64, pieces: &[(Type, u64)]) -> Vec<Value> {
        // Bytes between the parts of a struct may have no value, so nothing is said about the pieces.
        pieces.iter().map(|(ty, at)| self.b.load(*ty, a.plus(*at as i32), access(*ty, after(align, *at)))).collect()
    }

    /// Where the bytes of an argument are, so that as many can be read as C reads, at an address that is a multiple
    /// of `align`. The memory is only read.
    fn bytes_of(&mut self, o: &Operand, bytes: u64, align: u64) -> Answer<(Address, u64)> {
        let ty = self.operand_ty(o);
        let l = self.unit.layout(ty)?;
        let v = self.value(o)?;
        if let Val::Memory(a, n) = v
            && n >= align && l.size >= bytes {
                return Ok((a, n));
            }
        let align = align.max(l.align);
        let s = self.b.slot(bytes.max(l.size), align);
        self.store(s.into(), align, v, ty)?;
        Ok((s.into(), align))
    }

    /// A call by the rules of C.
    fn call_c(&mut self, c: &Call, sig: &FnTy) -> Answer<()> {
        // A variadic function gets more than its declaration says, so each call has a signature of its own.
        let mut sig = sig.clone();
        sig.params.extend(c.args.iter().skip(sig.params.len()).map(|a| self.operand_ty(a)).collect::<Vec<_>>());
        let mut plan = self.unit.plan(&sig)?;
        // Who is called is decided before the arguments, in case they are its parts.
        let callee = match &c.callee {
            Callee::Direct(i) => lir::Callee::Known(self.unit.function(i)?),
            Callee::Foreign(d) => {
                let declared = self.unit.declaration(*d)?;
                plan.signature.named = declared.named;
                let (f, fits) = self.unit.foreign(&self.unit.foreign_name(*d), &declared);
                if fits && declared.named.is_none() {
                    lir::Callee::Known(f)
                } else {
                    lir::Callee::Pointer(self.b.func(f), Box::new(plan.signature.clone()))
                }
            }
            Callee::Pointer(p, _) => lir::Callee::Pointer(self.one(p)?, Box::new(plan.signature.clone())),
            _ => return Err(self.unit.failed("a call of C that is no call of a function")),
        };
        let mut args: Vec<Value> = Vec::new();
        if plan.result == Way::Address {
            args.push(self.address(&c.dest)?.0);
        }
        for (a, (fill, way)) in c.args.iter().zip(&plan.params) {
            for _ in 0..*fill {
                let p = &plan.signature.params[args.len()];
                let nothing = if p.facts.passing == Passing::Copy {
                    let s = self.b.slot(8, 8);
                    let zero = self.b.int(Type::I64, 0);
                    self.b.store(zero, s, Access::aligned(8));
                    self.b.address(s)
                } else {
                    self.zero(p.ty)
                };
                args.push(nothing);
            }
            match way {
                Way::Nothing => drop(self.value(a)?),
                Way::Scalar => match self.value(a)? {
                    Val::One(v) => args.push(v),
                    _ => return Err(self.unit.failed("a number for C that is none")),
                },
                Way::Pieces(pieces) => {
                    let ty = self.operand_ty(a);
                    let leaves: Vec<Leaf> = self.unit.class(ty)?.leaves().collect();
                    // The parts of a small struct are values already, and often they are the pieces.
                    if leaves.len() == pieces.len() && leaves.iter().zip(pieces).all(|(l, p)| (l.ty, l.at as u64) == *p) {
                        match self.value(a)? {
                            Val::One(v) => args.push(v),
                            Val::Two(v, w) => args.extend([v, w]),
                            _ => return Err(self.unit.failed("a small value for C that is in memory")),
                        }
                        continue;
                    }
                    let end = pieces.iter().map(|p| p.1 + p.0.size() as u64).max().unwrap_or(0);
                    let (at, n) = self.bytes_of(a, end, 1)?;
                    args.extend(self.pieces(at, n, pieces));
                }
                Way::Copy { size, align } => {
                    let (at, _) = self.bytes_of(a, *size, *align)?;
                    args.push(self.b.address(at));
                }
                Way::Address => {
                    let v = self.lend(a, &c.dest)?;
                    args.push(v);
                }
            }
        }
        let types: Vec<Type> = plan.signature.results.iter().map(|r| r.ty).collect();
        let results = self.b.call(callee, args, &types);
        let ty = c.dest.ty(&self.mir);
        match &plan.result {
            Way::Scalar => self.write(&c.dest, Val::One(results[0]))?,
            Way::Pieces(pieces) => {
                let l = self.unit.layout(ty)?;
                let align = l.align.max(8);
                let s = self.b.slot(l.size.next_multiple_of(8), align);
                for (v, (ty, at)) in results.iter().zip(pieces) {
                    self.b.store(*v, Address::from(s).plus(*at as i32), access(*ty, after(align, *at)));
                }
                let v = self.load(s.into(), align, ty)?;
                self.write(&c.dest, v)?;
            }
            _ => {}
        }
        self.go_on(c)
    }

    fn call(&mut self, c: &Call) -> Answer<()> {
        let ty = c.dest.ty(&self.mir);
        let class = self.unit.class(ty)?;
        let foreign = match &c.callee {
            Callee::Foreign(d) => Some(self.unit.layouts.cx.sig(*d).ty.clone()),
            Callee::Pointer(_, s) if s.c => Some((**s).clone()),
            Callee::Direct(i) => match i {
                Instance::Fn(d, _) if self.unit.is_c(i) => Some(self.unit.layouts.cx.sig(*d).ty.clone()),
                _ => None,
            },
            _ => None,
        };
        if let Some(sig) = foreign {
            return self.call_c(c, &sig);
        }
        // A constant has been calculated while compiling.
        if let Callee::Direct(i @ Instance::Value(..)) = &c.callee {
            let d = self.unit.constant(i, ty)?;
            let v = self.stored(d, ty)?;
            self.write(&c.dest, v)?;
            return self.go_on(c);
        }
        // The hidden parameters come first. A result that can be scalars goes to a slot of its own,
        // so that its destination needs no address.
        let mut args: Vec<Value> = Vec::new();
        let mut own = None;
        if by_address(class, c.fail.is_some()) {
            args.push(if let Class::Memory(..) = class {
                self.address(&c.dest)?.0
            } else {
                let l = self.unit.layout(ty)?;
                let s = self.b.slot(l.size, l.align);
                own = Some((s, l.align));
                self.b.address(s)
            });
        }
        if let Some((p, _)) = &c.fail
            && self.unit.class(p.ty(&self.mir))? != Class::Empty {
                args.push(self.address(p)?.0);
            }
        // Who is called is decided before the arguments, in case they are its parts.
        let error = c.fail.as_ref().map(|f| f.0.ty(&self.mir));
        let mut skip = 0;
        // Its type would say too much about the first argument of a method that is not known.
        let object = |unit: &Unit| unit.layouts.cx.types.mk(TyKind::PtrMut(unit.layouts.cx.types.unit()));
        let callee = match &c.callee {
            Callee::Direct(i) => lir::Callee::Known(self.unit.function(i)?),
            Callee::Virtual(slot, sig) => {
                let (data, table) = self.two(&c.args[0])?;
                args.push(data);
                skip = 1;
                let mut params = sig.params.clone();
                params[0] = object(self.unit);
                let s = self.unit.signature(&params, sig.ret, error)?;
                let f = self.b.load(PTR, Address::from(table).plus(24 + 8 * *slot as i32), FIXED);
                lir::Callee::Pointer(f, Box::new(s))
            }
            Callee::Pointer(p, sig) => {
                let f = self.one(p)?;
                let s = self.unit.signature(&sig.params, sig.ret, error)?;
                lir::Callee::Pointer(f, Box::new(s))
            }
            Callee::Callable(p, sig) => {
                let (data, code) = self.two(p)?;
                args.push(data);
                let params: Vec<Ty> = std::iter::once(object(self.unit)).chain(sig.params.iter().copied()).collect();
                let s = self.unit.signature(&params, sig.ret, error)?;
                lir::Callee::Pointer(code, Box::new(s))
            }
            Callee::Foreign(_) | Callee::Abstract(..) => return Err(self.unit.failed("a call of something that is not known")),
        };
        for a in &c.args[skip..] {
            match self.unit.class(self.operand_ty(a))? {
                Class::Memory(..) => {
                    let v = self.lend(a, &c.dest)?;
                    args.push(v);
                }
                _ => match self.value(a)? {
                    Val::One(v) => args.push(v),
                    Val::Two(v, w) => args.extend([v, w]),
                    _ => {}
                },
            }
        }
        let signature = match &callee {
            lir::Callee::Known(f) => &self.unit.module.functions[f.index()].signature,
            lir::Callee::Pointer(_, s) => s,
        };
        let types: Vec<Type> = signature.results.iter().map(|r| r.ty).collect();
        let mut results = self.b.call(callee, args, &types);
        if let Some((_, handler)) = &c.fail {
            let handler = self.blocks[*handler as usize];
            let failed = results.remove(0);
            match c.next {
                Some(next) if own.is_none() && results.is_empty() => {
                    self.b.branch(failed, handler, self.blocks[next as usize], Some(false));
                    return Ok(());
                }
                _ => {
                    let fine = self.b.block();
                    self.b.branch(failed, handler, fine, Some(false));
                    self.b.switch_to(fine);
                }
            }
        }
        let v = match (own, &results[..]) {
            (Some((s, align)), _) => self.load(s.into(), align, ty)?,
            (None, [v]) => Val::One(*v),
            (None, [v, w]) => Val::Two(*v, *w),
            _ => Val::Nothing,
        };
        self.write(&c.dest, v)?;
        self.go_on(c)
    }
    fn go_on(&mut self, c: &Call) -> Answer<()> {
        match c.next {
            Some(n) => self.b.jump(self.blocks[n as usize]),
            // The type of what is called says that it does not return.
            None => self.b.end(End::Unreachable),
        }
        Ok(())
    }
}

/// The table of a trait object never changes.
const FIXED: Access = Access { align: 8, volatile: false, constant: true, range: None, written: true };

/// An access to a scalar whose address is a multiple of `align`. More than the scalar's own size says
/// nothing.
fn access(ty: Type, align: u64) -> Access {
    Access::aligned(align.min(ty.size() as u64) as u32)
}
/// The same for a load of something that a program has given a value (MEM-5, UNS-5).
fn known(ty: Type, align: u64) -> Access {
    Access { written: true, ..access(ty, align) }
}

/// The order of an atomic operation. One that only the running program knows becomes the strongest,
/// which is right in place of every other one.
fn given_order(o: &Operand) -> Order {
    match o {
        Operand::Const(Constant::Variant(v), _) => Order::ALL[*v as usize],
        _ => Order::Sequential,
    }
}

/// A number whose lowest bits are ones.
pub(crate) fn low(bits: u32) -> u128 {
    if bits >= 128 { u128::MAX } else { (1 << bits) - 1 }
}
