//! What a call does to dependences, as the signature of the callee says it (MEM-18, MEM-24).
//!
//! The body of a function is held against the same calculation, with its own parameters as the
//! arguments. So a body keeps what a caller relies on, whatever the caller's types are.

use crate::set::{all, fit, join, Set, Value};
use crate::spots::{Frame, Kind, Spot, Spots, Supply};
use crate::Checker;
use opoka_mir::is_object;
use opoka_mir::mir::*;
use opoka_types::cx::{Clause, Clauses, DefKind};
use opoka_types::ty::{Arg, DefId, Ty};

/// A signature, seen from a use of it.
pub(crate) struct Signature<'a> {
    pub frame: Frame<'a>,
    pub params: Vec<Ty>,
    pub ret: Ty,
    pub clauses: Clauses,
}

pub(crate) struct Outcome {
    pub result: Value,
    /// For each argument through which something can be stored.
    pub stored: Vec<Option<Stored>>,
}

pub(crate) struct Stored {
    /// The spots of the argument that lead to places which change. `true` if the callee may know more about the type of the
    /// spot than this function.
    pub ways: Vec<(usize, bool)>,
    /// What each part of the argument may depend on afterwards, besides what it did before.
    pub value: Value,
    /// What can be stored through each part whose type is not known here. The part itself stays what it is.
    pub through: Value,
}

/// How the callee is known.
enum Called<'a> {
    /// By a signature whose types say which part of the result comes from which part of an argument.
    Exact(Box<Signature<'a>>),
    /// By its clauses only: the types that a trait object stands for are hidden.
    Clauses(Clauses),
    /// A value that is called says nothing, so every argument counts.
    Nothing,
    /// It returns no borrow and stores none.
    Plain,
}

impl<'a> Checker<'_, '_, 'a> {
    /// A function's own signature, for a use of it with these arguments.
    pub fn signature(&self, d: DefId, args: Vec<Arg>) -> Signature<'a> {
        let sig = self.cx.sig(d);
        Signature { frame: self.frame(d, args), params: sig.ty.params.clone(), ret: sig.ty.ret, clauses: self.cx.clauses(d) }
    }
    /// What is known about a callee, and how many arguments come before those that its signature names.
    fn called(&self, call: &Call) -> (Called<'a>, usize) {
        let exact = |d: DefId, args: Vec<Arg>| Called::Exact(Box::new(self.signature(d, args)));
        match &call.callee {
            Callee::Direct(Instance::Fn(d, args)) | Callee::Abstract(Some((d, args)), _) => (exact(*d, args.clone()), 0),
            Callee::Direct(Instance::Provided(d, me, own)) => (exact(*d, std::iter::once(Arg::Ty(*me)).chain(own.iter().cloned()).collect()), 0),
            Callee::Direct(Instance::Closure(k, args)) => {
                let c = self.cx.closures.borrow()[*k as usize].clone();
                let frame = self.frame(c.owner, args.clone());
                (Called::Exact(Box::new(Signature { frame, params: c.ty.params, ret: c.ty.ret, clauses: c.clauses })), 1)
            }
            Callee::Direct(_) => (Called::Plain, 0),
            Callee::Foreign(d) => (Called::Clauses(self.cx.clauses(*d)), 0),
            Callee::Virtual(slot, _) => {
                let object = call.args.first().and_then(|a| if let Operand::Copy(p) | Operand::Move(p) = a { self.referent(p.ty(self.mir)) } else { None });
                debug_assert!(object.is_some_and(|t| is_object(self.cx, t)));
                match object.and_then(|t| opoka_mir::slot(self.layouts, t, *slot)) {
                    Some(d) => (Called::Clauses(self.cx.clauses(d)), 0),
                    None => (Called::Nothing, 0),
                }
            }
            Callee::Pointer(..) | Callee::Callable(..) => (Called::Nothing, 0),
            Callee::Abstract(None, _) => (Called::Nothing, 1),
        }
    }
}

impl<'a> Spots<'_, '_, '_, 'a> {
    /// What a call does, given its arguments' types and what they depend on, and how many spots its result has.
    pub fn call(&self, call: &Call, types: &[Ty], values: &[Value], n: usize) -> Outcome {
        let (called, skip) = self.c.called(call);
        let skip = skip.min(values.len());
        let mut out = match called {
            Called::Exact(s) => self.outcome(&s, &values[skip..], n),
            Called::Clauses(c) => self.hidden(Some(&c), &types[skip..], &values[skip..], n),
            Called::Nothing => self.hidden(None, &types[skip..], &values[skip..], n),
            Called::Plain => Outcome { result: Vec::new(), stored: Vec::new() },
        };
        out.stored.splice(0..0, (0..skip).map(|_| None));
        out
    }

    /// What a signature says about its result and about what its arguments lead to.
    pub fn outcome(&self, s: &Signature<'a>, values: &[Value], n: usize) -> Outcome {
        let f = &s.frame;
        let take = |supply: &mut Supply, i: usize, behind: bool, whole: bool| {
            if let (Some(t), Some(v)) = (s.params.get(i), values.get(i)) {
                self.take(f, supply, *t, v, behind, whole);
            }
        };
        let named = |clause: &Clause| {
            let mut supply = Supply::default();
            clause.iter().for_each(|(i, behind)| take(&mut supply, *i as usize, *behind, true));
            supply
        };
        let result = s.clauses.ret.as_ref().map_or(Vec::new(), |c| fit(self.fill(f, &named(c), s.ret), n));
        let mut stored = Vec::new();
        for (i, t) in s.params.iter().enumerate() {
            let blocks = self.blocks(f, *t);
            let inner = self.c.spots(self.instance(f, *t));
            let mut ways = Vec::new();
            // What an open type leads to can change if something is made of it, or if a method takes it.
            let open = |s: &Spot| s.kind == Kind::Open && !s.fixed && f.made.touches(s.ty);
            for (at, (spot, n)) in positions(&blocks) {
                if self.c.leads(spot) {
                    ways.push((at, false));
                } else if open(spot) {
                    let made = !f.made.of(spot.ty).is_empty();
                    let way = |s: &Spot| self.c.leads(s) || made && s.kind == Kind::Open && !s.fixed;
                    ways.extend((at..at + n).filter(|k| inner.get(*k).is_some_and(way)).map(|k| (k, true)));
                }
            }
            if ways.is_empty() {
                stored.push(None);
                continue;
            }
            // Values of one open type can change places without a word: nothing tells them apart.
            let mut supply = s.clauses.params.get(i).map_or_else(Supply::default, named);
            take(&mut supply, i, false, false);
            let new = self.fill(f, &supply, *t);
            let (mut value, mut through) = (Vec::new(), Vec::new());
            for (at, (spot, n)) in positions(&blocks) {
                let changes = spot.behind || open(spot) || self.c.leads(spot) && spot.kind != Kind::Exclusive;
                value.extend(if changes { new[at..at + n].to_vec() } else { vec![Set::default(); *n] });
                // What one field of a `ref` type leads to can get something from another field.
                if self.c.leads(spot) && spot.kind == Kind::Own
                    && let Some(v) = values.get(i).and_then(|v| v.get(at))
                {
                    value[at].add(v);
                }
                let mixed = if open(spot) { values.get(i).and_then(|v| v.get(at..at + n)).map(|v| self.mix(&all(v))) } else { None };
                through.extend(vec![mixed.unwrap_or_default(); *n]);
            }
            stored.push(Some(Stored { ways, value, through }));
        }
        Outcome { result, stored }
    }

    /// The same where only clauses are known, or not even those: any part can come from any other.
    fn hidden(&self, clauses: Option<&Clauses>, types: &[Ty], values: &[Value], n: usize) -> Outcome {
        let behind = |i: usize| if self.c.referent(types[i]).is_some() { values[i].get(1..).unwrap_or_default() } else { &values[i][..] };
        let named = |clause: &Clause| {
            let mut out = Set::default();
            for (i, b) in clause.iter().map(|(i, b)| (*i as usize, *b)).filter(|x| x.0 < values.len()) {
                out.add(&all(if b { behind(i) } else { &values[i] }));
            }
            out
        };
        let result = match clauses {
            Some(c) => c.ret.as_ref().map_or(Set::default(), named),
            None => all(&values.iter().map(|v| all(v)).collect::<Vec<_>>()),
        };
        let mut stored = Vec::new();
        for (i, t) in types.iter().enumerate() {
            let spots = self.c.spots(*t);
            // What is called may know more about an open type than this function does.
            let leads = |s: &Spot| if s.kind == Kind::Open { !s.fixed } else { self.c.leads(s) };
            let ways: Vec<(usize, bool)> = (0..spots.len()).filter(|k| leads(&spots[*k])).map(|k| (k, spots[k].kind == Kind::Open)).collect();
            let others = match clauses {
                Some(c) => c.params.get(i).map_or(Set::default(), named),
                None => all(&(0..values.len()).filter(|j| *j != i).map(|j| all(&values[j])).collect::<Vec<_>>()),
            };
            if ways.is_empty() || clauses.is_some() && others.is_empty() {
                stored.push(None);
                continue;
            }
            let changes = |s: &Spot| s.behind || leads(s) && s.kind != Kind::Exclusive;
            let new = |k: usize| {
                let mut out = others.clone();
                if clauses.is_none() {
                    out.add(&self.c.exchanged(&spots, &values[i], k));
                }
                self.mix(&out)
            };
            let value: Value = spots.iter().enumerate().map(|(k, s)| if changes(s) { new(k) } else { Set::default() }).collect();
            stored.push(Some(Stored { ways, through: value.clone(), value }));
        }
        Outcome { result: vec![self.mix(&result); n], stored }
    }
}

/// Blocks with the position of the first spot of each.
fn positions(blocks: &[(Spot, usize)]) -> impl Iterator<Item = (usize, &(Spot, usize))> {
    let mut at = 0;
    let mut out = Vec::new();
    for b in blocks {
        out.push((at, b));
        at += b.1;
    }
    out.into_iter()
}

/// What a body has to keep to: by the function's own signature, or by that of the trait's method that it
/// implements.
pub(crate) struct Contract {
    pub result: Value,
    /// For each parameter, what each of its parts may depend on at the end.
    pub params: Vec<Value>,
    /// For each parameter, what may be stored through each part whose type is not known.
    pub through: Vec<Value>,
    /// The method of a trait that says so.
    pub of: Option<DefId>,
}

impl<'a> Checker<'_, '_, 'a> {
    /// The signatures that the body of the function has to keep to.
    pub fn signatures(&self) -> Vec<(Signature<'a>, Option<DefId>)> {
        let Some(owner) = self.known.owner else { return Vec::new() };
        let cx = self.cx;
        let args = cx.generics(owner).identity(&cx.types);
        let own = Signature { frame: self.frame(owner, args.clone()), params: self.known.params.clone(), ret: self.known.ret, clauses: self.known.clauses.clone() };
        let mut out = vec![(own, None)];
        // Whoever calls the method through the trait relies on what the trait says about `Self`.
        if self.known.closure.is_none()
            && let Some(i) = cx.def(owner).parent.filter(|p| cx.def(*p).kind == DefKind::Impl)
            && let Some(r) = &cx.header(i).trait_ref
            && let Some(&m) = cx.def(r.def).members.iter().find(|m| cx.def(**m).kind == DefKind::Fn && cx.def(**m).name == cx.def(owner).name)
        {
            let first = cx.generics(owner).own;
            let args = r.args.iter().cloned().chain(args[first..].iter().cloned()).collect();
            out.push((self.signature(m, args), Some(m)));
        }
        out
    }
}

impl<'a> Spots<'_, '_, '_, 'a> {
    /// What a signature allows a body whose parameters depend on `values` at the start.
    pub fn contract(&self, s: &Signature<'a>, of: Option<DefId>, values: &[Value], n: usize) -> Contract {
        let out = self.outcome(s, values, n);
        let mut params = values.to_vec();
        let mut through: Vec<Value> = values.iter().map(|v| vec![Set::default(); v.len()]).collect();
        for (i, new) in out.stored.iter().enumerate() {
            if let Some(new) = new {
                join(&mut params[i], &new.value);
                join(&mut through[i], &new.value);
                join(&mut through[i], &new.through);
            }
        }
        Contract { result: out.result, params, through, of }
    }
}
