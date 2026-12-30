//! Checks graphs before anything relies on them. A graph that breaks a rule is a mistake of this
//! compiler, never of the program, so the rules have numbers of their own:
//!
//! - MIR-1: every local, block and position that is named exists.
//! - MIR-2: each step of a place fits the type before it, and arrives at the type that it says.
//! - MIR-3: the operands of each operation have the types that it needs, and the result fits its place.
//! - MIR-4: the ends of blocks: cases that are numbers of the type and occur once, arguments that fit
//!   what is called, and an error exactly where one can come.
//! - MIR-5: nothing is read that holds nothing on every way that leads there.
//! - MIR-6: nothing is destroyed that holds nothing, and nothing that has to be destroyed is forgotten.
//! - MIR-7: a graph that is ready to run has nothing in it that only the checks understand.

use crate::layout::{int_of, Layouts, Shape};
use crate::mir::*;
use crate::paths::{solve, Paths, State};
use opoka_types::cx::DefKind;
use opoka_types::ty::{Arg, Const, FnTy, Int, Ty, TyKind};
use rustc_hash::FxHashSet as HashSet;
use std::rc::Rc;

/// What is wrong with a graph: the rule, the block, the statement (or the number of statements for the
/// end of the block), and a sentence.
#[derive(Debug, PartialEq)]
pub struct Invalid {
    pub rule: &'static str,
    pub block: Bb,
    pub stmt: usize,
    pub what: String,
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} in block {}, statement {}: {}", self.rule, self.block, self.stmt, self.what)
    }
}

/// How far a graph has come.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    /// For one set of type arguments, before it is decided what is destroyed where.
    Lowered,
    /// After [`crate::elaborate()`].
    Ready,
}

/// Everything that is wrong with a graph whose types are all known.
pub fn verify(layouts: &Layouts, m: &Mir, stage: Stage) -> Vec<Invalid> {
    let mut v = Verifier { layouts, m, out: Vec::new(), at: (0, 0) };
    v.names();
    if !v.out.is_empty() {
        // Whatever else is asked would look at something that is not there.
        return v.out;
    }
    v.types();
    if v.out.is_empty() {
        v.values(stage);
    }
    v.out
}

/// Whether arguments and the places for what comes back fit the graph of what is called.
pub fn verify_call(layouts: &Layouts, m: &Mir, c: &Call, callee: &Mir) -> Option<String> {
    let v = Verifier { layouts, m, out: Vec::new(), at: (0, 0) };
    let given: Vec<Ty> = c.args.iter().map(|a| v.operand_ty(a)).collect();
    let wanted: Vec<Ty> = callee.locals[1..=callee.params].iter().map(|l| l.ty).collect();
    if given.len() != wanted.len() {
        return Some(format!("`{}` takes {} arguments, and gets {}", callee.name, wanted.len(), given.len()));
    }
    for (a, b) in given.iter().zip(&wanted) {
        if !v.same(*a, *b) {
            return Some(format!("`{}` takes a `{}`, and gets a `{}`", callee.name, v.show(*b), v.show(*a)));
        }
    }
    let error = callee.error.map(|e| callee.locals[e as usize].ty);
    match (&c.fail, error) {
        (None, None) => {}
        (Some((p, _)), Some(e)) if v.same(p.ty(m), e) => {}
        (Some(_), Some(e)) => return Some(format!("the error of `{}`, a `{}`, has no place of that type", callee.name, v.show(e))),
        (Some(_), None) => return Some(format!("`{}` cannot fail, and something waits for its error", callee.name)),
        (None, Some(_)) => return Some(format!("`{}` can fail, and nothing takes its error", callee.name)),
    }
    let ret = callee.locals[0].ty;
    if c.next.is_some() && !v.same(c.dest.ty(m), ret) {
        return Some(format!("`{}` returns a `{}`, and the place for it is a `{}`", callee.name, v.show(ret), v.show(c.dest.ty(m))));
    }
    None
}

/// The variants of `core.sync.Ordering`, by their positions.
const RELAXED: u32 = 0;
const ACQUIRE: u32 = 1;
const RELEASE: u32 = 2;
const ACQ_REL: u32 = 3;
const SEQ_CST: u32 = 4;
const ALL_ORDERS: &[u32] = &[RELAXED, ACQUIRE, RELEASE, ACQ_REL, SEQ_CST];

struct Verifier<'x, 'p, 'a> {
    layouts: &'x Layouts<'p, 'a>,
    m: &'x Mir,
    out: Vec<Invalid>,
    at: (Bb, usize),
}

type Checked = Result<(), String>;

impl Verifier<'_, '_, '_> {
    fn report(&mut self, rule: &'static str, what: impl Into<String>) {
        self.out.push(Invalid { rule, block: self.at.0, stmt: self.at.1, what: what.into() });
    }
    fn note(&mut self, rule: &'static str, r: Checked) {
        if let Err(what) = r {
            self.report(rule, what);
        }
    }
    fn kind(&self, t: Ty) -> Rc<TyKind> {
        self.layouts.cx.types.kind(self.layouts.cx.types.plain(t))
    }
    fn show(&self, t: Ty) -> String {
        self.layouts.cx.show(t)
    }
    fn int(&self, t: Ty) -> Option<Int> {
        int_of(&self.kind(t))
    }
    fn is_bool(&self, t: Ty) -> bool {
        *self.kind(t) == TyKind::Bool
    }
    fn is_size(&self, t: Ty) -> bool {
        matches!(&*self.kind(t), TyKind::Int(Int::Usize))
    }
    fn operand_ty(&self, o: &Operand) -> Ty {
        match o {
            Operand::Copy(p) | Operand::Move(p) => p.ty(self.m),
            Operand::Const(_, t) => *t,
        }
    }

    /// Whether two types are the same to a program that runs: how long a borrow lives, whether it is
    /// exclusive, and the effects of functions make no difference to it.
    fn same(&self, a: Ty, b: Ty) -> bool {
        use TyKind as T;
        let (a, b) = (self.layouts.cx.types.plain(a), self.layouts.cx.types.plain(b));
        if a == b {
            return true;
        }
        match (&*self.kind(a), &*self.kind(b)) {
            (T::Ref(x) | T::RefMut(x), T::Ref(y) | T::RefMut(y)) => self.same(*x, *y),
            (T::Ptr(x) | T::PtrMut(x), T::Ptr(y) | T::PtrMut(y)) => self.same(*x, *y),
            (T::Span(x) | T::SpanMut(x), T::Span(y) | T::SpanMut(y)) => self.same(*x, *y),
            (T::Array(x, n), T::Array(y, k)) => n == k && self.same(*x, *y),
            (T::Tuple(x), T::Tuple(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| self.same(*x, *y)),
            (T::Adt(d, x), T::Adt(e, y)) => d == e && self.same_args(x, y),
            (T::Closure(c, x), T::Closure(d, y)) => c == d && self.same_args(x, y),
            (T::Dyn(x), T::Dyn(y)) => x.def == y.def && self.same_args(&x.args[1..], &y.args[1..]),
            (T::Fn(x), T::Fn(y)) | (T::Callable(x), T::Callable(y)) => self.same_fn(x, y),
            _ => false,
        }
    }
    fn same_args(&self, x: &[Arg], y: &[Arg]) -> bool {
        x.len() == y.len()
            && x.iter().zip(y).all(|(x, y)| match (x, y) {
                (Arg::Ty(x), Arg::Ty(y)) => self.same(*x, *y),
                (Arg::Const(x), Arg::Const(y)) => x == y,
                (Arg::Effects(_), Arg::Effects(_)) => true,
                _ => false,
            })
    }
    fn same_fn(&self, x: &FnTy, y: &FnTy) -> bool {
        let fails = match (x.fails, y.fails) {
            (None, None) => true,
            (Some(x), Some(y)) => self.same(x, y),
            _ => false,
        };
        fails && x.c == y.c && x.params.len() == y.params.len() && self.same(x.ret, y.ret) && x.params.iter().zip(&y.params).all(|(x, y)| self.same(*x, *y))
    }
    fn fits(&self, what: &str, given: Ty, wanted: Ty) -> Checked {
        if self.same(given, wanted) { Ok(()) } else { Err(format!("{what} is a `{}`, and a `{}` is needed", self.show(given), self.show(wanted))) }
    }
    fn need(&self, holds: bool, what: impl FnOnce() -> String) -> Checked {
        if holds { Ok(()) } else { Err(what()) }
    }

    // ---- MIR-1 ----

    fn names(&mut self) {
        let m = self.m;
        let (locals, blocks) = (m.locals.len(), m.blocks.len());
        if blocks == 0 || m.params >= locals {
            return self.report("MIR-1", "a function has a first block and a local for its result and each parameter");
        }
        if m.error.is_some_and(|e| e as usize >= locals) || m.counters.iter().any(|c| *c as usize >= locals) {
            self.report("MIR-1", "the local for the error, or a counter, does not exist");
        }
        for (b, block) in m.blocks.iter().enumerate() {
            let mut wrong: Vec<(usize, Local)> = Vec::new();
            for (i, s) in block.stmts.iter().enumerate() {
                each_local_of(&s.kind, &mut |l| if l as usize >= locals { wrong.push((i, l)) });
            }
            let end = block.stmts.len();
            each_local_of_end(&block.term, &mut |l| if l as usize >= locals { wrong.push((end, l)) });
            for (i, l) in wrong {
                self.at = (b as Bb, i);
                self.report("MIR-1", format!("there is no local {l}"));
            }
            self.at = (b as Bb, end);
            for to in block.term.successors() {
                if to as usize >= blocks {
                    self.report("MIR-1", format!("there is no block {to}"));
                }
            }
        }
    }

    // ---- MIR-2 ----

    /// The type that a step arrives at.
    fn step(&self, ty: Ty, variant: Option<u32>, p: &Proj) -> Result<Ty, String> {
        let k = self.kind(ty);
        let types = &self.layouts.cx.types;
        let wrong = |what: &str| Err(format!("a `{}` {what}", self.show(ty)));
        if variant.is_some() && !matches!(p, Proj::Field(_)) {
            return Err("after a variant comes one of its fields".into());
        }
        Ok(types.plain(match p {
            Proj::Deref => match &*k {
                TyKind::Ref(e) | TyKind::RefMut(e) | TyKind::Ptr(e) | TyKind::PtrMut(e) => *e,
                TyKind::Adt(d, args) if self.layouts.cx.is_lang(*d, "Box") => args[0].ty().ok_or("a box without a type")?,
                _ => return wrong("leads nowhere"),
            },
            Proj::Variant(v) => match &*k {
                TyKind::Adt(d, _) if self.layouts.cx.def(*d).kind == DefKind::Enum && (*v as usize) < self.layouts.cx.variants(*d).len() => ty,
                _ => return wrong(&format!("has no variant {v}")),
            },
            Proj::Field(i) => {
                let fields = self.fields(ty, variant)?;
                *fields.get(*i as usize).ok_or_else(|| format!("a `{}` has no field {i}", self.show(ty)))?
            }
            Proj::Index(l) => {
                self.fits("an index", self.m.locals[*l as usize].ty, types.usize())?;
                match &*k {
                    TyKind::Array(e, _) | TyKind::Span(e) | TyKind::SpanMut(e) => *e,
                    TyKind::Str => types.int(Int::U(8)),
                    _ => return wrong("has no elements"),
                }
            }
        }))
    }
    /// The types of the parts of a value, or of one of its variants.
    fn fields(&self, ty: Ty, variant: Option<u32>) -> Result<Vec<Ty>, String> {
        let cx = self.layouts.cx;
        Ok(match &*self.kind(ty) {
            TyKind::Adt(d, args) => {
                let is_enum = cx.def(*d).kind == DefKind::Enum;
                if is_enum != variant.is_some() {
                    return Err(format!("a part of a `{}` needs {} variant", self.show(ty), if is_enum { "a" } else { "no" }));
                }
                self.layouts.field_types(*d, variant.unwrap_or(0), args)
            }
            _ => self.layouts.part_types(ty, 0).ok_or_else(|| format!("a `{}` has no parts", self.show(ty)))?,
        })
    }
    fn place(&self, p: &Place) -> Checked {
        let mut ty = self.m.locals[p.local as usize].ty;
        let mut variant = None;
        for (step, to) in &p.steps {
            let got = self.step(ty, variant, step)?;
            variant = if let Proj::Variant(v) = step { Some(*v) } else { None };
            if !self.same(got, *to) {
                return Err(format!("a step arrives at `{}`, and says `{}`", self.show(got), self.show(*to)));
            }
            ty = *to;
        }
        Ok(())
    }
    fn operand(&self, o: &Operand) -> Checked {
        match o {
            Operand::Copy(p) | Operand::Move(p) => self.place(p),
            Operand::Const(c, t) => {
                let k = self.kind(*t);
                let fine = match c {
                    Constant::Int(v) => match int_of(&k) {
                        Some(i) => matches!(&*k, TyKind::Ptr(_) | TyKind::PtrMut(_)) || fits_in(*v, i),
                        None => false,
                    },
                    Constant::Float(_) => matches!(&*k, TyKind::Float(_)),
                    Constant::Str(_) => matches!(&*k, TyKind::Str),
                    Constant::Bytes(_) => matches!(&*k, TyKind::Span(e) if self.int(*e) == Some(Int::U(8))),
                    Constant::Fn(_) => matches!(&*k, TyKind::Fn(_)),
                    Constant::Static(_) => matches!(&*k, TyKind::Ref(_) | TyKind::RefMut(_) | TyKind::Ptr(_) | TyKind::PtrMut(_)),
                    Constant::Variant(v) => self.layouts.is_choice(self.layouts.cx.types.plain(*t)) && matches!(&*k, TyKind::Adt(d, _) if (*v as usize) < self.layouts.cx.variants(*d).len()),
                    Constant::Unknown => false,
                };
                self.need(fine, || format!("a constant is no `{}`", self.show(*t)))
            }
        }
    }

    // ---- MIR-3 and MIR-4 ----

    fn types(&mut self) {
        let m = self.m;
        for (b, block) in m.blocks.iter().enumerate() {
            for (i, s) in block.stmts.iter().enumerate() {
                self.at = (b as Bb, i);
                let mut places = Ok(());
                each_place_of(&s.kind, &mut |p| if places.is_ok() { places = self.place(p) });
                let fine = places.is_ok();
                self.note("MIR-2", places);
                if fine {
                    self.note("MIR-3", self.stmt(&s.kind));
                }
            }
            self.at = (b as Bb, block.stmts.len());
            let mut places = Ok(());
            each_place_of_end(&block.term, &mut |p| if places.is_ok() { places = self.place(p) });
            let fine = places.is_ok();
            self.note("MIR-2", places);
            if fine {
                self.note("MIR-4", self.end(&block.term));
            }
        }
    }

    fn stmt(&self, s: &StmtKind) -> Checked {
        match s {
            StmtKind::Assign(to, r) => {
                for o in Mir::reads(r) {
                    self.operand(o)?;
                }
                self.rvalue(r, to.ty(self.m))
            }
            StmtKind::Overflowing { op, a, b, value, overflow } => {
                self.operand(a)?;
                self.operand(b)?;
                let t = self.operand_ty(a);
                self.need(matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) && matches!(&*self.kind(t), TyKind::Int(_)), || "only sums, differences and products of integers overflow".into())?;
                self.fits("the second operand", self.operand_ty(b), t)?;
                self.fits("the place of the result", value.ty(self.m), t)?;
                self.need(self.is_bool(overflow.ty(self.m)), || "whether it overflows is a `bool`".into())
            }
            StmtKind::Assert(o, t) => {
                self.operand(o)?;
                self.need(self.is_bool(self.operand_ty(o)), || "a condition is a `bool`".into())?;
                self.need(!matches!(t, Trap::Message(_)), || "a message belongs to a trap at the end of a block".into())
            }
            StmtKind::CopyMemory { to, from, count, ty } => {
                for o in [to, from, count] {
                    self.operand(o)?;
                }
                for o in [to, from] {
                    let t = self.behind(self.operand_ty(o))?;
                    self.fits("what is copied", t, *ty)?;
                }
                self.need(self.is_size(self.operand_ty(count)), || "a count is a `usize`".into())
            }
            StmtKind::FillMemory { to, byte, count, ty } => {
                for o in [to, byte, count] {
                    self.operand(o)?;
                }
                let t = self.behind(self.operand_ty(to))?;
                self.fits("what is filled", t, *ty)?;
                self.need(self.int(self.operand_ty(byte)) == Some(Int::U(8)), || "a byte is a `u8`".into())?;
                self.need(self.is_size(self.operand_ty(count)), || "a count is a `usize`".into())
            }
            StmtKind::AtomicStore(p, v, order) => {
                self.operand(p)?;
                self.operand(v)?;
                self.order(order, &[RELAXED, RELEASE, SEQ_CST])?;
                let t = self.atomic(p)?;
                self.fits("what is stored", self.operand_ty(v), t)
            }
            StmtKind::VolatileStore(p, v) => {
                self.operand(p)?;
                self.operand(v)?;
                let t = self.volatile(p)?;
                self.fits("what is stored", self.operand_ty(v), t)
            }
            StmtKind::Asm(a) => {
                for o in &a.operands {
                    if o.register == Register::Symbol {
                        let name = matches!(o.input, Some(Operand::Const(Constant::Fn(_) | Constant::Static(_), _)));
                        self.need(name && o.output.is_none(), || "assembly takes only the names of functions and statics".into())?;
                        continue;
                    }
                    let ty = match (&o.input, o.output) {
                        (Some(v), out) => {
                            self.operand(v)?;
                            let t = self.operand_ty(v);
                            if let Some(l) = out {
                                self.fits("what an operand gives", self.m.locals[l as usize].ty, t)?;
                            }
                            t
                        }
                        (None, Some(l)) => self.m.locals[l as usize].ty,
                        (None, None) => continue,
                    };
                    let l = self.layouts.of(ty).map_err(|_| "the size of an operand is not known".to_string())?;
                    self.need(l.size <= 8 && l.shape == Shape::Scalar, || format!("a `{}` is no operand of assembly", self.show(ty)))?;
                }
                Ok(())
            }
            StmtKind::Fence(order, _) => self.order(order, &[ACQUIRE, RELEASE, ACQ_REL, SEQ_CST]),
            StmtKind::End(_) | StmtKind::SpinHint | StmtKind::Open(..) | StmtKind::Watch(..) => Ok(()),
        }
    }

    /// Whether a pointer to a value of one type can be one to another: an array begins with its first
    /// element.
    fn leads(&self, given: Ty, wanted: Ty) -> Checked {
        let first = if let TyKind::Array(e, _) = &*self.kind(given) { *e } else { given };
        self.need(self.same(given, wanted) || self.same(first, wanted), || format!("the pointer leads to a `{}`, and a `{}` is needed", self.show(given), self.show(wanted)))
    }
    /// What a pointer or a borrow leads to.
    fn behind(&self, t: Ty) -> Result<Ty, String> {
        match &*self.kind(t) {
            TyKind::Ref(e) | TyKind::RefMut(e) | TyKind::Ptr(e) | TyKind::PtrMut(e) => Ok(*e),
            _ => Err(format!("a `{}` is no pointer", self.show(t))),
        }
    }
    /// The order of an atomic operation, which allows only some (CON-16).
    fn order(&self, o: &Operand, allowed: &[u32]) -> Checked {
        self.operand(o)?;
        let is = matches!(&*self.kind(self.operand_ty(o)), TyKind::Adt(d, _) if self.layouts.cx.is_lang(*d, "AtomicOrdering"));
        self.need(is, || "the order of an atomic operation is an `Ordering`".into())?;
        self.need(!matches!(o, Operand::Const(Constant::Variant(v), _) if !allowed.contains(v)), || "the operation cannot have this order".into())
    }
    /// What is behind a pointer that a volatile access uses (HW-1).
    fn volatile(&self, p: &Operand) -> Result<Ty, String> {
        let t = self.behind(self.operand_ty(p))?;
        let l = self.layouts.of(t).map_err(|_| "the size of a volatile value is not known".to_string())?;
        self.need(l.size <= 8 && matches!(l.shape, Shape::Scalar | Shape::Bits(_)), || format!("a `{}` cannot be read or written at once", self.show(t)))?;
        Ok(t)
    }
    /// What is behind a pointer that an atomic operation uses.
    fn atomic(&self, p: &Operand) -> Result<Ty, String> {
        let t = self.behind(self.operand_ty(p))?;
        let l = self.layouts.of(t).map_err(|_| "the size of an atomic value is not known".to_string())?;
        self.need(l.size == 0 || l.shape == Shape::Scalar, || format!("a `{}` cannot be read or written at once", self.show(t)))?;
        Ok(t)
    }
    fn number(&self, t: Ty) -> bool {
        matches!(&*self.kind(t), TyKind::Int(_) | TyKind::Float(_))
    }

    fn rvalue(&self, r: &Rvalue, to: Ty) -> Checked {
        use TyKind as T;
        let k = self.kind(to);
        let ty = |o: &Operand| self.operand_ty(o);
        match r {
            Rvalue::Use(o) => self.fits("the value", ty(o), to),
            Rvalue::Reborrow(p) => self.fits("the borrow", p.ty(self.m), to),
            Rvalue::Ref(exclusive, p) => match &*k {
                T::RefMut(e) => self.fits("what is borrowed", p.ty(self.m), *e),
                T::Ref(e) if !exclusive => self.fits("what is borrowed", p.ty(self.m), *e),
                _ => Err(format!("a borrow is no `{}`", self.show(to))),
            },
            Rvalue::Address(p) => match &*k {
                T::Ptr(e) | T::PtrMut(e) => self.leads(p.ty(self.m), *e),
                _ => Err(format!("an address is no `{}`", self.show(to))),
            },
            Rvalue::Variant(p) => {
                let is_enum = matches!(&*self.kind(p.ty(self.m)), T::Adt(d, _) if self.layouts.cx.def(*d).kind == DefKind::Enum);
                self.need(is_enum && matches!(&*k, T::Int(Int::U(32))), || "the variant of an enum is a `u32`".into())
            }
            Rvalue::Binary(op, a, b) | Rvalue::Checked(op, a, b) => {
                let (x, y) = (ty(a), ty(b));
                self.fits("the second operand", y, x)?;
                let comparison = matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge);
                let logic = matches!(op, BinOp::And | BinOp::Or | BinOp::Xor);
                let fine = match &*self.kind(x) {
                    T::Int(_) => true,
                    T::Float(_) => !matches!(op, BinOp::And | BinOp::Or | BinOp::Xor | BinOp::Shl | BinOp::Shr),
                    T::Bool => comparison || logic,
                    T::Char | T::Ptr(_) | T::PtrMut(_) | T::Ref(_) | T::RefMut(_) | T::Fn(_) => comparison,
                    _ => false,
                };
                self.need(fine, || format!("{op:?} does not work on `{}`", self.show(x)))?;
                if comparison { self.need(self.is_bool(to), || "a comparison gives a `bool`".into()) } else { self.fits("the result", x, to) }
            }
            Rvalue::Neg(a) => {
                self.need(self.number(ty(a)), || "only numbers are negated".into())?;
                self.fits("the result", ty(a), to)
            }
            Rvalue::CheckedNeg(a) => {
                self.need(matches!(&*self.kind(ty(a)), T::Int(i) if i.signed()), || "only signed integers can be negated with a check".into())?;
                self.fits("the result", ty(a), to)
            }
            Rvalue::Not(a) => {
                self.need(matches!(&*self.kind(ty(a)), T::Int(_) | T::Bool), || "only the bits of integers and `bool`s are inverted".into())?;
                self.fits("the result", ty(a), to)
            }
            Rvalue::Convert(how, a) => {
                let from = ty(a);
                let float = |t: Ty| matches!(&*self.kind(t), T::Float(_));
                let int = |t: Ty| self.int(t).is_some();
                let size = |t: Ty| self.layouts.of(t).map(|l| l.size).unwrap_or(u64::MAX);
                let fine = match how {
                    Convert::Int => int(from) && int(to),
                    Convert::IntToFloat => int(from) && float(to),
                    Convert::FloatToInt => float(from) && int(to),
                    Convert::Float => float(from) && float(to),
                    // A pointer to a trait object can become a thin one.
                    Convert::Bits => size(from) == size(to) || self.behind(from).is_ok() && self.behind(to).is_ok() && size(from) > size(to),
                };
                self.need(fine, || format!("{how:?} does not lead from `{}` to `{}`", self.show(from), self.show(to)))
            }
            Rvalue::Math(_, a) => {
                self.need(self.number(ty(a)), || "mathematics works on numbers".into())?;
                self.need(self.number(to), || "mathematics gives a number".into())
            }
            Rvalue::New(variant, parts) => {
                let is_enum = matches!(&*k, T::Adt(d, _) if self.layouts.cx.def(*d).kind == DefKind::Enum);
                let is_union = matches!(&*k, T::Adt(d, _) if self.layouts.cx.def(*d).kind == DefKind::Union);
                let fields = self.fields(to, is_enum.then_some(*variant))?;
                let mut seen = HashSet::default();
                for (i, o) in parts {
                    let f = fields.get(*i as usize).ok_or_else(|| format!("a `{}` has no part {i}", self.show(to)))?;
                    self.fits(&format!("part {i}"), ty(o), *f)?;
                    self.need(seen.insert(i), || format!("part {i} is given twice"))?;
                }
                // The bits of a layout that have no name are zero, and are not given.
                let bits = matches!(self.layouts.of(to).map(|l| matches!(l.shape, Shape::Bits(_))), Ok(true));
                self.need(bits || seen.len() == if is_union { 1 } else { fields.len() }, || format!("a `{}` has {} parts, and {} are given", self.show(to), fields.len(), seen.len()))
            }
            Rvalue::Array(parts) => {
                let T::Array(e, Const::Value(n)) = &*k else { return Err(format!("elements make no `{}`", self.show(to))) };
                self.need(*n == parts.len() as u64, || format!("the array has {n} elements, and {} are given", parts.len()))?;
                parts.iter().try_for_each(|p| self.fits("an element", ty(p), *e))
            }
            Rvalue::Repeat(o, n) => match &*k {
                T::Array(e, Const::Value(x)) if x == n => self.fits("the element", ty(o), *e),
                _ => Err(format!("{n} equal elements make no `{}`", self.show(to))),
            },
            Rvalue::Constants(i, n) => match (&*k, i) {
                (T::Array(e, Const::Value(x)), Instance::Value(d, args)) if x == n => {
                    let cx = self.layouts.cx;
                    self.fits("the constant", cx.types.subst(cx.const_type(*d), args), *e)
                }
                _ => Err(format!("{n} constants make no `{}`", self.show(to))),
            },
            Rvalue::View(p, n) => {
                let e = self.element(to)?;
                self.need(self.is_size(ty(n)), || "a length is a `usize`".into())?;
                self.leads(self.behind(ty(p))?, e)
            }
            Rvalue::ViewPtr(v) => {
                // The address alone, of a view or of a trait object.
                let e = match self.behind(ty(v)) {
                    Ok(object) if matches!(&*self.kind(object), T::Dyn(_)) => return self.behind(to).map(|_| ()),
                    _ => self.element(ty(v))?,
                };
                self.fits("what the pointer leads to", self.behind(to)?, e)
            }
            Rvalue::ViewLen(v) => {
                self.element(ty(v))?;
                self.need(self.is_size(to), || "a length is a `usize`".into())
            }
            Rvalue::Dyn(p, r) => {
                let object = self.behind(to)?;
                self.need(matches!(&*self.kind(object), T::Dyn(_)), || format!("a `{}` is no trait object", self.show(to)))?;
                self.fits("the value of the object", self.behind(ty(p))?, r.self_ty())
            }
            Rvalue::Callable(p, what) => {
                self.need(matches!(&*k, T::Callable(_)), || format!("a `{}` is no borrowed function", self.show(to)))?;
                self.fits("what can be called", self.behind(ty(p))?, *what)
            }
            Rvalue::SizeOf(p) | Rvalue::AlignOf(p) => {
                self.behind(ty(p))?;
                self.need(self.is_size(to), || "a size is a `usize`".into())
            }
            Rvalue::Offset(p, n) => {
                self.behind(ty(p))?;
                self.need(matches!(&*self.kind(ty(n)), T::Int(Int::Usize | Int::Isize)), || "an offset is a `usize` or an `isize`".into())?;
                self.fits("the pointer", ty(p), to)
            }
            Rvalue::AtomicLoad(p, order) => {
                self.order(order, &[RELAXED, ACQUIRE, SEQ_CST])?;
                self.fits("what is loaded", self.atomic(p)?, to)
            }
            Rvalue::VolatileLoad(p) => self.fits("what is loaded", self.volatile(p)?, to),
            Rvalue::HasFeature(_) => self.need(matches!(&*k, T::Bool), || "whether something is there is a `bool`".into()),
            Rvalue::Atomic(_, p, v, order) => {
                self.order(order, ALL_ORDERS)?;
                let t = self.atomic(p)?;
                self.fits("the operand", ty(v), t)?;
                self.fits("the value before", t, to)
            }
            Rvalue::AtomicExchangeIf(list) => {
                let [p, a, b, success, failure] = &**list;
                self.order(success, ALL_ORDERS)?;
                self.order(failure, &[RELAXED, ACQUIRE, SEQ_CST])?;
                let t = self.atomic(p)?;
                self.fits("the expected value", ty(a), t)?;
                self.fits("the new value", ty(b), t)?;
                self.fits("the value before", t, to)
            }
        }
    }
    /// What a view is a view of.
    fn element(&self, t: Ty) -> Result<Ty, String> {
        match &*self.kind(t) {
            TyKind::Span(e) | TyKind::SpanMut(e) => Ok(*e),
            TyKind::Str => Ok(self.layouts.cx.types.int(Int::U(8))),
            _ => Err(format!("a `{}` is no view", self.show(t))),
        }
    }

    fn end(&self, t: &Term) -> Checked {
        match t {
            Term::Goto(_) | Term::Unreachable | Term::Return => Ok(()),
            Term::Fail => self.need(self.m.error.is_some(), || "a function without errors fails".into()),
            Term::Switch(o, cases, _) => {
                self.operand(o)?;
                let t = self.operand_ty(o);
                let i = self.int(t).ok_or_else(|| format!("a `{}` is no number to choose by", self.show(t)))?;
                let mut seen = HashSet::default();
                for (v, _) in cases {
                    self.need(seen.insert(*v), || format!("the case {} occurs twice", *v as i128))?;
                    self.need(fits_in(*v, i), || format!("no `{}` is {}", self.show(t), *v as i128))?;
                }
                Ok(())
            }
            Term::Drop(p, _) => {
                let t = p.ty(self.m);
                self.need(self.layouts.of(t).is_ok() || matches!(&*self.kind(t), TyKind::Dyn(_)), || format!("a `{}` cannot be destroyed", self.show(t)))
            }
            Term::Trap(Trap::Message(o)) => {
                self.operand(o)?;
                self.need(matches!(&*self.kind(self.operand_ty(o)), TyKind::Str), || "a message is a `str`".into())
            }
            Term::Trap(_) => Ok(()),
            Term::Call(c) => {
                c.args.iter().try_for_each(|a| self.operand(a))?;
                self.need(c.next.is_some() || c.fail.is_some() || *self.kind(c.dest.ty(self.m)) == TyKind::Never || !matches!(&c.callee, Callee::Direct(Instance::Drop(_))), || "a destructor returns".into())?;
                let (sig, skip) = match &c.callee {
                    Callee::Pointer(p, s) => {
                        self.operand(p)?;
                        self.need(matches!(&*self.kind(self.operand_ty(p)), TyKind::Fn(_)), || "a function pointer was expected".into())?;
                        (s, 0)
                    }
                    Callee::Callable(p, s) => {
                        self.operand(p)?;
                        self.need(matches!(&*self.kind(self.operand_ty(p)), TyKind::Callable(_)), || "a borrowed function was expected".into())?;
                        (s, 0)
                    }
                    Callee::Virtual(slot, s) => {
                        let first = c.args.first().ok_or("a method of a trait object without the object")?;
                        let object = self.behind(self.operand_ty(first))?;
                        let object = self.layouts.cx.types.plain(object);
                        self.need(matches!(&*self.kind(object), TyKind::Dyn(_)) && crate::slot(self.layouts, object, *slot).is_some(), || format!("a `{}` has no method {slot}", self.show(object)))?;
                        (s, 1)
                    }
                    Callee::Abstract(..) => return Err("it is not known what is called".into()),
                    Callee::Direct(_) | Callee::Foreign(_) => return Ok(()),
                };
                self.need(c.args.len() == sig.params.len(), || format!("{} arguments are given for {} parameters", c.args.len(), sig.params.len()))?;
                for (a, p) in c.args.iter().zip(&sig.params).skip(skip) {
                    self.fits("an argument", self.operand_ty(a), *p)?;
                }
                match (&c.fail, sig.fails) {
                    (Some((p, _)), Some(e)) => self.fits("the place of the error", p.ty(self.m), e)?,
                    (None, None) => {}
                    _ => return Err("whether the call can fail is not what its type says".into()),
                }
                if c.next.is_some() { self.fits("the result", sig.ret, c.dest.ty(self.m)) } else { Ok(()) }
            }
        }
    }

    // ---- MIR-5 to MIR-7 ----

    fn values(&mut self, stage: Stage) {
        let m = self.m;
        let mut paths = Paths::new(self.layouts, true);
        paths.kept = (1..=m.params as Local).collect();
        for l in 0..m.locals.len() as Local {
            paths.add(m, &Place::of(l));
        }
        for b in &m.blocks {
            for s in &b.stmts {
                s.kind.operands().into_iter().for_each(|o| if let Operand::Move(p) = o { paths.add(m, p) });
            }
            if let Term::Drop(p, _) = &b.term {
                paths.add(m, p);
            }
            each_operand_of_end(&b.term, &mut |o| if let Operand::Move(p) = o { paths.add(m, p) });
        }
        let at = solve(m, &paths);
        for (b, start) in at.into_iter().enumerate() {
            // Nothing leads to it.
            let Some(mut state) = start else { continue };
            let block = &m.blocks[b];
            for (i, s) in block.stmts.iter().enumerate() {
                self.at = (b as Bb, i);
                if stage == Stage::Ready && matches!(s.kind, StmtKind::Open(..) | StmtKind::Watch(..)) {
                    self.report("MIR-7", "this is only for the checks");
                }
                if let StmtKind::Assign(_, Rvalue::Repeat(Operand::Move(p), n)) = &s.kind
                    && *n != 1 && self.layouts.needs_drop(p.ty(m)) {
                        self.report("MIR-6", format!("{} has to be destroyed once, and an array takes it {n} times", crate::text::place(p)));
                    }
                if stage == Stage::Ready
                    && let StmtKind::End(l) = s.kind {
                        self.kept_alive(&paths, &state, l);
                    }
                let mut now = state.clone();
                s.kind.operands().into_iter().for_each(|o| self.reads(&paths, &mut now, o));
                each_place_read(&s.kind, &mut |p| self.holds(&paths, &now, p));
                paths.of_stmt(m, &s.kind, &mut |i, full| state.set(&paths, i, full));
            }
            self.at = (b as Bb, block.stmts.len());
            each_operand_of_end(&block.term, &mut |o| self.reads(&paths, &mut state, o));
            match &block.term {
                Term::Drop(p, _) if stage == Stage::Ready => {
                    if let Some(i) = paths.find(p)
                        && !state.full[i] {
                            self.report("MIR-6", format!("{} is destroyed, and holds nothing", crate::text::place(p)));
                        }
                }
                Term::Return => self.holds(&paths, &state, &Place::of(0)),
                Term::Fail => {
                    if let Some(e) = m.error {
                        self.holds(&paths, &state, &Place::of(e));
                    }
                }
                _ => {}
            }
        }
    }
    /// An operand is read; what it moves is not there for the next one.
    fn reads(&mut self, paths: &Paths, state: &mut State, o: &Operand) {
        let (Operand::Copy(p) | Operand::Move(p)) = o else { return };
        self.holds(paths, state, p);
        if let (Operand::Move(_), Some(i)) = (o, paths.find(p)) {
            state.set(paths, i, false);
        }
    }
    fn holds(&mut self, paths: &Paths, state: &State, p: &Place) {
        // Parts of the place that have a path of their own, or else the nearest whole.
        let mut own = p.clone();
        while paths.find(&own).is_none() && own.steps.pop().is_some() {}
        let empty_type = self.layouts.of(p.ty(self.m)).is_ok_and(|l| l.size == 0);
        if let Some(i) = paths.find(&own)
            && !state.full[i] && !empty_type {
                self.report("MIR-5", format!("{} is read, and holds nothing on any way that leads here", crate::text::place(p)));
            }
    }
    /// A local ends that still holds something to destroy.
    fn kept_alive(&mut self, paths: &Paths, state: &State, l: Local) {
        let Some(i) = paths.find(&Place::of(l)) else { return };
        let ty = self.m.locals[l as usize].ty;
        let whole = paths.below(i).iter().all(|k| state.full[*k] && !state.empty[*k]);
        if whole && self.layouts.needs_drop(ty) {
            self.report("MIR-6", format!("_{l} ends and still holds a `{}`, which nothing has destroyed", self.show(ty)));
        }
    }
}

/// Whether a number, extended to 128 bits as its type extends, is one of the type.
fn fits_in(v: u128, i: Int) -> bool {
    if i.signed() { (i.min()..=i.max() as i128).contains(&(v as i128)) } else { v <= i.max() }
}

// ---- walking ----

fn each_operand_of_end<'m>(t: &'m Term, f: &mut dyn FnMut(&'m Operand)) {
    match t {
        Term::Switch(o, ..) | Term::Trap(Trap::Message(o)) => f(o),
        Term::Call(c) => {
            if let Callee::Pointer(o, _) | Callee::Callable(o, _) = &c.callee {
                f(o);
            }
            c.args.iter().for_each(f);
        }
        _ => {}
    }
}
/// The places that a statement looks at without an operand: a borrow or an address needs no value, but
/// the variant of a place does.
fn each_place_read<'m>(s: &'m StmtKind, f: &mut dyn FnMut(&'m Place)) {
    if let StmtKind::Assign(_, Rvalue::Variant(p) | Rvalue::Reborrow(p)) = s {
        f(p);
    }
}
fn each_place_of<'m>(s: &'m StmtKind, f: &mut dyn FnMut(&'m Place)) {
    s.operands().into_iter().for_each(|o| if let Operand::Copy(p) | Operand::Move(p) = o { f(p) });
    match s {
        StmtKind::Assign(to, r) => {
            f(to);
            if let Rvalue::Ref(_, p) | Rvalue::Reborrow(p) | Rvalue::Address(p) | Rvalue::Variant(p) = r {
                f(p);
            }
        }
        StmtKind::Overflowing { value, overflow, .. } => [value, overflow].into_iter().for_each(f),
        StmtKind::Open(p, _) | StmtKind::Watch(_, p) => f(p),
        _ => {}
    }
}
fn each_place_of_end<'m>(t: &'m Term, f: &mut dyn FnMut(&'m Place)) {
    each_operand_of_end(t, &mut |o| if let Operand::Copy(p) | Operand::Move(p) = o { f(p) });
    match t {
        Term::Drop(p, _) => f(p),
        Term::Call(c) => {
            f(&c.dest);
            if let Some((p, _)) = &c.fail {
                f(p);
            }
        }
        _ => {}
    }
}
pub(crate) fn locals_of(p: &Place, f: &mut dyn FnMut(Local)) {
    f(p.local);
    p.steps.iter().for_each(|s| if let Proj::Index(l) = s.0 { f(l) });
}
pub(crate) fn each_local_of(s: &StmtKind, f: &mut dyn FnMut(Local)) {
    each_place_of(s, &mut |p| locals_of(p, f));
    if let StmtKind::End(l) | StmtKind::Watch(l, _) = s {
        f(*l);
    }
}
pub(crate) fn each_local_of_end(t: &Term, f: &mut dyn FnMut(Local)) {
    each_place_of_end(t, &mut |p| locals_of(p, f));
}
