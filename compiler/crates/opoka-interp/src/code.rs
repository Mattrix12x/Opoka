//! Graphs in the form that runs: places are offsets and steps, and every size is known.

use crate::machine::{Machine, Stop};
use crate::memory::GAP_SIZE;
use crate::show::{compared, Sides};
use opoka_mir::mir::{self, AtomicOp, BinOp, Constant, Convert, Instance, Mir, Operand, Pos, Proj, Rvalue, StmtKind, Term};
use opoka_mir::{describe, Shape};
use opoka_types::hir::Op;
use opoka_types::ty::{Int, Ty, TyKind};
use std::rc::Rc;

pub(crate) struct Code {
    pub name: String,
    /// What the machine calls the function.
    pub number: u32,
    /// It belongs to the library, or the compiler has made it: messages also say who has called it.
    pub library: bool,
    pub frame: u64,
    /// Where the bytes begin that keep the variables apart whose addresses are taken.
    pub gaps: Rc<[u64]>,
    /// The offset and the size of each parameter.
    pub params: Vec<(u64, u64)>,
    /// What each of them lends to the function, if it is a borrow or a view.
    pub lends: Vec<Option<Lends>>,
    pub ret: (u64, u64),
    pub error: Option<(u64, u64)>,
    pub blocks: Vec<Block>,
}

pub(crate) struct Block {
    pub stmts: Vec<Do>,
    pub term: End,
    /// Where each statement is in the source, and then the end.
    pub places: Vec<Pos>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Step {
    Add(u64),
    /// Goes to where a pointer points, which is a multiple of the number. With `fat`, what comes with the pointer is kept. A borrow
    /// may have been lost since it was made, which cannot happen to a raw pointer or a box.
    Follow { fat: bool, align: u64, raw: bool },
    /// An element: the offset of the index in the frame, and the size of an element.
    Element(u64, u64),
}

/// What a borrow promises about the bytes that it leads to (UNS-6): the same that machine code relies on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lends {
    pub exclusive: bool,
    /// The size of what it leads to, or of an element of a view.
    pub size: u64,
    pub view: bool,
}

/// A place: an offset in the frame, and the way from there.
#[derive(Clone, Debug)]
pub(crate) struct At {
    pub offset: u64,
    pub steps: Vec<Step>,
    /// A part of an integer: the first bit and the number of bits (MEM-36).
    pub bits: Option<(u32, u32)>,
}

/// How a value is read from its bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Num {
    Int(Int),
    Float(u8),
    /// Bytes without a meaning here.
    Raw,
}

#[derive(Clone, Debug)]
pub(crate) enum Val {
    Const(u128),
    At(At, u64, Num, Valid),
}

/// Which numbers a type allows, if not all that its bytes can hold (UNS-5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Valid {
    All,
    Bool,
    Char,
}

pub(crate) enum Do {
    Copy { to: At, value: Val, size: u64 },
    /// A borrow says how many bytes it is of, and what their address is a multiple of. A raw pointer promises nothing.
    /// One that is made of a raw pointer lends what is there.
    Borrow { to: At, of: At, fat: bool, whole: Option<(u64, u64)>, lends: Option<Lends> },
    /// A raw pointer that becomes a borrow of so many bytes, at a multiple of what.
    Trust { to: At, a: Val, size: u64, align: u64, lends: Option<Lends> },
    Binary { to: At, op: BinOp, a: Val, b: Val, num: Num, checked: Option<Trouble>, size: u64 },
    Overflowing { op: BinOp, a: Val, b: Val, int: Int, value: At, overflow: At },
    Neg { to: At, a: Val, num: Num, checked: Option<Trouble>, size: u64 },
    Not { to: At, a: Val, num: Num, size: u64 },
    Convert { to: At, how: Convert, a: Val, from: Num, into: Num, size: u64 },
    /// The number of an address.
    Number { to: At, a: Val, place: String },
    /// A pointer with this number. Nobody knows through what it was made.
    Pointer { to: At, a: Val },
    Math { to: At, op: Op, a: Val, num: Num, size: u64 },
    /// Parts at offsets, then the tag of a variant.
    New { to: At, parts: Vec<(u64, u64, Val)>, tag: Option<(u64, u128)>, null: Option<u64> },
    Bits { to: At, parts: Vec<(u32, u32, Val)>, size: u64 },
    Repeat { to: At, value: Val, size: u64, count: u64 },
    /// The value of a constant, so many times.
    Constants { to: At, from: crate::memory::Address, size: u64, count: u64 },
    /// The variant of an enum: the size of its tag and the tags, or where the pointer is.
    Variant { to: At, of: At, tags: Tags },
    /// Two words next to each other. For a view, the second one says how many elements there are of this size, at a multiple of what.
    Pair { to: At, a: Val, b: Val, view: Option<(u64, u64)>, lends: Option<Lends> },
    /// The first or the second word of a pair.
    Half { to: At, a: Val, second: bool },
    SizeOf { to: At, a: Val, fixed: Option<u64>, align: bool },
    Offset { to: At, p: Val, n: Val, size: u64 },
    CopyMemory { to: Val, from: Val, count: Val, size: u64, align: u64 },
    FillMemory { to: Val, byte: Val, count: Val, size: u64, align: u64 },
    /// Also what the condition has compared, if it is an `assert` of the program.
    Assert { cond: Val, trouble: Trouble, sides: Option<Box<Sides>> },
    Store { p: Val, v: Val, size: u64 },
    Load { to: At, p: Val, size: u64 },
    /// The last value of these is an ordering, or the last two for one that may fail.
    AtomicStore { p: Val, v: Val, size: u64, order: Val },
    AtomicLoad { to: At, p: Val, size: u64, order: Val },
    Atomic { to: At, op: AtomicOp, p: Val, v: Val, int: Int, size: u64, order: Val },
    ExchangeIf { to: At, p: Val, a: Val, b: Val, size: u64, success: Val, failure: Val },
    Fence(Val),
    /// The thread waits in a loop.
    Yield,
    /// Inline assembly, at a place in the source.
    Asm(String),
    /// Whether the processor has something, at a place in the source.
    Feature { to: At, place: String },
}

impl Do {
    /// Whether it matters to other threads when this happens.
    pub fn is_shared(&self) -> bool {
        matches!(self, Do::AtomicStore { .. } | Do::AtomicLoad { .. } | Do::Atomic { .. } | Do::ExchangeIf { .. } | Do::Fence(_))
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Tags {
    Tag(u64, Vec<u128>),
    Pointer(u64, u32),
}

/// What a trap reports.
#[derive(Clone, Debug)]
pub(crate) struct Trouble {
    pub what: String,
    pub place: String,
}

pub(crate) enum End {
    Goto(u32),
    Switch(Val, Vec<(u128, u32)>, u32),
    Call { who: Who, args: Vec<(Val, u64)>, to: At, next: Option<u32>, fail: Option<(At, u32)> },
    Drop { of: At, what: What, next: u32 },
    Return,
    Fail,
    Trap(Trouble, Option<Val>),
    Unreachable,
}

pub(crate) enum What {
    /// The function that destroys the type.
    Known(u32),
    Object,
}

pub(crate) enum Who {
    Known(u32),
    /// A foreign function by its name, and where it is called.
    Host(String, String),
    /// The method at this position in the table of the first argument.
    Virtual(u32),
    Pointer(Val),
    Callable(Val),
}

struct Translate<'x, 'm, 'p, 'a> {
    m: &'x mut Machine<'m, 'p, 'a>,
    /// Shared, since the machine that is changed beside it holds borrows of other things.
    mir: Rc<Mir>,
    offsets: Vec<u64>,
}

type Answer<T> = Result<T, Stop>;

pub(crate) fn translate(m: &mut Machine, mir: Rc<Mir>, number: u32) -> Answer<Code> {
    let mut offsets = Vec::new();
    let mut gaps = Vec::new();
    let mut frame = 0u64;
    let lent = lent(&mir);
    for (l, lent) in mir.locals.iter().zip(lent) {
        let layout = m.layout(l.ty)?;
        frame = frame.next_multiple_of(layout.align.max(1));
        // What is before it may be anything, so there is a gap on both sides.
        if lent && offsets.last().is_some() && gaps.last() != Some(&(frame.wrapping_sub(GAP_SIZE))) {
            gaps.push(frame);
            frame = (frame + GAP_SIZE).next_multiple_of(layout.align.max(1));
        }
        offsets.push(frame);
        frame += layout.size;
        if lent {
            gaps.push(frame);
            frame += GAP_SIZE;
        }
    }
    let place = |m: &mut Machine, i: usize| -> Answer<(u64, u64)> { Ok((offsets[i], m.layout(mir.locals[i].ty)?.size)) };
    let ret = place(m, 0)?;
    let params = (1..=mir.params).map(|i| place(m, i)).collect::<Answer<_>>()?;
    let lends = (1..=mir.params).map(|i| lending(m, mir.locals[i].ty)).collect::<Answer<_>>()?;
    let error = mir.error.map(|e| place(m, e as usize)).transpose()?;
    let mut t = Translate { m, mir: mir.clone(), offsets };
    let mut blocks = Vec::new();
    for (i, b) in mir.blocks.iter().enumerate() {
        let (mut stmts, mut places) = (Vec::new(), Vec::new());
        for (j, s) in b.stmts.iter().enumerate() {
            t.stmt(&s.kind, s.pos, (i, j), &mut stmts)?;
            places.resize(stmts.len(), s.pos);
        }
        let term = t.term(&b.term, b.pos, &mut stmts)?;
        places.resize(stmts.len() + 1, b.pos);
        blocks.push(Block { stmts, term, places });
    }
    let ours = |p: &Pos| m.layouts.cx.modules.get(p.module as usize).is_none_or(|m| m.library);
    let library = blocks.iter().flat_map(|b| &b.places).all(ours);
    Ok(Code { name: mir.name.clone(), number, library, frame, gaps: gaps.into(), params, lends, ret, error, blocks })
}

/// What a value of a type lends, if it is a borrow or a view. What is shared and can change all the same says nothing, and a
/// device changes its memory by itself.
fn lending(m: &Machine, t: Ty) -> Answer<Option<Lends>> {
    let (e, exclusive, view) = match &*m.layouts.cx.types.kind(t) {
        TyKind::Ref(e) => (*e, false, false),
        TyKind::RefMut(e) => (*e, true, false),
        TyKind::Span(e) => (*e, false, true),
        TyKind::SpanMut(e) => (*e, true, true),
        TyKind::Str => return Ok(Some(Lends { exclusive: false, size: 1, view: true })),
        _ => return Ok(None),
    };
    if if exclusive { m.layouts.is_of_device(e) } else { m.layouts.changes_when_shared(e) } {
        return Ok(None);
    }
    Ok(Some(Lends { exclusive, size: m.layout(e)?.size, view }))
}

/// Which variables a pointer can lead to.
fn lent(mir: &Mir) -> Vec<bool> {
    let mut lent = vec![false; mir.locals.len()];
    for s in mir.blocks.iter().flat_map(|b| &b.stmts) {
        if let StmtKind::Assign(_, Rvalue::Ref(_, p) | Rvalue::Address(p)) = &s.kind
            && !p.steps.iter().any(|s| matches!(s.0, Proj::Deref))
        {
            lent[p.local as usize] = true;
        }
    }
    lent
}

pub(crate) fn num(k: &TyKind) -> Num {
    match k {
        TyKind::Float(n) => Num::Float(*n),
        k => opoka_mir::layout::int_of(k).map_or(Num::Raw, Num::Int),
    }
}

impl Translate<'_, '_, '_, '_> {
    fn kind(&self, t: Ty) -> Rc<TyKind> {
        self.m.layouts.cx.types.kind(t)
    }
    fn size(&self, t: Ty) -> Answer<u64> {
        Ok(self.m.layout(t)?.size)
    }

    fn at(&mut self, p: &mir::Place) -> Answer<At> {
        let mut at = At { offset: self.offsets[p.local as usize], steps: Vec::new(), bits: None };
        let mut ty = self.mir.locals[p.local as usize].ty;
        let mut variant = 0;
        let add = |at: &mut At, n: u64| match at.steps.last_mut() {
            _ if n == 0 => {}
            None => at.offset += n,
            Some(Step::Add(m)) => *m += n,
            Some(_) => at.steps.push(Step::Add(n)),
        };
        for (step, to) in &p.steps {
            match step {
                Proj::Deref => {
                    if let TyKind::Adt(..) = &*self.kind(ty) {
                        // The pointer of a box is its first field.
                        if let Shape::Parts(o) = &self.m.layout(ty)?.shape {
                            add(&mut at, o[0]);
                        }
                    }
                    let object = opoka_mir::is_object(self.m.layouts.cx, *to);
                    let raw = !matches!(&*self.kind(ty), TyKind::Ref(_) | TyKind::RefMut(_));
                    at.steps.push(Step::Follow { fat: object, align: if object { 1 } else { self.m.layout(*to)?.align.max(1) }, raw });
                }
                Proj::Variant(v) => variant = *v,
                Proj::Field(i) => {
                    match &self.m.layout(ty)?.shape {
                        Shape::Parts(o) => add(&mut at, o[*i as usize]),
                        Shape::Tagged { variants, .. } => add(&mut at, variants[variant as usize][*i as usize]),
                        Shape::Nullable { parts, .. } => add(&mut at, parts[*i as usize]),
                        Shape::Bits(parts) => at.bits = Some(parts[*i as usize]),
                        _ => return Err(self.m.confused("a field of something without fields")),
                    }
                    variant = 0;
                }
                Proj::Index(l) => {
                    let stride = self.size(*to)?;
                    if !matches!(&*self.kind(ty), TyKind::Array(..)) {
                        at.steps.push(Step::Follow { fat: false, align: self.m.layout(*to)?.align.max(1), raw: false });
                    }
                    at.steps.push(Step::Element(self.offsets[*l as usize], stride));
                }
            }
            ty = *to;
        }
        Ok(at)
    }

    fn val(&mut self, o: &Operand) -> Answer<Val> {
        Ok(match o {
            Operand::Copy(p) | Operand::Move(p) => {
                let ty = p.ty(&self.mir);
                let n = num(&self.kind(ty));
                let valid = match &*self.kind(ty) {
                    TyKind::Bool => Valid::Bool,
                    TyKind::Char => Valid::Char,
                    _ => Valid::All,
                };
                Val::At(self.at(p)?, self.size(ty)?, n, valid)
            }
            Operand::Const(c, ty) => {
                let size = self.size(*ty)?;
                let v = match c {
                    Constant::Int(v) => *v,
                    Constant::Float(v) => if size == 4 { (*v as f32).to_bits() as u128 } else { v.to_bits() as u128 },
                    Constant::Str(s) => self.m.literal(s.as_bytes())?,
                    Constant::Bytes(s) => self.m.literal(s)?,
                    Constant::Fn(i) => self.m.address_of(i.clone()) as u128,
                    Constant::Static(d) => self.m.static_address(*d)? as u128,
                    Constant::Variant(v) => match &self.m.layout(*ty)?.shape {
                        Shape::Tagged { tags, .. } => tags[*v as usize],
                        _ => return Err(self.m.confused("a variant of something that is not an enum")),
                    },
                    Constant::Unknown => return Err(self.m.confused("a constant that is not known")),
                };
                Val::Const(v)
            }
        })
    }
    fn num_of(&self, o: &Operand) -> Num {
        let ty = match o {
            Operand::Copy(p) | Operand::Move(p) => p.ty(&self.mir),
            Operand::Const(_, t) => *t,
        };
        num(&self.kind(ty))
    }
    fn ty_of(&self, o: &Operand) -> Ty {
        match o {
            Operand::Copy(p) | Operand::Move(p) => p.ty(&self.mir),
            Operand::Const(_, t) => *t,
        }
    }
    fn sides(&mut self, (block, before): (usize, usize), cond: &Operand) -> Answer<Option<Box<Sides>>> {
        let cx = self.m.layouts.cx;
        let mir = self.mir.clone();
        let Some((a, b)) = compared(&mir, |d| cx.def(d).name.to_string(), block, before, cond) else { return Ok(None) };
        Ok(Some(Box::new(Sides((self.val(a)?, self.ty_of(a)), (self.val(b)?, self.ty_of(b))))))
    }

    fn trouble(&self, what: String, pos: Pos) -> Trouble {
        Trouble { what, place: describe(self.m.layouts.cx, pos) }
    }

    fn tags(&mut self, t: Ty) -> Answer<Tags> {
        Ok(match &self.m.layout(t)?.shape {
            Shape::Tagged { tag, tags, .. } => Tags::Tag(*tag, tags.clone()),
            Shape::Nullable { payload, pointer, .. } => Tags::Pointer(*pointer, *payload),
            _ => return Err(self.m.confused("the variant of something that is not an enum")),
        })
    }

    fn stmt(&mut self, s: &StmtKind, pos: Pos, at: (usize, usize), out: &mut Vec<Do>) -> Answer<()> {
        out.push(match s {
            StmtKind::Assign(to, r) => {
                let ty = to.ty(&self.mir);
                let size = self.size(ty)?;
                let target = self.at(to)?;
                return self.rvalue(target, ty, size, r, pos, out);
            }
            StmtKind::Overflowing { op, a, b, value, overflow } => {
                let Num::Int(int) = self.num_of(a) else { return Err(self.m.confused("arithmetic on something that is not a number")) };
                Do::Overflowing { op: *op, a: self.val(a)?, b: self.val(b)?, int, value: self.at(value)?, overflow: self.at(overflow)? }
            }
            StmtKind::Assert(c, t) => {
                let trouble = self.trouble(t.text(), pos);
                let sides = match t {
                    mir::Trap::Assert => self.sides(at, c)?,
                    _ => None,
                };
                Do::Assert { cond: self.val(c)?, trouble, sides }
            }
            StmtKind::FillMemory { to, byte, count, ty } => Do::FillMemory { to: self.val(to)?, byte: self.val(byte)?, count: self.val(count)?, size: self.size(*ty)?, align: self.m.layout(*ty)?.align.max(1) },
            StmtKind::CopyMemory { to, from, count, ty } => Do::CopyMemory { to: self.val(to)?, from: self.val(from)?, count: self.val(count)?, size: self.size(*ty)?, align: self.m.layout(*ty)?.align.max(1) },
            // A handler on the same thread sees every access in order here.
            StmtKind::End(_) | StmtKind::Open(..) | StmtKind::Watch(..) | StmtKind::Fence(_, true) => return Ok(()),
            StmtKind::Fence(order, false) => Do::Fence(self.val(order)?),
            StmtKind::SpinHint => Do::Yield,
            // A comment alone only keeps the compiler from looking through.
            StmtKind::Asm(a) if a.template.starts_with("/*") && a.template.ends_with("*/") => {
                for o in &a.operands {
                    if let (Some(from), Some(to)) = (&o.input, o.output) {
                        self.stmt(&StmtKind::Assign(mir::Place { local: to, steps: Vec::new() }, Rvalue::Use(from.clone())), pos, at, out)?;
                    }
                }
                return Ok(());
            }
            StmtKind::Asm(_) => Do::Asm(describe(self.m.layouts.cx, pos)),
            StmtKind::AtomicStore(p, v, order) => {
                let size = self.size(self.ty_of(v))?;
                Do::AtomicStore { p: self.val(p)?, v: self.val(v)?, size, order: self.val(order)? }
            }
            StmtKind::VolatileStore(p, v) => {
                let size = self.size(self.ty_of(v))?;
                Do::Store { p: self.val(p)?, v: self.val(v)?, size }
            }
        });
        Ok(())
    }

    fn rvalue(&mut self, to: At, ty: Ty, size: u64, r: &Rvalue, pos: Pos, out: &mut Vec<Do>) -> Answer<()> {
        let kind = self.kind(ty);
        let target = num(&kind);
        out.push(match r {
            Rvalue::Use(o) => Do::Copy { to, value: self.val(o)?, size },
            Rvalue::Reborrow(p) => {
                let v = self.val(&Operand::Copy(p.clone()))?;
                Do::Copy { to, value: v, size }
            }
            Rvalue::Ref(_, p) | Rvalue::Address(p) => {
                let fat = opoka_mir::is_object(self.m.layouts.cx, p.ty(&self.mir));
                // What stands in a variable is there. Only a pointer can lead elsewhere.
                let follows = matches!(r, Rvalue::Ref(..)) && p.steps.iter().any(|s| matches!(s.0, Proj::Deref | Proj::Index(_)));
                let whole = if follows && !fat { let l = self.m.layout(p.ty(&self.mir))?; Some((l.size, l.align.max(1))) } else { None };
                // What a borrow leads to is lent already, and nothing but the owner of a box has a pointer to what is in it.
                let mut before = self.mir.locals[p.local as usize].ty;
                let mut raw = false;
                for (step, to) in &p.steps {
                    match step {
                        Proj::Deref => raw = matches!(&*self.kind(before), TyKind::Ptr(_) | TyKind::PtrMut(_)),
                        Proj::Index(_) if !matches!(&*self.kind(before), TyKind::Array(..)) => raw = false,
                        _ => {}
                    }
                    before = *to;
                }
                let lends = if raw && matches!(r, Rvalue::Ref(..)) { lending(self.m, ty)? } else { None };
                Do::Borrow { to, of: self.at(p)?, fat, whole, lends }
            }
            Rvalue::Binary(op, a, b) => {
                let n = self.num_of(a);
                Do::Binary { to, op: *op, a: self.val(a)?, b: self.val(b)?, num: n, checked: None, size }
            }
            Rvalue::Checked(op, a, b) => {
                let n = self.num_of(a);
                let trouble = self.trouble(mir::Trap::Overflow(*op).text(), pos);
                Do::Binary { to, op: *op, a: self.val(a)?, b: self.val(b)?, num: n, checked: Some(trouble), size }
            }
            Rvalue::Neg(a) => Do::Neg { to, a: self.val(a)?, num: target, checked: None, size },
            Rvalue::CheckedNeg(a) => {
                let trouble = self.trouble(mir::Trap::NegateOverflow.text(), pos);
                Do::Neg { to, a: self.val(a)?, num: target, checked: Some(trouble), size }
            }
            Rvalue::Not(a) => {
                let n = if matches!(&*kind, TyKind::Bool) { Num::Raw } else { target };
                Do::Not { to, a: self.val(a)?, num: n, size }
            }
            Rvalue::Convert(Convert::Bits, a) if matches!((&*self.kind(self.ty_of(a)), &*kind), (TyKind::Ptr(_) | TyKind::PtrMut(_), TyKind::Int(_))) => {
                Do::Number { to, a: self.val(a)?, place: describe(self.m.layouts.cx, pos) }
            }
            Rvalue::Convert(Convert::Bits, a)
                if let (TyKind::Ptr(_) | TyKind::PtrMut(_), TyKind::Ref(e) | TyKind::RefMut(e)) = (&*self.kind(self.ty_of(a)), &*kind)
                    && !opoka_mir::is_object(self.m.layouts.cx, *e) =>
            {
                let l = self.m.layout(*e)?;
                Do::Trust { to, a: self.val(a)?, size: l.size, align: l.align.max(1), lends: lending(self.m, ty)? }
            }
            Rvalue::Convert(Convert::Bits, a) if matches!((&*self.kind(self.ty_of(a)), &*kind), (TyKind::Int(_), TyKind::Ptr(_) | TyKind::PtrMut(_))) => {
                Do::Pointer { to, a: self.val(a)? }
            }
            Rvalue::Convert(how, a) => {
                let from = self.num_of(a);
                Do::Convert { to, how: *how, a: self.val(a)?, from, into: target, size }
            }
            Rvalue::Math(op, a) => {
                let n = self.num_of(a);
                Do::Math { to, op: *op, a: self.val(a)?, num: n, size }
            }
            Rvalue::New(variant, parts) => {
                let layout = self.m.layout(ty)?;
                let mut list = Vec::new();
                if let Shape::Bits(places) = &layout.shape {
                    let mut fields = Vec::new();
                    for (i, o) in parts {
                        let (first, width) = places[*i as usize];
                        fields.push((first, width, self.val(o)?));
                    }
                    out.push(Do::Bits { to, parts: fields, size });
                    return Ok(());
                }
                let (offsets, tag, null) = match &layout.shape {
                    Shape::Parts(o) => (o.clone(), None, None),
                    Shape::Tagged { tag, tags, variants } => (variants[*variant as usize].clone(), Some((*tag, tags[*variant as usize])), None),
                    Shape::Nullable { payload, parts, pointer } => (parts.clone(), None, (payload != variant).then_some(*pointer)),
                    _ => return Err(self.m.confused("a value made of parts that has none")),
                };
                for (i, o) in parts {
                    let n = self.size(self.ty_of(o))?;
                    list.push((offsets[*i as usize], n, self.val(o)?));
                }
                Do::New { to, parts: list, tag, null }
            }
            Rvalue::Array(parts) => {
                let mut list = Vec::new();
                let mut at = 0;
                for o in parts {
                    let n = self.size(self.ty_of(o))?;
                    list.push((at, n, self.val(o)?));
                    at += n;
                }
                Do::New { to, parts: list, tag: None, null: None }
            }
            Rvalue::Repeat(o, count) => {
                let n = self.size(self.ty_of(o))?;
                Do::Repeat { to, value: self.val(o)?, size: n, count: *count }
            }
            Rvalue::Constants(i, count) => {
                let TyKind::Array(e, _) = &*kind else { return Err(self.m.confused("an array of constants that is none")) };
                Do::Constants { to, from: self.m.constant(i)?, size: self.size(*e)?, count: *count }
            }
            Rvalue::Variant(p) => {
                let tags = self.tags(p.ty(&self.mir))?;
                Do::Variant { to, of: self.at(p)?, tags }
            }
            Rvalue::View(a, b) => {
                let view = match &*kind {
                    TyKind::Span(e) | TyKind::SpanMut(e) => { let l = self.m.layout(*e)?; Some((l.size, l.align.max(1))) }
                    TyKind::Str => Some((1, 1)),
                    _ => None,
                };
                Do::Pair { to, a: self.val(a)?, b: self.val(b)?, view, lends: lending(self.m, ty)? }
            }
            Rvalue::ViewPtr(a) => Do::Half { to, a: self.val(a)?, second: false },
            Rvalue::ViewLen(a) => Do::Half { to, a: self.val(a)?, second: true },
            Rvalue::Dyn(a, r) => {
                let object = match &*kind {
                    TyKind::Ref(e) | TyKind::RefMut(e) | TyKind::Ptr(e) | TyKind::PtrMut(e) => *e,
                    _ => return Err(self.m.confused("a trait object without a pointer")),
                };
                let me = self.m.layouts.cx.types.plain(r.self_ty());
                let table = self.m.table(me, object)?;
                Do::Pair { to, a: self.val(a)?, b: Val::Const(table as u128), view: None, lends: None }
            }
            Rvalue::Callable(a, what) => {
                let code = self.m.address_of(Instance::Call(*what));
                Do::Pair { to, a: self.val(a)?, b: Val::Const(code as u128), view: None, lends: None }
            }
            Rvalue::SizeOf(a) | Rvalue::AlignOf(a) => {
                let align = matches!(r, Rvalue::AlignOf(_));
                let behind = match &*self.kind(self.ty_of(a)) {
                    TyKind::Ref(e) | TyKind::RefMut(e) | TyKind::Ptr(e) | TyKind::PtrMut(e) => *e,
                    _ => return Err(self.m.confused("the size behind something that is no pointer")),
                };
                let fixed = if opoka_mir::is_object(self.m.layouts.cx, behind) { None } else { let l = self.m.layout(behind)?; Some(if align { l.align } else { l.size }) };
                Do::SizeOf { to, a: self.val(a)?, fixed, align }
            }
            Rvalue::Offset(p, n) => {
                let behind = match &*self.kind(self.ty_of(p)) {
                    TyKind::Ptr(e) | TyKind::PtrMut(e) => *e,
                    _ => return Err(self.m.confused("an offset from something that is no pointer")),
                };
                Do::Offset { to, p: self.val(p)?, n: self.val(n)?, size: self.size(behind)? }
            }
            Rvalue::AtomicLoad(p, order) => Do::AtomicLoad { to, p: self.val(p)?, size, order: self.val(order)? },
            Rvalue::VolatileLoad(p) => Do::Load { to, p: self.val(p)?, size },
            Rvalue::HasFeature(_) => Do::Feature { to, place: describe(self.m.layouts.cx, pos) },
            Rvalue::Atomic(op, p, v, order) => {
                let int = if let Num::Int(i) = target { i } else { Int::Usize };
                Do::Atomic { to, op: *op, p: self.val(p)?, v: self.val(v)?, int, size, order: self.val(order)? }
            }
            Rvalue::AtomicExchangeIf(list) => {
                let [p, a, b, success, failure] = &**list;
                Do::ExchangeIf { to, p: self.val(p)?, a: self.val(a)?, b: self.val(b)?, size, success: self.val(success)?, failure: self.val(failure)? }
            }
        });
        Ok(())
    }

    fn term(&mut self, t: &Term, pos: Pos, stmts: &mut Vec<Do>) -> Answer<End> {
        Ok(match t {
            Term::Goto(b) => End::Goto(*b),
            Term::Switch(o, cases, other) => End::Switch(self.val(o)?, cases.clone(), *other),
            Term::Drop(p, next) => {
                let ty = p.ty(&self.mir);
                let what = if opoka_mir::is_object(self.m.layouts.cx, ty) { What::Object } else { What::Known(self.m.function(Instance::Drop(ty))) };
                End::Drop { of: self.at(p)?, what, next: *next }
            }
            Term::Return => End::Return,
            Term::Fail => End::Fail,
            Term::Trap(t) => {
                let trouble = self.trouble(t.text(), pos);
                let message = if let mir::Trap::Message(o) = t { Some(self.val(o)?) } else { None };
                End::Trap(trouble, message)
            }
            Term::Unreachable => End::Unreachable,
            Term::Call(c) => {
                let to = self.at(&c.dest)?;
                let who = match &c.callee {
                    // A constant is calculated once, when code that uses it is first looked at.
                    mir::Callee::Direct(i @ Instance::Value(..)) => {
                        let from = self.m.constant(i)?;
                        let size = self.size(c.dest.ty(&self.mir))?;
                        let bytes = self.m.memory_bytes(from, size)?;
                        if size <= 16 {
                            let mut v = [0; 16];
                            v[..size as usize].copy_from_slice(&bytes);
                            stmts.push(Do::Copy { to, value: Val::Const(u128::from_le_bytes(v)), size });
                        } else {
                            stmts.push(Do::Load { to, p: Val::Const(from as u128), size });
                        }
                        return Ok(c.next.map_or(End::Unreachable, End::Goto));
                    }
                    mir::Callee::Direct(i) => Who::Known(self.m.function(i.clone())),
                    mir::Callee::Foreign(d) => Who::Host(self.m.layouts.cx.def(*d).name.to_string(), describe(self.m.layouts.cx, pos)),
                    mir::Callee::Virtual(i, _) => Who::Virtual(*i),
                    mir::Callee::Pointer(o, _) => Who::Pointer(self.val(o)?),
                    mir::Callee::Callable(o, _) => Who::Callable(self.val(o)?),
                    mir::Callee::Abstract(..) => return Err(self.m.confused("a call of something that is not known")),
                };
                let mut args = Vec::new();
                for a in &c.args {
                    args.push((self.val(a)?, self.size(self.ty_of(a))?));
                }
                let fail = match &c.fail {
                    Some((p, b)) => Some((self.at(p)?, *b)),
                    None => None,
                };
                End::Call { who, args, to, next: c.next, fail }
            }
        })
    }
}
