//! Ownership (chapter 05): every place that is used holds a value, nothing is changed while it is
//! lent, no borrow outlives what it borrows, results depend only on what the signature names, and
//! linear values are consumed.
//!
//! Each function is checked on its own, on the graph that the interpreter and the code generators
//! also start from, but before its generic arguments are known. What it calls is known by signature
//! only (P6).

mod calls;
mod loans;
mod moves;
mod names;
mod set;
mod spots;

use opoka_mir::mir::{Instance, Local, Mir, Place, Pos, Proj};
use opoka_mir::{lower, Layouts};
use opoka_tree::Span;
use opoka_types::cx::{Clauses, Cx, DefKind, Generics, Pred, Proof, Source, UNSUPPORTED};
use opoka_types::ty::{Arg, DefId, TraitRef, Ty, TyKind};
use opoka_types::Program;
use rustc_hash::FxHashMap as HashMap;
use spots::{Made, Spot};
use std::cell::RefCell;
use std::rc::Rc;

/// Checks the functions of the modules chosen, and adds what is wrong to the program's problems. A
/// function that has other problems is left alone.
pub fn check(p: &Program, which: impl Fn(&Source) -> bool) {
    let cx = &p.cx;
    let layouts = Layouts::new(cx);
    let chosen: Vec<bool> = cx.modules.iter().map(which).collect();
    let troubled: Vec<(usize, usize)> = cx.problems.borrow().iter().map(|x| (x.module, x.diagnostic.start)).collect();
    let fine = |d: DefId| {
        let def = cx.def(d);
        let span = def.node.span;
        chosen[def.module] && !troubled.iter().any(|(m, at)| *m == def.module && (span.start as usize..=span.end as usize).contains(at))
    };
    let caches = Caches::default();
    let mut flows = Vec::new();
    // A closure comes before the function or the closure around it, which needs to know what it stores.
    let closures = cx.closures.borrow().len() as u32;
    for c in 0..closures {
        let closure = cx.closures.borrow()[c as usize].clone();
        if !fine(closure.owner) {
            flows.push(Vec::new());
            continue;
        }
        let args = cx.generics(closure.owner).identity(&cx.types);
        let known = Known {
            generics: cx.generics(closure.owner),
            env: cx.preds(closure.owner),
            clauses: closure.clauses.clone(),
            params: closure.ty.params.clone(),
            ret: closure.ty.ret,
            owner: Some(closure.owner),
            made: Rc::default(),
            closure: Some(c),
        };
        let found = function(p, &layouts, &caches, &Instance::Closure(c, args), closure.module, known, &flows);
        flows.push(found);
    }
    for d in cx.all().filter(|d| fine(*d) && p.is_checked(*d)) {
        let args = cx.generics(d).identity(&cx.types);
        let node = cx.def(d).node;
        let plain = Known {
            generics: cx.generics(d),
            env: cx.preds(d),
            clauses: Clauses::default(),
            params: Vec::new(),
            ret: cx.types.unit(),
            owner: None,
            made: Rc::default(),
            closure: None,
        };
        let (inst, known) = match cx.def(d).kind {
            DefKind::Fn if node.node(opoka_tree::field::FN_BODY).is_some() => {
                let sig = cx.sig(d);
                (Instance::Fn(d, args), Known { clauses: cx.clauses(d), params: sig.ty.params.clone(), ret: sig.ty.ret, owner: Some(d), ..plain })
            }
            DefKind::Const if node.node(opoka_tree::field::CONST_VALUE).is_some() => (Instance::Value(d, args), plain),
            DefKind::Static if node.node(opoka_tree::field::STATIC_VALUE).is_some() => (Instance::Value(d, args), plain),
            _ => continue,
        };
        function(p, &layouts, &caches, &inst, cx.def(d).module, known, &flows);
    }
}

/// What the signature of a function or a closure says.
struct Known<'a> {
    generics: Rc<Generics<'a>>,
    env: Rc<Vec<Pred>>,
    clauses: Clauses,
    /// The types of the parameters, with `static` where it is written.
    params: Vec<Ty>,
    ret: Ty,
    /// The function, or the one around the closure. A constant has none.
    owner: Option<DefId>,
    made: Rc<Made>,
    closure: Option<u32>,
}

/// What does not depend on the function that is checked.
#[derive(Default)]
struct Caches {
    made: RefCell<HashMap<DefId, Rc<Made>>>,
    /// Whether a `ref` type may hold an exclusive borrow.
    lending: RefCell<HashMap<DefId, bool>>,
}

/// What a closure stores behind a capture: the capture that is changed, the one that the value comes
/// from, and the spot of its type.
pub(crate) type Flow = (u32, u32, u32);

fn function<'a>(p: &Program<'a>, layouts: &Layouts<'_, 'a>, caches: &Caches, inst: &Instance, module: usize, known: Known<'a>, flows: &[Vec<Flow>]) -> Vec<Flow> {
    let cx = &p.cx;
    let mir = match lower(p, layouts, inst, false) {
        Ok(m) => m,
        Err(u) => {
            // What the types found wrong has been said.
            if !u.message.ends_with("has an error") {
                report(cx, module, UNSUPPORTED, u.pos, u.message, None);
            }
            return Vec::new();
        }
    };
    let mut c = Checker { cx, layouts, mir: &mir, module, known, caches, spots: RefCell::default() };
    if let Some(d) = c.known.owner {
        c.known.made = c.made(d);
    }
    let gone = moves::check(&c);
    loans::check(&c, &gone, flows)
}

fn report(cx: &Cx, module: usize, code: &'static str, at: Pos, message: String, hint: Option<String>) {
    cx.report_at(module, code, Span { start: at.start, end: at.end }, message, hint);
}

/// A function that is being checked.
pub(crate) struct Checker<'c, 'p, 'a> {
    cx: &'c Cx<'a>,
    layouts: &'c Layouts<'p, 'a>,
    mir: &'c Mir,
    module: usize,
    known: Known<'a>,
    caches: &'c Caches,
    spots: RefCell<HashMap<Ty, Rc<Vec<Spot>>>>,
}

/// What a step of a place goes through.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Through {
    Shared,
    Exclusive,
    /// The box owns what is behind it.
    Owned,
    /// Nothing is known about what a raw pointer leads to. Statics are reached through one.
    Raw,
}

impl Checker<'_, '_, '_> {
    fn report(&self, code: &'static str, at: Pos, message: impl Into<String>, hint: Option<String>) {
        report(self.cx, self.module, code, at, message.into(), hint);
    }
    fn library(&self) -> bool {
        self.cx.modules[self.module].library
    }
    fn kind(&self, t: Ty) -> Rc<TyKind> {
        self.cx.types.kind(self.cx.types.plain(t))
    }
    fn is_linear(&self, t: Ty) -> bool {
        self.cx.is_linear(t, &self.known.generics)
    }
    /// The implementation of `Drop` of a struct or an enum.
    fn implements_drop(&self, t: Ty) -> Option<DefId> {
        let def = self.cx.lang("Drop").filter(|_| matches!(&*self.kind(t), TyKind::Adt(..)))?;
        match self.cx.prove(&TraitRef { def, args: vec![Arg::Ty(self.cx.types.plain(t))] }, &self.known.env)? {
            Proof::Impl(i, _) => Some(i),
            _ => None,
        }
    }

    /// The type that a step arrives at, with `static` where the program says so. A step to a variant
    /// stays at the enum.
    fn after(&self, t: Ty, variant: u32, step: &Proj) -> Ty {
        let out = match (&*self.kind(t), step) {
            (_, Proj::Variant(_)) => return t,
            (TyKind::Ref(e) | TyKind::RefMut(e) | TyKind::Ptr(e) | TyKind::PtrMut(e), Proj::Deref) => *e,
            (TyKind::Span(e) | TyKind::SpanMut(e) | TyKind::Array(e, _), Proj::Index(_) | Proj::Deref) => *e,
            (TyKind::Adt(_, args), Proj::Deref) => args[0].ty().unwrap_or(self.cx.types.error()),
            (TyKind::Adt(d, args), Proj::Field(i)) => self.cx.fields(*d, variant, args)[*i as usize].ty,
            (TyKind::Tuple(e), Proj::Field(i)) => e[*i as usize],
            (TyKind::Closure(c, args), Proj::Field(i)) => self.cx.types.subst(self.cx.closures.borrow()[*c as usize].captures[*i as usize], args),
            _ => self.cx.types.error(),
        };
        self.cx.norm(out, &self.known.env)
    }
    /// What a step goes through, if it leaves the storage of the value before it.
    fn through(&self, before: Ty, step: &Proj) -> Option<Through> {
        match (&*self.kind(before), step) {
            (TyKind::Ref(_), Proj::Deref) | (TyKind::Span(_), Proj::Index(_) | Proj::Deref) => Some(Through::Shared),
            (TyKind::RefMut(_), Proj::Deref) | (TyKind::SpanMut(_), Proj::Index(_) | Proj::Deref) => Some(Through::Exclusive),
            (TyKind::Ptr(_) | TyKind::PtrMut(_), Proj::Deref) => Some(Through::Raw),
            (_, Proj::Deref) => Some(Through::Owned),
            _ => None,
        }
    }
    /// The steps of a place with the type before each.
    fn steps<'s>(&'s self, p: &'s Place) -> impl Iterator<Item = (Ty, &'s Proj)> + 's {
        let first = self.mir.locals[p.local as usize].ty;
        std::iter::once(first).chain(p.steps.iter().map(|s| s.1)).zip(p.steps.iter().map(|s| &s.0))
    }
    /// The storage that a place is in belongs to its local: no step leads through a borrow or a
    /// pointer.
    fn is_owned(&self, p: &Place) -> bool {
        self.steps(p).all(|(t, s)| matches!(self.through(t, s), None | Some(Through::Owned)))
    }

    fn local_name(&self, l: Local) -> Option<&str> {
        self.mir.locals[l as usize].name.as_deref().filter(|n| !n.is_empty())
    }
}
