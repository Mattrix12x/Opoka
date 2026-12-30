//! Where a type can borrow (MEM-17).
//!
//! A value has a dependence for each *spot* of its type: for each `&` and each view in it, for each
//! `ref` struct, and for each type that is not known here. `&Vec[str]` has two, the list and the texts,
//! so that a text that is copied out of the list says nothing about the list.
//!
//! What a declaration says about types with parameters has to be read where the arguments are known.
//! [`Frame`] and [`Supply`] do that for the fields of a struct, for associated types and for signatures.

use crate::set::{all, fit, join, Set, Value};
use crate::Checker;
use opoka_types::cx::{param_arg, DefKind, Generics, Pred, Proof};
use opoka_types::ty::{Arg, DefId, FnTy, TraitRef, Ty, TyKind};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    /// `&T`, a view that changes nothing, `str`, or a borrowed callable.
    Shared,
    /// `&mut T` or `SpanMut[T]`.
    Exclusive,
    /// A `ref` struct or enum, for all that its own fields borrow, or what a trait object hides.
    Own,
    /// A type parameter, or an associated type of one.
    Open,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Spot {
    pub kind: Kind,
    /// The borrow, the `ref` type, or the type that is not known.
    pub ty: Ty,
    /// Behind a shared borrow, so that nothing is stored through it.
    pub fixed: bool,
    /// Behind an exclusive borrow, so that something else can take its place.
    pub behind: bool,
    /// One more than the position of the borrow, or of the type that lends, which leads to this spot; 0 if there is none.
    pub up: usize,
}

impl Spot {
    fn same(&self, other: &Spot) -> bool {
        self.kind == other.kind && self.ty == other.ty
    }
}

impl<'a> Checker<'_, '_, 'a> {
    /// The spots of a type of the function that is checked.
    pub fn spots(&self, t: Ty) -> Rc<Vec<Spot>> {
        if let Some(s) = self.spots.borrow().get(&t) {
            return s.clone();
        }
        let out = Rc::new(self.spots_in(t, &self.known.generics));
        self.spots.borrow_mut().insert(t, out.clone());
        out
    }
    pub fn count(&self, t: Ty) -> usize {
        self.spots(t).len()
    }
    pub fn spots_in(&self, t: Ty, g: &Generics) -> Vec<Spot> {
        let mut out = Vec::new();
        self.collect(t, g, (false, false, 0), &mut out);
        out
    }
    /// `at` says about what is around the type what [`Spot`] says about a spot.
    fn collect(&self, t: Ty, g: &Generics, at: (bool, bool, usize), out: &mut Vec<Spot>) {
        let cx = self.cx;
        let kind = cx.types.kind(t);
        let (fixed, behind, up) = at;
        let mut spot = |kind| out.push(Spot { kind, ty: t, fixed, behind, up });
        match &*kind {
            TyKind::Ref(e) | TyKind::Span(e) => {
                spot(Kind::Shared);
                self.collect(*e, g, (true, behind, out.len()), out);
            }
            TyKind::RefMut(e) | TyKind::SpanMut(e) => {
                spot(Kind::Exclusive);
                self.collect(*e, g, (fixed, behind || !fixed, out.len()), out);
            }
            TyKind::Str | TyKind::Callable(_) => spot(Kind::Shared),
            // Behind a borrow. A box holds only what borrows nothing as a trait object (TYP-41).
            TyKind::Dyn(_) => spot(Kind::Own),
            TyKind::Param(i, _) if g.params.get(*i as usize).is_some_and(|p| p.reference) => spot(Kind::Open),
            TyKind::Proj(..) if cx.is_ref(t, g) => spot(Kind::Open),
            TyKind::Tuple(e) => e.iter().for_each(|t| self.collect(*t, g, at, out)),
            TyKind::Array(e, _) => self.collect(*e, g, at, out),
            TyKind::Closure(c, args) => {
                for t in cx.closures.borrow()[*c as usize].captures.clone() {
                    self.collect(cx.types.subst(t, args), g, at, out);
                }
            }
            TyKind::Adt(d, args) => {
                // What a `ref` type holds may be behind an exclusive borrow of its own.
                let lends = cx.is_ref_type(*d) && {
                    spot(Kind::Own);
                    self.lends(*d, &mut Vec::new())
                };
                let inside = if lends { (fixed, behind || !fixed, out.len()) } else { at };
                self.lent(*d, args).for_each(|(_, t)| self.collect(t, g, inside, out));
            }
            _ => {}
        }
    }
    /// The arguments of a type that may borrow, with their positions.
    fn lent<'x>(&'x self, d: DefId, args: &'x [Arg]) -> impl Iterator<Item = (usize, Ty)> + 'x {
        let g = self.cx.generics(d);
        args.iter().enumerate().filter_map(move |(i, a)| {
            let t = a.ty()?;
            (g.params[i].reference && !matches!(&*self.cx.types.kind(t), TyKind::Dyn(_))).then_some((i, t))
        })
    }

    /// The spots that lead to the one at `k`.
    pub fn around(spots: &[Spot], k: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut up = spots[k].up;
        while up > 0 {
            out.push(up - 1);
            up = spots[up - 1].up;
        }
        out
    }
    /// What can come to the part at `k` from all parts of the same value. A borrow cannot be stored in what it leads to.
    pub fn exchanged(&self, spots: &[Spot], v: &[Set], k: usize) -> Set {
        let around = Self::around(spots, k);
        let mut out = Set::default();
        v.iter().enumerate().filter(|x| !around.contains(&x.0)).for_each(|x| { out.add(x.1); });
        out
    }

    /// What a borrow leads to.
    pub fn referent(&self, t: Ty) -> Option<Ty> {
        match &*self.kind(t) {
            TyKind::Ref(e) | TyKind::RefMut(e) | TyKind::Span(e) | TyKind::SpanMut(e) => Some(*e),
            _ => None,
        }
    }

    /// Whether something can be stored through a spot whose type is known.
    pub fn leads(&self, s: &Spot) -> bool {
        !s.fixed && match s.kind {
            Kind::Exclusive => true,
            Kind::Own => !matches!(&*self.kind(s.ty), TyKind::Adt(d, _) if !self.lends(*d, &mut Vec::new())),
            Kind::Shared | Kind::Open => false,
        }
    }
    /// Whether a `ref` type may hold an exclusive borrow among what its own fields borrow.
    fn lends(&self, d: DefId, seen: &mut Vec<DefId>) -> bool {
        if let Some(&known) = self.caches.lending.borrow().get(&d) {
            return known;
        }
        if seen.contains(&d) {
            return false;
        }
        seen.push(d);
        let variants = self.cx.variants(d);
        let out = variants.iter().flat_map(|v| &v.fields).any(|f| self.exclusive_inside(f.ty, seen));
        seen.pop();
        if seen.is_empty() {
            self.caches.lending.borrow_mut().insert(d, out);
        }
        out
    }
    fn exclusive_inside(&self, t: Ty, seen: &mut Vec<DefId>) -> bool {
        match &*self.cx.types.kind(t) {
            // Nothing can be stored in what holds no borrows.
            TyKind::RefMut(e) | TyKind::SpanMut(e) => self.receives(*e),
            TyKind::Dyn(r) => self.takes(r),
            TyKind::Tuple(e) => e.iter().any(|t| self.exclusive_inside(*t, seen)),
            TyKind::Array(e, _) => self.exclusive_inside(*e, seen),
            TyKind::Adt(d, args) => self.cx.is_ref_type(*d) && self.lends(*d, seen) || self.lent(*d, args).any(|(_, t)| self.exclusive_inside(t, seen)),
            _ => false,
        }
    }

    /// Whether a value of a type has room for a borrow that somebody stores there.
    fn receives(&self, t: Ty) -> bool {
        match &*self.cx.types.kind(t) {
            TyKind::Dyn(r) => self.takes(r),
            TyKind::Param(..) | TyKind::Proj(..) | TyKind::Closure(..) | TyKind::Ref(_) | TyKind::RefMut(_) | TyKind::Span(_) | TyKind::SpanMut(_) | TyKind::Str | TyKind::Callable(_) | TyKind::Static(_) => true,
            TyKind::Tuple(e) => e.iter().any(|t| self.receives(*t)),
            TyKind::Array(e, _) => self.receives(*e),
            TyKind::Adt(d, args) => self.cx.is_ref_type(*d) || self.lent(*d, args).any(|(_, t)| self.receives(t)),
            _ => false,
        }
    }
    /// Whether a method of a trait says that it stores something in the object. Whoever has only the object can do no more
    /// with it than to call its methods.
    fn takes(&self, r: &TraitRef) -> bool {
        std::iter::once(r.clone()).chain(self.cx.supertraits(r)).any(|r| {
            self.cx.def(r.def).members.iter().filter(|m| self.cx.def(**m).kind == DefKind::Fn).any(|m| self.cx.clauses(*m).params.iter().any(|c| !c.is_empty()))
        })
    }

    /// Whether what the own fields of a `ref` type borrow can have such a part. What comes with the arguments of the type
    /// has spots of its own.
    fn hides(&self, t: Ty, part: &Spot, seen: &mut Vec<Ty>) -> bool {
        let TyKind::Adt(d, args) = &*self.kind(t) else { return true };
        if seen.contains(&t) {
            return false;
        }
        seen.push(t);
        let g = self.cx.generics(*d);
        let variants = self.cx.variants(*d);
        variants.iter().flat_map(|v| &v.fields).flat_map(|f| self.spots_in(f.ty, &g)).any(|s| {
            if s.kind == Kind::Open && matches!(&*self.cx.types.kind(s.ty), TyKind::Param(..)) {
                return false;
            }
            let here = self.cx.norm(self.cx.types.subst(s.ty, args), &self.known.env);
            // An associated type of an argument is kept with the fields.
            let inside: Vec<Spot> = if s.kind == Kind::Open { self.spots(here).to_vec() } else { vec![Spot { ty: here, ..s }] };
            inside.iter().any(|x| x.same(part) || x.kind == Kind::Own && self.hides(x.ty, part, seen))
        })
    }

    // ---- what values of open types are made of ----

    /// A declaration as it is seen from a use with these arguments.
    pub fn frame(&self, d: DefId, args: Vec<Arg>) -> Frame<'a> {
        Frame { generics: self.cx.generics(d), args, made: self.made(d) }
    }
    /// What the bounds of a declaration, and the functions among its parameters, make values of its
    /// open types of.
    pub fn made(&self, d: DefId) -> Rc<Made> {
        if let Some(m) = self.caches.made.borrow().get(&d) {
            return m.clone();
        }
        let cx = self.cx;
        let g = cx.generics(d);
        let mut edges: Vec<(From, From)> = Vec::new();
        let mut inside: Vec<Ty> = if cx.def(d).kind == DefKind::Fn { cx.sig(d).ty.params.clone() } else { Vec::new() };
        for p in cx.preds(d).iter() {
            match p {
                Pred::Call(_, _, sig) => {
                    self.made_by_call(sig, &g, &mut edges);
                    inside.extend(sig.params.iter().chain([&sig.ret]));
                }
                Pred::Trait(r) => {
                    self.made_by_trait(r, &g, &mut edges);
                    inside.extend(r.args.iter().filter_map(Arg::ty));
                }
                Pred::Ref(_) | Pred::Equal(..) => {}
            }
        }
        // Functions among the parameters make values too, and associated types have bounds of their own.
        let mut found: Vec<Ty> = Vec::new();
        while let Some(t) = inside.pop() {
            if !found.contains(&t) {
                found.push(t);
                match &*cx.types.kind(t) {
                    TyKind::Fn(s) | TyKind::Callable(s) => self.made_by_call(s, &g, &mut edges),
                    TyKind::Proj(r, name) => cx.assoc_bounds(r, name, t).iter().for_each(|b| self.made_by_trait(b, &g, &mut edges)),
                    _ => {}
                }
                cx.types.map(t, &mut |x| { inside.push(x); x }, &mut Clone::clone, &mut Clone::clone);
            }
        }
        // `I.Item = T` says that what a trait makes is a `T` (TYP-53).
        let preds = cx.preds(d);
        if preds.iter().any(|p| matches!(p, Pred::Equal(..))) {
            let said = |x: From| match x {
                From::Open(t) if cx.norm(t, &preds) != t => self.spots_in(cx.norm(t, &preds), &g).iter().map(From::of).collect(),
                x => vec![x],
            };
            edges = edges.into_iter().flat_map(|(a, b)| said(a).into_iter().flat_map(|a| said(b).into_iter().map(|b| (a, b)).collect::<Vec<_>>()).collect::<Vec<_>>()).collect();
            for p in preds.iter() {
                let Pred::Equal(r, _, t) = p else { continue };
                let sources: Vec<From> = r.args.iter().filter_map(Arg::ty).flat_map(|a| self.spots_in(a, &g)).map(|s| From::of(&s)).collect();
                edges.extend(self.spots_in(*t, &g).iter().flat_map(|s| sources.iter().map(|f| (From::of(s), *f))));
            }
        }
        // What takes a value of an open type as its own can reach what the value leads to.
        let mut touched: Vec<Ty> = edges.iter().filter_map(|e| if let From::Open(t) = e.0 { Some(t) } else { None }).collect();
        for r in cx.preds(d).iter().filter_map(|p| if let Pred::Trait(r) = p { Some(r) } else { None }) {
            let own = |s: &Spot| !s.fixed && matches!(&*cx.types.kind(s.ty), TyKind::Param(0, _));
            let takes = |m: &DefId| cx.def(*m).kind == DefKind::Fn && cx.sig(*m).ty.params.iter().any(|t| self.spots_in(*t, &cx.generics(*m)).iter().any(own));
            if cx.def(r.def).members.iter().any(takes) {
                touched.extend(r.args[0].ty());
            }
        }
        let mut out: Vec<(Ty, Vec<From>)> = Vec::new();
        for x in edges.iter().filter_map(|e| if let From::Open(t) = e.0 { Some(t) } else { None }) {
            if out.iter().any(|o| o.0 == x) {
                continue;
            }
            let mut from: Vec<From> = Vec::new();
            let mut work = vec![From::Open(x)];
            while let Some(y) = work.pop() {
                for (_, f) in edges.iter().filter(|e| e.0 == y) {
                    if !from.contains(f) {
                        from.push(*f);
                        work.push(*f);
                    }
                }
            }
            out.push((x, from));
        }
        let out = Rc::new(Made { from: out, touched });
        self.caches.made.borrow_mut().insert(d, out.clone());
        out
    }
    /// A value that can be called gets its arguments, and nothing says what it does with them.
    fn made_by_call(&self, sig: &FnTy, g: &Generics, edges: &mut Vec<(From, From)>) {
        let given: Vec<Spot> = sig.params.iter().flat_map(|t| self.spots_in(*t, g)).collect();
        let mut targets: Vec<From> = self.spots_in(sig.ret, g).iter().map(From::of).collect();
        // Something can be stored in what it gets, and with that in what this came from.
        let mut changed: Vec<Ty> = given.iter().filter(|s| s.kind == Kind::Open && (s.behind || !s.fixed)).map(|s| s.ty).collect();
        while let Some(t) = changed.pop() {
            if !targets.contains(&From::Open(t)) {
                targets.push(From::Open(t));
            }
            if let TyKind::Proj(r, _) = &*self.cx.types.kind(t) {
                changed.extend(r.args.iter().filter_map(Arg::ty).flat_map(|a| self.spots_in(a, g)).filter(|s| s.kind == Kind::Open).map(|s| s.ty));
            }
        }
        for x in targets {
            edges.extend(given.iter().map(|s| (x, From::of(s))));
        }
    }
    /// The methods of a trait say in their signatures what they make of what.
    fn made_by_trait(&self, r: &TraitRef, g: &Generics, edges: &mut Vec<(From, From)>) {
        let cx = self.cx;
        for &m in cx.def(r.def).members.iter().filter(|m| cx.def(**m).kind == DefKind::Fn) {
            let (sig, own, clauses) = (cx.sig(m), cx.generics(m), cx.clauses(m));
            // What a type of the trait's own signatures is here. A parameter of the method can be anything there, but
            // only what a bound says can be done with it.
            let here = |t: Ty| -> Vec<From> {
                if self.is_free(t, r) {
                    return if self.opens(t, m, &mut Vec::new()) { vec![From::Any] } else { Vec::new() };
                }
                self.spots_in(cx.types.subst(t, &r.args), g).iter().map(From::of).collect()
            };
            let mut note = |clause: &[(u32, bool)], into: &[Spot]| {
                for x in into {
                    let targets = match (&x.kind, &*cx.types.kind(x.ty)) {
                        (Kind::Open, TyKind::Param(..)) if !self.is_free(x.ty, r) => here(x.ty),
                        // An associated type follows from the type that has it.
                        (Kind::Open, _) => continue,
                        _ => vec![From::Known],
                    };
                    // Whatever is at hand can be stored through an exclusive borrow of what a value holds.
                    if self.leads(x) {
                        let lent = clause.iter().flat_map(|(i, _)| self.spots_in(sig.ty.params[*i as usize], &own));
                        edges.extend(lent.filter(|s| s.kind == Kind::Open && !s.fixed).flat_map(|s| here(s.ty)).map(|t| (t, From::Any)));
                    }
                    for (i, behind) in clause {
                        for s in self.spots_in(sig.ty.params[*i as usize], &own).iter().skip(*behind as usize) {
                            let sources = match s.kind {
                                Kind::Open if s.ty == x.ty => continue,
                                Kind::Open => here(s.ty),
                                _ => vec![From::Known],
                            };
                            edges.extend(targets.iter().flat_map(|t| sources.iter().map(move |f| (*t, *f))));
                        }
                    }
                }
            };
            if let Some(clause) = &clauses.ret {
                note(clause, &self.spots_in(sig.ty.ret, &own));
            }
            for (t, clause) in sig.ty.params.iter().zip(&clauses.params) {
                let changed: Vec<Spot> = self.spots_in(*t, &own).into_iter().filter(|s| s.behind || !s.fixed).collect();
                note(clause, &changed);
            }
        }
    }
    /// Whether a type of a trait's method speaks of parameters that the method has itself.
    fn is_free(&self, t: Ty, r: &TraitRef) -> bool {
        self.cx.types.any(t, &mut |k| matches!(k, TyKind::Param(i, _) if *i as usize >= r.args.len()))
    }
    /// Whether the bounds of a method allow it to take out of a value of one of its own types something that has
    /// another type.
    fn opens(&self, t: Ty, m: DefId, seen: &mut Vec<Ty>) -> bool {
        if seen.contains(&t) {
            return false;
        }
        seen.push(t);
        let cx = self.cx;
        let g = cx.generics(m);
        let trait_params = cx.generics(cx.def(m).parent.expect("a trait")).params.len();
        let bounds = cx.preds(m);
        let other = |s: &Spot, seen: &mut Vec<Ty>| {
            // `I.Item = T` says what comes out (TYP-53).
            let ty = cx.norm(s.ty, &bounds);
            let free = cx.types.any(ty, &mut |k| matches!(k, TyKind::Param(i, _) if *i as usize >= trait_params));
            s.kind != Kind::Open || ty != t && (!free || self.opens(ty, m, seen))
        };
        let of_trait = |r: &TraitRef, seen: &mut Vec<Ty>| {
            cx.def(r.def).members.iter().filter(|m| cx.def(**m).kind == DefKind::Fn && cx.clauses(**m).ret.is_some()).any(|&k| {
                let ret = self.spots_in(cx.sig(k).ty.ret, &cx.generics(k));
                ret.iter().any(|s| s.kind != Kind::Open || !self.is_free(s.ty, r) && self.spots_in(cx.types.subst(s.ty, &r.args), &g).iter().any(|s| other(s, seen)))
            })
        };
        let by_bound = bounds.iter().any(|p| match p {
            Pred::Call(x, _, sig) => *x == t && self.spots_in(sig.ret, &g).iter().any(|s| other(s, seen)),
            Pred::Trait(r) => r.args[0] == Arg::Ty(t) && of_trait(r, seen),
            Pred::Ref(_) | Pred::Equal(..) => false,
        });
        by_bound || matches!(&*cx.types.kind(t), TyKind::Proj(r, name) if cx.assoc_bounds(r, name, t).iter().any(|b| of_trait(b, seen)))
    }
}

/// What a value can come from, besides values of the same type.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum From {
    /// From values of an open type, which can be the same one with its parts exchanged.
    Open(Ty),
    /// From something whose type is known.
    Known,
    Any,
}

impl From {
    fn of(s: &Spot) -> From {
        if s.kind == Kind::Open { From::Open(s.ty) } else { From::Known }
    }
}

/// What the bounds of a declaration allow it to do with values of types that it does not know.
#[derive(Default, Debug)]
pub(crate) struct Made {
    /// What the values can be made of. A type that is not here has only the values that the declaration was
    /// given.
    from: Vec<(Ty, Vec<From>)>,
    /// The types with a method that can change what a value leads to. A closure in the value can do that too, and exchange
    /// parts of it (MEM-24), without any sign in the trait.
    touched: Vec<Ty>,
}

impl Made {
    pub fn of(&self, t: Ty) -> &[From] {
        self.from.iter().find(|x| x.0 == t).map_or(&[], |x| &x.1)
    }
    pub fn touches(&self, t: Ty) -> bool {
        self.touched.contains(&t)
    }
}

/// Types as a declaration writes them, and what its parameters stand for where it is used.
pub(crate) struct Frame<'a> {
    pub generics: Rc<Generics<'a>>,
    pub args: Vec<Arg>,
    pub made: Rc<Made>,
}

/// What there is to make a value of.
#[derive(Default)]
pub(crate) struct Supply {
    /// The dependences of values whose types the declaration does not know.
    open: Vec<(Ty, Value)>,
    /// What every other part of a new value can depend on: all that is there.
    own: Set,
    /// What comes from parts whose types are known.
    known: Set,
}

/// Follows dependences from type to type.
pub(crate) struct Spots<'r, 'c, 'p, 'a> {
    pub c: &'r Checker<'c, 'p, 'a>,
    /// For each source the one that stands for it once the parts of a value may have been exchanged.
    pub mixed: &'r [usize],
    /// It asks where something is written, and not where it is read.
    pub writing: bool,
}

impl<'a> Spots<'_, '_, '_, 'a> {
    /// The same sources, for a value whose parts may have changed places. That matters where a type is not
    /// known: it has one spot here, and may have several where the function is called.
    pub fn mix(&self, s: &Set) -> Set {
        if self.mixed.is_empty() { s.clone() } else { s.iter().map(|i| self.mixed.get(i).copied().unwrap_or(i)).collect() }
    }

    pub fn instance(&self, f: &Frame, t: Ty) -> Ty {
        self.c.cx.norm(self.c.cx.types.subst(t, &f.args), &self.c.known.env)
    }
    /// The spots of a type as a declaration writes it, and how many each has where the arguments are known.
    pub fn blocks(&self, f: &Frame, t: Ty) -> Vec<(Spot, usize)> {
        let one = |s: Spot| (s, if s.kind == Kind::Open { self.c.count(self.instance(f, s.ty)) } else { 1 });
        self.c.spots_in(t, &f.generics).into_iter().map(one).collect()
    }

    /// Takes in a value of type `t`. Behind a borrow alone if `behind`, and only what is of open types if not `whole`.
    pub fn take(&self, f: &Frame, s: &mut Supply, t: Ty, v: &[Set], behind: bool, whole: bool) {
        let blocks = self.blocks(f, t);
        let v = fit(v.to_vec(), blocks.iter().map(|b| b.1).sum());
        let mut at = 0;
        for (spot, n) in blocks {
            let part = &v[at..at + n];
            at += n;
            if behind && at == 1 && spot.kind != Kind::Open {
                continue;
            }
            if spot.kind == Kind::Open {
                s.open.push((spot.ty, part.to_vec()));
            }
            if whole {
                let flat = self.mix(&all(part));
                s.own.add(&flat);
                if spot.kind != Kind::Open {
                    s.known.add(&flat);
                }
            }
        }
    }

    /// What a value of type `t` depends on that is made of what is there.
    pub fn fill(&self, f: &Frame<'a>, s: &Supply, t: Ty) -> Value {
        let mut out = Vec::new();
        for (spot, n) in self.blocks(f, t) {
            if spot.kind == Kind::Open {
                out.extend(self.open(f, s, spot.ty, n));
            } else {
                out.push(s.own.clone());
            }
        }
        out
    }
    /// The same for a type that the declaration does not know. It can only pass such values on, so each part
    /// comes from the same part of another one, unless a bound makes them of something else.
    fn open(&self, f: &Frame<'a>, s: &Supply, x: Ty, n: usize) -> Value {
        let mut out = self.passed(f, s, x, n);
        let mut flat = Set::default();
        for from in f.made.of(x) {
            match from {
                From::Known => flat.add(&s.known),
                // The parts of the value itself.
                From::Open(y) if *y == x => {
                    out = self.mingled(&out, &self.c.spots(self.instance(f, x)), |_| true);
                    false
                }
                From::Open(y) => flat.add(&all(&self.passed(f, s, *y, self.c.count(self.instance(f, *y))))),
                From::Any => s.open.iter().fold(flat.add(&s.own), |_, (_, v)| flat.add(&all(v))),
            };
        }
        if !flat.is_empty() {
            let flat = self.mix(&flat);
            out.iter_mut().for_each(|x| { x.add(&flat); });
        }
        out
    }
    /// The same parts, where those that are chosen may have changed places with any other.
    pub fn mingled(&self, v: &Value, spots: &[Spot], which: impl Fn(&Spot) -> bool) -> Value {
        let mut out = v.clone();
        for (k, _) in spots.iter().enumerate().take(v.len()).filter(|x| which(x.1)) {
            out[k].add(&self.mix(&self.c.exchanged(spots, v, k)));
        }
        out
    }
    fn passed(&self, f: &Frame<'a>, s: &Supply, x: Ty, n: usize) -> Value {
        let mut out = vec![Set::default(); n];
        for (_, v) in s.open.iter().filter(|o| o.0 == x) {
            join(&mut out, &fit(v.clone(), n));
        }
        if n > 1 && f.made.touches(x) {
            out = self.mingled(&out, &self.c.spots(self.instance(f, x)), |s| s.behind);
        }
        if let TyKind::Proj(r, name) = &*self.c.cx.types.kind(x) {
            join(&mut out, &self.derived(f, s, r, name, n));
        }
        out
    }
    /// What a value of an associated type can depend on, given what there is of the type that has it.
    fn derived(&self, f: &Frame<'a>, s: &Supply, r: &TraitRef, name: &str, n: usize) -> Value {
        let cx = self.c.cx;
        let arg = |a: &Arg| a.ty().map_or(a.clone(), |t| Arg::Ty(self.instance(f, t)));
        let used = TraitRef { def: r.def, args: r.args.iter().map(arg).collect() };
        let given: Vec<(usize, Value)> = r.args.iter().enumerate().filter_map(|(i, a)| Some((i, self.fill_known(f, s, a.ty()?)))).collect();
        let mut every = Set::default();
        given.iter().for_each(|(_, v)| { every.add(&all(v)); });
        let found = cx.prove(&used, &self.c.known.env);
        if let Some(Proof::Impl(i, args)) = found
            && let Some(&m) = cx.def(i).members.iter().find(|m| cx.def(**m).name == name && cx.def(**m).kind == DefKind::AssocType)
        {
            let header = cx.header(i);
            let pattern = header.trait_ref.as_ref().expect("an impl of a trait");
            let inner = self.c.frame(i, args);
            let mut t = Supply { open: Vec::new(), known: s.known.clone(), own: s.own.clone() };
            // Only what comes with the type itself is read back from where it was written.
            if !(self.writing && !s.own.is_empty()) {
                t.own.add(&self.mix(&every));
            }
            for (i, v) in &given {
                if let Some(p) = pattern.args[*i].ty() {
                    self.take(&inner, &mut t, p, v, false, false);
                }
            }
            return fit(self.fill(&inner, &t, cx.assoc_value(m)), n);
        }
        every.add(&s.known);
        vec![every; n]
    }
    /// The same as [`fill`](Self::fill), where parts whose types are known add nothing of their own.
    fn fill_known(&self, f: &Frame<'a>, s: &Supply, t: Ty) -> Value {
        let mut out = Vec::new();
        for (spot, n) in self.blocks(f, t) {
            out.extend(if spot.kind == Kind::Open { self.passed(f, s, spot.ty, n) } else { vec![s.known.clone()] });
        }
        out
    }

    /// What a field depends on, by the spots of the struct or enum that has it.
    pub fn field(&self, d: DefId, args: &[Arg], variant: u32, i: u32, v: &[Set]) -> Value {
        let cx = self.c.cx;
        let generics = cx.generics(d);
        let mut s = Supply::default();
        let mut at = 0;
        if cx.is_ref_type(d) {
            s.own = v[0].clone();
            s.known = v[0].clone();
            at = 1;
        }
        for (k, t) in self.c.lent(d, args) {
            let n = self.c.count(t);
            let Arg::Ty(p) = param_arg(&cx.types, k, &generics.params[k]) else { unreachable!("it is a type") };
            s.open.push((p, v[at..at + n].to_vec()));
            at += n;
        }
        let f = Frame { generics, args: args.to_vec(), made: Rc::default() };
        self.fill(&f, &s, cx.variants(d)[variant as usize].fields[i as usize].ty)
    }

    /// Where the parts of something that is stored can be in a place with the spots `to`: pairs of spots. If its type is
    /// known, nothing is where no part has a type that fits.
    pub fn spread(&self, from: &[Spot], to: &[Spot], known: bool, may: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
        let holds = |k: usize, s: &Spot| match to[k].kind {
            _ if to[k].same(s) => true,
            Kind::Own => self.c.hides(to[k].ty, s, &mut Vec::new()),
            // Only a bound that lends out what is inside lets anything else in.
            Kind::Open => self.c.known.made.of(to[k].ty).contains(&From::Any),
            Kind::Shared | Kind::Exclusive => false,
        };
        let mut out = Vec::new();
        for (i, s) in from.iter().enumerate() {
            // Through a `ref` type or a type that is not known here, anything can be stored.
            let blind = !known && matches!(s.kind, Kind::Own | Kind::Open);
            let before = out.len();
            out.extend((0..to.len()).filter(|k| may(*k) && (blind || holds(*k, s))).map(|k| (i, k)));
            if out.len() == before && !known {
                out.extend((0..to.len()).filter(|k| may(*k)).map(|k| (i, k)));
            }
        }
        out
    }
}
