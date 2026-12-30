//! Loans and dependence (chapter 05 §3 to §7).
//!
//! Every `&` and `&mut` makes a loan of a place. The analysis follows which loans each local may
//! depend on at each point; a loan is live where a local that depends on it is still used. Then every
//! access is held against the loans that are live there.
//!
//! A dependence has a part for each spot of a type ([`crate::spots`]). A store through a borrow changes
//! what every place depends on from which the borrow was made: the loans of the borrow say which these are.

use crate::calls::{Contract, Stored};
use crate::set::{all, fit, join, Set, Value};
use crate::spots::{Kind, Spot, Spots};
use crate::{Checker, Flow, Through};
use opoka_mir::mir::*;
use opoka_mir::{is_object, Layouts};
use opoka_types::cx::{DefKind, Generics, Pred};
use opoka_types::ty::{Arg, Const, TraitRef, Ty, TyKind};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

/// What a value can depend on.
#[derive(Clone, PartialEq, Debug)]
enum Origin {
    /// By number: see [`Loan`].
    Loan(usize),
    /// What a parameter depends on when the function starts: the position, and the spot of its type. In a
    /// closure, the first is the closure itself. The last one says that parts may have changed places.
    Param(u32, u32, bool),
    /// The same for what a closure has captured.
    Capture(u32, u32, bool),
}

struct Loan {
    place: Place,
    exclusive: bool,
    pos: Pos,
    at: (Bb, usize),
    /// Made by a guard: only a change matters.
    watch: bool,
    /// What the exclusive borrows depend on through which the place is reached.
    via: Set,
}

/// A local, or something that a closure has captured.
type Key = u32;

/// What each local depends on. Those that are not here depend on nothing.
type State = BTreeMap<Key, Value>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Access {
    Read,
    Borrow,
    BorrowExclusive,
    Write,
    Move,
    Drop,
    /// The local ends.
    End,
}

struct Loans<'m, 'c, 'p, 'a> {
    c: &'m Checker<'c, 'p, 'a>,
    flows: &'m [Vec<Flow>],
    origins: Vec<Origin>,
    /// For each origin the one for the same with its parts exchanged.
    mixed: Vec<usize>,
    loans: Vec<Loan>,
    /// The origin that each statement makes.
    made: HashMap<(Bb, usize), usize>,
    /// The locals that each block needs when it starts.
    needed: Vec<Set>,
    /// Drops that destroy nothing, or nothing that looks at a borrow.
    idle: HashSet<Bb>,
    routes: RefCell<HashMap<Place, Rc<Route>>>,
    /// What the signature allows the body.
    contracts: Vec<Contract>,
    /// What this closure stores behind its captures.
    stores: Vec<Flow>,
    reported: HashSet<(usize, Pos)>,
    /// Problems are reported in the last round only.
    speaks: bool,
}

/// How a place is reached from its local.
#[derive(Default)]
struct Route {
    key: Key,
    /// The position of each step that leaves the storage of the value before, how it leads on, and the spots of the local
    /// in which the borrow is. `None` is the borrow of the closure itself.
    through: Vec<(usize, Through, Option<Set>)>,
    /// For each spot of the place, those of the local that say what it depends on.
    read: Value,
    /// The same for what is written there.
    write: Value,
}

/// Something that is stored somewhere: its type, if that is known, the spots of the type and what they depend on.
struct Item {
    ty: Option<Ty>,
    spots: Rc<Vec<Spot>>,
    value: Value,
    /// It is what a callee may have stored. A borrow that leads to the place is in there only because a callee can move
    /// parts of its argument around: no body may store it (MEM-24), and no other argument can have it (MEM-13).
    given: bool,
}

pub(crate) fn check(c: &Checker, gone: &HashSet<Bb>, flows: &[Vec<Flow>]) -> Vec<Flow> {
    let mut me = Loans {
        c,
        flows,
        origins: Vec::new(),
        mixed: Vec::new(),
        loans: Vec::new(),
        made: HashMap::default(),
        needed: Vec::new(),
        idle: gone.clone(),
        routes: RefCell::default(),
        contracts: Vec::new(),
        stores: Vec::new(),
        reported: HashSet::default(),
        speaks: false,
    };
    me.number();
    me.live();
    me.solve();
    me.stores.sort();
    me.stores.dedup();
    me.stores
}

impl<'a> Loans<'_, '_, '_, 'a> {
    // ---- what there is ----

    fn number(&mut self) {
        let m = self.c.mir;
        for (b, block) in m.blocks.iter().enumerate() {
            for (i, s) in block.stmts.iter().enumerate() {
                let (place, exclusive, watch) = match &s.kind {
                    StmtKind::Assign(_, Rvalue::Ref(exclusive, p)) => (p.clone(), *exclusive, false),
                    StmtKind::Assign(_, Rvalue::Address(p)) => (p.clone(), false, false),
                    StmtKind::Assign(_, Rvalue::Reborrow(p)) => (self.content(p), true, false),
                    StmtKind::Watch(_, p) => (p.clone(), false, true),
                    _ => continue,
                };
                self.made.insert((b as Bb, i), self.origins.len());
                self.origins.push(Origin::Loan(self.loans.len()));
                self.loans.push(Loan { place, exclusive, pos: s.pos, at: (b as Bb, i), watch, via: Set::default() });
            }
            if let Term::Drop(p, _) = &block.term
                && !self.looks_at_borrows(p.ty(m), &mut Vec::new())
            {
                self.idle.insert(b as Bb);
            }
        }
        self.mixed = (0..self.origins.len()).collect();
    }
    /// What an exclusive view shows, as a place.
    fn content(&self, p: &Place) -> Place {
        let t = p.ty(self.c.mir);
        let inner = self.c.cx.types.plain(self.c.after(t, 0, &Proj::Deref));
        p.then(Proj::Deref, inner)
    }
    /// What a parameter or a capture depends on at the start, by the spots of its type.
    fn start(&mut self, t: Ty, make: impl Fn(u32, bool) -> Origin) -> Value {
        let spots = self.c.spots(t);
        let mut out = Vec::new();
        for (k, s) in spots.iter().enumerate() {
            let i = self.origins.len();
            self.origins.push(make(k as u32, false));
            // A known type has all of its spots here, so its parts are told apart everywhere.
            if s.kind == Kind::Open {
                self.origins.push(make(k as u32, true));
                self.mixed.extend([i + 1, i + 1]);
            } else {
                self.mixed.push(i);
            }
            out.push(Set::one(i));
        }
        out
    }
    fn spots(&self) -> Spots<'_, '_, '_, 'a> {
        Spots { c: self.c, mixed: &self.mixed, writing: false }
    }

    /// Whether destroying a value runs code that can look at what the value borrows.
    fn looks_at_borrows(&self, t: Ty, seen: &mut Vec<Ty>) -> bool {
        let c = self.c;
        if c.count(t) == 0 || seen.contains(&t) {
            return false;
        }
        seen.push(t);
        match &*c.kind(t) {
            TyKind::Tuple(e) => e.iter().any(|t| self.looks_at_borrows(*t, seen)),
            TyKind::Array(e, _) => self.looks_at_borrows(*e, seen),
            TyKind::Closure(k, args) => {
                let captures = c.cx.closures.borrow()[*k as usize].captures.clone();
                captures.iter().any(|t| self.looks_at_borrows(c.cx.types.subst(*t, args), seen))
            }
            TyKind::Adt(d, args) => {
                if let Some(i) = c.implements_drop(t) {
                    // Without a bound, `drop` can do nothing with a value of a parameter's type but destroy it.
                    let bounded = |k: usize| c.cx.preds(i).iter().any(|p| match p {
                        Pred::Trait(r) => self.is_param(r, k) && !c.cx.def(r.def).members.is_empty(),
                        Pred::Call(..) => true,
                        Pred::Ref(_) | Pred::Equal(..) => false,
                    });
                    let g: Rc<Generics> = c.cx.generics(*d);
                    let mut lent = args.iter().enumerate().filter_map(|(k, a)| Some((k, a.ty()?))).filter(|(k, t)| g.params[*k].reference && c.count(*t) > 0);
                    return c.cx.is_ref_type(*d) || lent.any(|(k, t)| bounded(k) || self.looks_at_borrows(t, seen));
                }
                (0..c.cx.variants(*d).len() as u32).any(|v| c.cx.fields(*d, v, args).iter().any(|f| Layouts::needs_drop(c.layouts, f.ty) && self.looks_at_borrows(f.ty, seen)))
            }
            TyKind::Param(..) | TyKind::Proj(..) => true,
            _ => false,
        }
    }
    fn is_param(&self, r: &TraitRef, k: usize) -> bool {
        matches!(r.args.first(), Some(Arg::Ty(t)) if matches!(&*self.c.cx.types.kind(*t), TyKind::Param(i, _) if *i as usize == k))
    }

    /// The local that a place starts from, with what has been captured as locals of their own, and the
    /// number of steps that lead there.
    fn key(&self, p: &Place) -> (Key, usize) {
        if self.c.known.closure.is_some() && p.local == 1 {
            let k = matches!(p.steps.first(), Some((Proj::Deref, _))) as usize;
            if let Some((Proj::Field(i), _)) = p.steps.get(k) {
                return (self.c.mir.locals.len() as u32 + i, k + 1);
            }
        }
        (p.local, 0)
    }
    fn key_type(&self, key: Key) -> Ty {
        let locals = &self.c.mir.locals;
        match self.c.known.closure {
            Some(k) if key as usize >= locals.len() => self.c.cx.closures.borrow()[k as usize].captures[key as usize - locals.len()],
            _ => locals[key as usize].ty,
        }
    }

    // ---- which locals are still used ----

    /// Calls `f` for each local that a statement uses, and for the one that it gives a new value.
    fn mentions(&self, s: &StmtKind, f: &mut dyn FnMut(Key, bool)) {
        let place = |p: &Place, f: &mut dyn FnMut(Key, bool)| {
            f(self.key(p).0, true);
            for (step, _) in &p.steps {
                if let Proj::Index(l) = step {
                    f(*l, true);
                }
            }
        };
        let operand = |o: &Operand, f: &mut dyn FnMut(Key, bool)| {
            if let Operand::Copy(p) | Operand::Move(p) = o {
                place(p, f);
            }
        };
        match s {
            StmtKind::Assign(to, r) => {
                Mir::reads(r).into_iter().for_each(|o| operand(o, f));
                if let Rvalue::Ref(_, p) | Rvalue::Reborrow(p) | Rvalue::Address(p) | Rvalue::Variant(p) = r {
                    place(p, f);
                }
                if to.steps.is_empty() {
                    f(to.local, false);
                } else if self.c.steps(to).any(|(t, s)| self.c.through(t, s).is_some()) {
                    place(to, f);
                }
            }
            StmtKind::Watch(l, _) => f(*l, false),
            other => other.operands().into_iter().for_each(|o| operand(o, f)),
        }
    }
    fn mentions_at_end(&self, b: Bb, f: &mut dyn FnMut(Key, bool)) {
        let m = self.c.mir;
        let use_of = |o: &Operand, f: &mut dyn FnMut(Key, bool)| {
            let look = StmtKind::Assert(o.clone(), Trap::Assert);
            self.mentions(&look, f);
        };
        match &m.blocks[b as usize].term {
            Term::Switch(o, ..) | Term::Trap(Trap::Message(o)) => use_of(o, f),
            Term::Call(c) => {
                c.args.iter().for_each(|o| use_of(o, f));
                if let Callee::Pointer(o, _) | Callee::Callable(o, _) = &c.callee {
                    use_of(o, f);
                }
                if c.dest.steps.is_empty() {
                    f(c.dest.local, false);
                } else {
                    use_of(&Operand::Copy(c.dest.clone()), f);
                }
            }
            Term::Drop(p, _) if !self.idle.contains(&b) => use_of(&Operand::Copy(p.clone()), f),
            Term::Return => f(0, true),
            Term::Fail => f(m.error.expect("it can fail"), true),
            _ => {}
        }
    }

    fn live(&mut self) {
        let m = self.c.mir;
        let n = m.blocks.len();
        // What each block uses before it gives it a value, and what it gives a value first.
        let mut uses = vec![Set::default(); n];
        let mut gives = vec![Set::default(); n];
        for b in 0..n {
            let (u, g) = (&mut uses[b], &mut gives[b]);
            // A statement uses its operands before it gives.
            let mut note = |list: &mut Vec<(Key, bool)>| {
                list.sort_by_key(|x| !x.1);
                for (l, used) in list.drain(..) {
                    if used && !g.has(l as usize) {
                        u.insert(l as usize);
                    } else if !used {
                        g.insert(l as usize);
                    }
                }
            };
            let mut list = Vec::new();
            for s in &m.blocks[b].stmts {
                self.mentions(&s.kind, &mut |l, used| list.push((l, used)));
                note(&mut list);
            }
            self.mentions_at_end(b as Bb, &mut |l, used| list.push((l, used)));
            note(&mut list);
        }
        let mut before: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (b, block) in m.blocks.iter().enumerate() {
            block.term.successors().into_iter().for_each(|s| before[s as usize].push(b));
        }
        let mut needed = uses.clone();
        let mut work: VecDeque<usize> = (0..n).rev().collect();
        while let Some(b) = work.pop_front() {
            let mut out = Set::default();
            for s in m.blocks[b].term.successors() {
                out.add(&needed[s as usize]);
            }
            gives[b].iter().for_each(|l| out.remove(l));
            if needed[b].add(&out) {
                for &p in &before[b] {
                    if !work.contains(&p) {
                        work.push_back(p);
                    }
                }
            }
        }
        self.needed = needed;
    }

    /// The locals that are needed after each statement of a block, and before the first; the last
    /// entry is for the end of the block.
    fn needs(&self, b: Bb) -> Vec<Set> {
        let block = &self.c.mir.blocks[b as usize];
        let mut now = Set::default();
        for s in block.term.successors() {
            now.add(&self.needed[s as usize]);
        }
        let n = block.stmts.len();
        let mut out = vec![Set::default(); n + 1];
        for i in (0..=n).rev() {
            let mut list = Vec::new();
            let mut note = |l: Key, used: bool| list.push((l, used));
            if i == n { self.mentions_at_end(b, &mut note) } else { self.mentions(&block.stmts[i].kind, &mut note) }
            for (l, used) in &list {
                if !used {
                    now.remove(*l as usize);
                }
            }
            for (l, used) in list {
                if used {
                    now.insert(l as usize);
                }
            }
            out[i] = now.clone();
        }
        out
    }

    // ---- following dependences ----

    fn solve(&mut self) {
        let m = self.c.mir;
        let mut at: Vec<Option<State>> = vec![None; m.blocks.len()];
        at[0] = Some(self.first());
        let mut work: VecDeque<Bb> = VecDeque::from([0]);
        while let Some(b) = work.pop_front() {
            let mut state = at[b as usize].clone().expect("reached");
            for i in 0..m.blocks[b as usize].stmts.len() {
                self.stmt(&mut state, b, i, None);
            }
            for (to, next) in self.term(&mut state, b, None) {
                let needed = &self.needed[to as usize];
                let next = next.into_iter().filter(|(l, _)| needed.has(*l as usize));
                let changed = match &mut at[to as usize] {
                    Some(known) => {
                        let mut changed = false;
                        for (l, v) in next {
                            changed |= join(known.entry(l).or_default(), &v);
                        }
                        changed
                    }
                    empty => {
                        *empty = Some(next.collect());
                        true
                    }
                };
                if changed && !work.contains(&to) {
                    work.push_back(to);
                }
            }
        }
        self.speaks = true;
        for (b, state) in at.into_iter().enumerate() {
            let Some(mut state) = state else { continue };
            let needs = self.needs(b as Bb);
            for (i, live) in needs.windows(2).enumerate() {
                self.stmt(&mut state, b as Bb, i, Some(live));
            }
            self.term(&mut state, b as Bb, Some(needs.last().expect("one for the end")));
        }
    }

    /// What parameters and captures depend on when the function starts, and what its signature allows.
    fn first(&mut self) -> State {
        let c = self.c;
        let m = c.mir;
        let mut state = State::new();
        let shift = c.known.closure.is_some() as u32;
        if let Some(k) = c.known.closure {
            let env = m.locals[1].ty;
            if matches!(&*c.kind(env), TyKind::Ref(_) | TyKind::RefMut(_)) {
                let own = self.origins.len();
                self.origins.push(Origin::Param(0, 0, false));
                self.mixed.push(own);
                state.insert(1, vec![Set::one(own)]);
            }
            let captures = c.cx.closures.borrow()[k as usize].captures.clone();
            for (i, t) in captures.iter().enumerate() {
                let v = self.start(*t, |k, mixed| Origin::Capture(i as u32, k, mixed));
                if !v.is_empty() {
                    state.insert(m.locals.len() as u32 + i as u32, v);
                }
            }
        }
        let mut values = Vec::new();
        for (i, t) in c.known.params.iter().enumerate() {
            let v = self.start(*t, |k, mixed| Origin::Param(i as u32 + shift, k, mixed));
            if !v.is_empty() {
                state.insert(i as u32 + 1 + shift, v.clone());
            }
            values.push(v);
        }
        let n = c.count(m.locals[0].ty);
        self.contracts = c.signatures().iter().map(|(s, of)| self.spots().contract(s, *of, &values, n)).collect();
        state
    }

    /// How a place is reached from its local.
    fn route(&self, p: &Place) -> Rc<Route> {
        if let Some(r) = self.routes.borrow().get(p) {
            return r.clone();
        }
        let (key, skip) = self.key(p);
        let mut out = self.follow(self.key_type(key), &p.steps[skip..]);
        out.key = key;
        out.through.iter_mut().for_each(|t| t.0 += skip);
        if let Some((step @ Proj::Deref, _)) = p.steps.first().filter(|_| skip > 0) {
            // The borrow of the closure itself.
            out.through.insert(0, (0, self.c.through(self.c.mir.locals[1].ty, step).expect("a borrow"), None));
        }
        let out = Rc::new(out);
        self.routes.borrow_mut().insert(p.clone(), out.clone());
        out
    }
    /// How the parts of something are reached that has this type.
    fn follow(&self, t: Ty, steps: &[(Proj, Ty)]) -> Route {
        let c = self.c;
        let reads = self.spots();
        let writes = Spots { writing: true, ..self.spots() };
        let mut out = Route::default();
        let mut read: Value = (0..c.count(t)).map(Set::one).collect();
        let mut write = read.clone();
        let mut variant = 0;
        let mut before = t;
        for (i, (step, next)) in steps.iter().enumerate() {
            let last = std::mem::replace(&mut before, *next);
            if let Proj::Variant(v) = step {
                variant = *v;
                continue;
            }
            let how = c.through(last, step);
            let take = |v: &mut Value| if v.is_empty() { Set::default() } else { v.remove(0) };
            match how {
                Some(Through::Shared | Through::Exclusive) => {
                    take(&mut write);
                    out.through.push((i, how.expect("matched"), Some(take(&mut read))));
                }
                Some(Through::Raw) => {
                    read.clear();
                    write.clear();
                    out.through.push((i, Through::Raw, Some(Set::default())));
                }
                Some(Through::Owned) | None => {
                    if how.is_some() {
                        out.through.push((i, Through::Owned, Some(Set::default())));
                    }
                    let parts = |types: &[Ty]| {
                        let counts: Vec<usize> = types.iter().map(|t| c.count(*t)).collect();
                        let all: usize = counts.iter().sum();
                        counts.last().map(|n| all - n..all)
                    };
                    let part = match (&*c.kind(last), step) {
                        // What is in a box is its first argument.
                        (TyKind::Adt(d, args), Proj::Deref) => {
                            let own = (c.cx.is_ref_type(*d)) as usize;
                            let lent = c.cx.generics(*d).params[0].reference;
                            args[0].ty().filter(|_| lent).map(|t| own..own + c.count(t))
                        }
                        (TyKind::Tuple(e), Proj::Field(k)) => parts(&e[..=*k as usize]),
                        (TyKind::Closure(x, args), Proj::Field(k)) => {
                            let captures = c.cx.closures.borrow()[*x as usize].captures.clone();
                            parts(&captures[..=*k as usize].iter().map(|t| c.cx.types.subst(*t, args)).collect::<Vec<_>>())
                        }
                        (TyKind::Adt(d, args), Proj::Field(k)) => {
                            if !read.is_empty() {
                                read = reads.field(*d, args, variant, *k, &read);
                                write = writes.field(*d, args, variant, *k, &write);
                            }
                            Some(0..read.len())
                        }
                        _ => Some(0..read.len()),
                    };
                    let cut = |v: &Value| part.clone().and_then(|r| v.get(r)).map(<[Set]>::to_vec).unwrap_or_default();
                    (read, write) = (cut(&read), cut(&write));
                }
            }
            let n = c.count(c.after(last, variant, step));
            variant = 0;
            (read, write) = (fit(read, n), fit(write, n));
        }
        out.read = read;
        out.write = write;
        out
    }

    /// Follows a place: what it goes through on the way, and what its value depends on.
    fn walk(&self, state: &State, p: &Place) -> Walk {
        let r = self.route(p);
        let none = Vec::new();
        let v = state.get(&r.key).unwrap_or(&none);
        let of = |spots: &Set| {
            let mut out = Set::default();
            spots.iter().filter_map(|k| v.get(k)).for_each(|s| { out.add(s); });
            out
        };
        let through = r.through.iter().map(|(i, how, spots)| {
            let set = spots.as_ref().map_or_else(|| state.get(&1).map(|own| all(own)).unwrap_or_default(), of);
            (*i, *how, set)
        });
        // Something of the compiler's own can hold what its type does not show.
        let whole = p.steps.len() == self.key(p).1;
        Walk { through: through.collect(), value: if whole { v.clone() } else { r.read.iter().map(of).collect() } }
    }

    fn operand(&self, state: &State, o: &Operand) -> Value {
        match o {
            Operand::Copy(p) | Operand::Move(p) => self.walk(state, p).value,
            Operand::Const(..) => Vec::new(),
        }
    }
    fn type_of(&self, o: &Operand) -> Ty {
        match o {
            Operand::Copy(p) | Operand::Move(p) => p.ty(self.c.mir),
            Operand::Const(_, t) => *t,
        }
    }

    /// What a borrow of a place depends on: its own loan, and what the borrows on the way depend on.
    fn borrowed(&mut self, state: &State, p: &Place, own: usize) -> Value {
        let w = self.walk(state, p);
        // An array without elements holds nothing that could end.
        let nothing = matches!(&*self.c.kind(p.ty(self.c.mir)), TyKind::Array(_, Const::Value(0)));
        let mut first = if nothing { Set::default() } else { Set::one(own) };
        for (_, how, s) in w.through.iter().rev() {
            match how {
                Through::Owned => {}
                Through::Raw => break,
                Through::Shared => {
                    first.add(s);
                    break;
                }
                Through::Exclusive => {
                    first.add(s);
                }
            }
        }
        if let Origin::Loan(l) = self.origins[own] {
            self.loans[l].via.add(&first);
        }
        let n = self.c.count(p.ty(self.c.mir));
        if n == 0 {
            // Something of the compiler's own, which holds pointers.
            first.add(&all(&w.value));
        }
        let mut out = vec![first];
        out.extend(fit(w.value, n));
        out
    }

    /// Follows a statement. With what is live before it and after it, its accesses are checked.
    fn stmt(&mut self, state: &mut State, b: Bb, i: usize, live: Option<&[Set]>) {
        let m = self.c.mir;
        let s = &m.blocks[b as usize].stmts[i];
        let at = (b, i);
        if let Some(live) = live {
            self.accesses(state, live, s, at);
        }
        match &s.kind {
            StmtKind::Assign(to, r) => {
                let own = self.made.get(&at).copied();
                let v = match r {
                    Rvalue::Ref(_, p) | Rvalue::Address(p) => self.borrowed(state, p, own.expect("numbered")),
                    Rvalue::Reborrow(p) => self.borrowed(state, &self.content(p), own.expect("numbered")),
                    Rvalue::Dyn(o, _) => {
                        // The borrow stays what it is, and everything behind it is hidden.
                        let mut v = self.operand(state, o);
                        let rest = if v.is_empty() { Vec::new() } else { v.split_off(1) };
                        v.extend((!rest.is_empty()).then(|| all(&rest)));
                        v
                    }
                    Rvalue::Use(o) | Rvalue::Convert(_, o) | Rvalue::Callable(o, _) | Rvalue::ViewPtr(o) | Rvalue::View(o, _) | Rvalue::Offset(o, _) => self.operand(state, o),
                    Rvalue::New(variant, parts) => self.together(state, to.ty(m), *variant, parts),
                    Rvalue::Array(parts) => self.elements(state, parts),
                    Rvalue::Repeat(o, _) => self.operand(state, o),
                    _ => Vec::new(),
                };
                if let (Rvalue::New(_, parts), TyKind::Closure(k, _)) = (r, &*self.c.kind(to.ty(m))) {
                    self.capture(state, *k, parts, s.pos);
                }
                Mir::reads(r).into_iter().for_each(|o| self.leave(state, o));
                self.assign(state, to, v, s.pos);
                // The value is complete before the place is written, so what only the value needed is
                // over by then.
                if let Some(live) = live {
                    self.access(state, &live[1], to, Access::Write, s.pos, at);
                }
            }
            StmtKind::Watch(l, _) => {
                let own = self.made[&at];
                state.insert(*l, vec![Set::one(own)]);
            }
            StmtKind::End(l) => {
                state.remove(l);
            }
            _ => {}
        }
    }
    /// What has been moved away or destroyed depends on nothing any more.
    fn leave(&self, state: &mut State, o: &Operand) {
        if let Operand::Move(p) = o {
            let (key, skip) = self.key(p);
            if p.steps.len() == skip {
                state.remove(&key);
            }
        }
    }
    /// What a tuple, a struct, a variant or a closure depends on, from its parts.
    fn together(&self, state: &State, t: Ty, variant: u32, parts: &[(u32, Operand)]) -> Value {
        let c = self.c;
        let mut out = vec![Set::default(); c.count(t)];
        for (k, o) in parts {
            let v = self.operand(state, o);
            if v.iter().all(Set::is_empty) {
                continue;
            }
            let ty = c.after(t, variant, &Proj::Field(*k));
            if c.count(ty) == 0 {
                // A pointer that the compiler made. Its type does not show what it points into.
                out.resize(out.len().max(1), Set::default());
                out[0].add(&all(&v));
                continue;
            }
            self.lift(t, &[(Proj::Variant(variant), t), (Proj::Field(*k), ty)], &fit(v, c.count(ty)), &mut out);
        }
        out
    }
    /// The elements of an array share what they depend on.
    fn elements(&self, state: &State, parts: &[Operand]) -> Value {
        let mut out = Vec::new();
        parts.iter().for_each(|o| { join(&mut out, &self.operand(state, o)); });
        out
    }
    /// Adds what a part depends on to what the whole does, which has the type `t`.
    fn lift(&self, t: Ty, steps: &[(Proj, Ty)], v: &[Set], whole: &mut Value) {
        for (set, spots) in v.iter().zip(&self.follow(t, steps).write) {
            for k in spots.iter() {
                if let Some(x) = whole.get_mut(k) {
                    x.add(set);
                }
            }
        }
    }

    /// The end of a block: the state for each successor.
    fn term(&mut self, state: &mut State, b: Bb, live: Option<&Set>) -> Vec<(Bb, State)> {
        let m = self.c.mir;
        let block = &m.blocks[b as usize];
        if let Some(live) = live {
            self.accesses_at_end(state, live, b);
        }
        if let Term::Drop(p, _) = &block.term {
            self.leave(state, &Operand::Move(p.clone()));
        }
        let Term::Call(call) = &block.term else {
            return block.term.successors().into_iter().map(|s| (s, state.clone())).collect();
        };
        let result = self.call(state, call, block.pos);
        call.args.iter().for_each(|o| self.leave(state, o));
        // An error outlives the call, so it borrows nothing (ERR-1).
        let ways = call.next.map(|b| (b, &call.dest, result)).into_iter().chain(call.fail.as_ref().map(|(p, b)| (*b, p, Vec::new())));
        let mut out = Vec::new();
        for (next, to, value) in ways {
            let mut after = state.clone();
            self.assign(&mut after, to, value, block.pos);
            if live.is_some() {
                let live = self.needed[next as usize].clone();
                self.access(&after, &live, to, Access::Write, block.pos, (b, block.stmts.len()));
            }
            out.push((next, after));
        }
        out
    }

    /// Gives a place a new value.
    fn assign(&mut self, state: &mut State, to: &Place, mut v: Value, pos: Pos) {
        let c = self.c;
        // A loan of what the old value led to says nothing about what the new one leads to.
        if !to.steps.iter().any(|s| matches!(s.0, Proj::Index(_))) {
            let old: Vec<usize> = (0..self.origins.len())
                .filter(|i| match self.origins[*i] {
                    Origin::Loan(l) => {
                        let p = &self.loans[l].place;
                        p.local == to.local && p.steps.len() > to.steps.len() && p.steps[..to.steps.len()] == to.steps[..] && {
                            let mut rest = c.steps(p).skip(to.steps.len());
                            rest.any(|(t, s)| matches!(c.through(t, s), Some(Through::Shared | Through::Exclusive)))
                        }
                    }
                    _ => false,
                })
                .collect();
            if !old.is_empty() {
                for value in state.values_mut().chain([&mut v]) {
                    value.iter_mut().for_each(|s| old.iter().for_each(|i| s.remove(*i)));
                }
            }
        }
        let n = c.count(to.ty(c.mir));
        if to.steps.is_empty() {
            let decl = &c.mir.locals[to.local as usize];
            // Temporaries that the compiler makes can hold pointers into something borrowed.
            let v = if n == 0 && decl.name.is_none() && to.local != 0 { v } else { fit(v, n) };
            if to.local == 0 {
                self.result(&v, pos);
            }
            if v.iter().all(Set::is_empty) { state.remove(&to.local) } else { state.insert(to.local, v) };
            return;
        }
        if self.is_static(to, &v, pos) {
            return;
        }
        let v = fit(v, n);
        if v.iter().all(Set::is_empty) {
            return;
        }
        // Behind borrows, what these were made from changes too (MEM-24).
        for (at, how, set) in self.walk(state, to).through.iter().rev() {
            match how {
                Through::Owned => {}
                Through::Shared | Through::Raw => break,
                Through::Exclusive => {
                    let t = c.cx.types.plain(to.steps[*at].1);
                    let mut whole = vec![Set::default(); c.count(t)];
                    self.lift(t, &to.steps[at + 1..], &v, &mut whole);
                    let pointer = Place { local: to.local, steps: to.steps[..*at].to_vec() };
                    self.store(state, &pointer, set, &Item { ty: Some(t), spots: c.spots(t), value: whole, given: false }, true, pos);
                }
            }
        }
        if to.local == 0 {
            let t = c.mir.locals[0].ty;
            let mut whole = vec![Set::default(); c.count(t)];
            self.lift(t, &to.steps, &v, &mut whole);
            self.result(&whole, pos);
        }
        let route = self.route(to);
        self.change(state, route.key, v.iter().zip(&route.write));
    }
    /// Adds to what the parts of a local depend on: each set, to the spots of the local that it is for.
    fn change<'s>(&self, state: &mut State, key: Key, new: impl Iterator<Item = (&'s Set, &'s Set)>) {
        let n = self.c.count(self.key_type(key));
        if n == 0 {
            return;
        }
        let v = state.entry(key).or_default();
        *v = fit(std::mem::take(v), n);
        for (set, spots) in new {
            spots.iter().for_each(|k| { v[k].add(set); });
        }
    }

    /// Stores something through a borrow that depends on `into`: every place that the borrow can have been made
    /// from has it afterwards. `known` is false if somebody else stores it who knows more about types.
    fn store(&mut self, state: &mut State, pointer: &Place, into: &Set, item: &Item, known: bool, pos: Pos) {
        for e in into.iter().collect::<Vec<_>>() {
            match self.origins[e].clone() {
                Origin::Loan(l) if !self.loans[l].exclusive => {}
                Origin::Loan(l) => {
                    let place = self.loans[l].place.clone();
                    let leads = |x: &usize| item.given && self.leads_to(*x, l, &mut Vec::new());
                    let value: Value = item.value.iter().map(|s| s.iter().filter(|x| !leads(x)).collect()).collect();
                    if self.is_static(&place, &value, pos) {
                        continue;
                    }
                    let t = self.c.cx.types.plain(place.ty(self.c.mir));
                    let route = self.route(&place);
                    let pairs = self.pairs(item, t);
                    let spots = self.c.spots(t);
                    let new: Vec<(Set, usize)> = pairs
                        .iter()
                        .map(|(from, to)| {
                            let open = spots.get(*to).filter(|s| s.kind == Kind::Open).map(|s| s.ty);
                            (value[*from].iter().filter(|x| !self.is_shut_for(open, *x, place.local.wrapping_sub(1), known)).collect(), *to)
                        })
                        .collect();
                    self.change(state, route.key, new.iter().filter_map(|(set, to)| Some((set, route.write.get(*to)?))));
                }
                Origin::Param(i, k, _) => self.allowed(i, k as usize, pointer, item, known, pos),
                Origin::Capture(i, k, _) => self.captured(i, k as usize, pointer, item, known, pos),
            }
        }
    }
    /// Whether a place is part of a `static` value, or behind one. That can hold only what is `static` too, so it refuses
    /// everything else (MEM-24). A value without a name is not seen again, and may hold anything.
    fn is_static(&mut self, place: &Place, value: &[Set], pos: Pos) -> bool {
        let c = self.c;
        let decl = &c.mir.locals[place.local as usize];
        // A type inside of that of the variable can say `static` too. Then the variable has no spots for what is there.
        let within = || {
            let r = self.route(place);
            let mut seen = decl.name.is_some();
            for (_, how, spots) in &r.through {
                match how {
                    Through::Raw => return false,
                    Through::Owned => {}
                    Through::Shared | Through::Exclusive if spots.as_ref().is_some_and(Set::is_empty) => return seen,
                    Through::Shared | Through::Exclusive => seen = true,
                }
            }
            seen && c.count(place.ty(c.mir)) > 0 && r.read.iter().all(Set::is_empty)
        };
        if !decl.lasts && !within() {
            return false;
        }
        let Some(x) = all(value).iter().next() else { return true };
        if self.speaks && self.reported.insert((usize::MAX, pos)) {
            let what = match &self.origins[x] {
                Origin::Loan(l) => format!("a borrow of {}, made at {}", c.quoted(&self.loans[*l].place), c.at(self.loans[*l].pos)),
                Origin::Param(i, spot, _) => format!("something that borrows from `{}`", self.source_name(*i, *spot).0),
                Origin::Capture(..) => "something that this closure has captured".into(),
            };
            let hint = "what is stored behind a `static` value has to be `static` as well, because the value may be used for as long as the program runs";
            c.report("MEM-24", pos, format!("this stores {what}, in {}, which belongs to a `static` value", c.quoted(place)), Some(hint.into()));
        }
        true
    }
    /// Whether a source is a loan of a place, or of something through which the place was reached.
    fn leads_to(&self, x: usize, l: usize, seen: &mut Vec<usize>) -> bool {
        let Origin::Loan(k) = self.origins[x] else { return false };
        if k == l {
            return true;
        }
        if seen.contains(&k) || !self.loans[k].exclusive {
            return false;
        }
        seen.push(k);
        self.loans[k].via.iter().any(|x| self.leads_to(x, l, seen))
    }
    /// Where the parts of something can be in a place of this type.
    fn pairs(&self, item: &Item, t: Ty) -> Vec<(usize, usize)> {
        let spots = self.c.spots(t);
        if item.ty == Some(t) { (0..spots.len()).map(|k| (k, k)).collect() } else { self.spots().spread(&item.spots, &spots, item.ty.is_some(), |_| true) }
    }
    /// Whether something can really have been stored through this spot. Nobody who does not know a type can store
    /// something through what a value of it holds, unless a bound says how.
    fn leads(&self, s: &Spot, known: bool) -> bool {
        self.c.leads(s) || s.kind == Kind::Open && !s.fixed && (!known && !self.only_called(s.ty) || !self.c.known.made.of(s.ty).is_empty())
    }
    /// Whether all that anybody can do with a value of a type parameter is to call it. A closure stores nothing that it is
    /// given in what it has captured, so nothing gets into it that way.
    fn only_called(&self, t: Ty) -> bool {
        let cx = self.c.cx;
        let bounds = |p: &Pred| match p {
            Pred::Call(x, ..) => (*x == t).then_some(true),
            Pred::Trait(r) => (r.args[0] == Arg::Ty(t)).then(|| cx.def(r.def).members.is_empty() || cx.is_lang(r.def, "Clone")),
            Pred::Ref(_) | Pred::Equal(..) => None,
        };
        let env = &self.c.known.env;
        env.iter().any(|p| matches!(p, Pred::Call(x, ..) if *x == t)) && env.iter().filter_map(bounds).all(|b| b)
    }

    /// Whether nothing with this source can get into a value of a type parameter: nobody who does not know the type makes
    /// one of it, so only other values of that type can come there, and none of them has this source. `into` is the parameter or
    /// the capture that has the value.
    fn is_shut_for(&self, t: Option<Ty>, x: usize, into: u32, known: bool) -> bool {
        let Some(t) = t.filter(|t| !known && self.only_called(*t) && self.c.known.made.of(*t).is_empty()) else { return false };
        let others = |of: Ty, itself: bool| self.c.spots(of).iter().filter(|s| s.kind == Kind::Open && s.ty == t).count() > itself as usize;
        match self.origins[x] {
            Origin::Loan(_) => true,
            Origin::Param(i, ..) => {
                let own = self.c.known.closure.is_some() as u32;
                i >= own && !others(self.c.known.params[(i - own) as usize], i == into)
            }
            Origin::Capture(from, ..) => !others(self.key_type(self.c.mir.locals.len() as u32 + from), from == into),
        }
    }

    /// What may be stored behind a parameter: what is there already, and what its clause names (MEM-24).
    fn allowed(&mut self, param: u32, spot: usize, pointer: &Place, item: &Item, known: bool, pos: Pos) {
        let c = self.c;
        let own = c.known.closure.is_some() as u32;
        let mut wrong = Vec::new();
        if param < own {
            // What the closure holds may move around inside it.
            wrong.extend(all(&item.value).iter().filter(|x| !matches!(self.origins[*x], Origin::Capture(..)) && !self.lasts(*x, pointer)));
        } else {
            let i = (param - own) as usize;
            let spots = c.spots(c.known.params[i]);
            if !self.leads(&spots[spot], known) {
                return;
            }
            let open = spots[spot].kind == Kind::Open;
            let inner = c.referent(spots[spot].ty).filter(|_| spots[spot].kind == Kind::Exclusive).map(|t| c.cx.types.plain(t));
            let pairs = if inner.is_some() && inner == item.ty {
                (0..item.spots.len()).map(|k| (k, spot + 1 + k)).collect()
            } else {
                let may = |k: usize| if open { k == spot } else { spots[k].behind || k == spot && spots[k].kind != Kind::Exclusive };
                self.spots().spread(&item.spots, &spots, item.ty.is_some() && !open, may)
            };
            let around = Checker::around(&spots, spot);
            let leads = |k: usize| item.given && (k == spot || around.contains(&k)) && spots[k].kind == Kind::Exclusive;
            let itself = |x: &usize| matches!(self.origins[*x], Origin::Param(i, k, _) if i == param && leads(k as usize));
            for (from, to) in pairs {
                let into = (spots[to].kind == Kind::Open).then_some(spots[to].ty);
                for x in item.value[from].iter().filter(|x| !wrong.contains(x) && !itself(x) && !self.is_shut_for(into, *x, param, known)).collect::<Vec<_>>() {
                    let fine = match &self.origins[x] {
                        Origin::Loan(_) => self.lasts(x, pointer),
                        Origin::Param(..) => self.contracts.iter().all(|k| {
                            let s = if open { &k.through[i][to] } else { &k.params[i][to] };
                            s.has(x) || s.has(self.mixed[x])
                        }),
                        Origin::Capture(..) => false,
                    };
                    if !fine {
                        wrong.push(x);
                    }
                }
            }
        }
        wrong.into_iter().for_each(|x| self.refuse_store(pointer, x, pos));
    }
    /// Whether a loan is of something that is there after the function has ended. A borrow of the storage in which it is kept
    /// would make that refer to itself.
    fn lasts(&self, x: usize, pointer: &Place) -> bool {
        let Origin::Loan(l) = self.origins[x] else { return false };
        !self.within(l, pointer) && !self.c.is_owned(&self.loans[l].place)
    }
    /// Whether a loan is of something that is reached through `pointer`.
    fn within(&self, l: usize, pointer: &Place) -> bool {
        let place = &self.loans[l].place;
        place.local == pointer.local && place.steps.len() > pointer.steps.len() && place.steps[..pointer.steps.len()] == pointer.steps[..]
    }
    /// Something is stored behind a capture. Whoever makes the closure has to know.
    fn captured(&mut self, into: u32, spot: usize, pointer: &Place, item: &Item, known: bool, pos: Pos) {
        let c = self.c;
        let t = self.key_type(c.mir.locals.len() as u32 + into);
        if !self.leads(&c.spots(t)[spot], known) {
            return;
        }
        // Where each part of it goes. What goes back to where it was changes nothing.
        let spots = c.spots(t);
        let open = spots[spot].kind == Kind::Open;
        let inner = c.referent(spots[spot].ty).filter(|_| spots[spot].kind == Kind::Exclusive).map(|t| c.cx.types.plain(t));
        let stays = |x: usize| {
            let Origin::Capture(from, k, _) = self.origins[x] else { return false };
            from == into && if inner.is_some() && inner == item.ty {
                item.value.iter().enumerate().all(|(i, s)| !s.has(x) || spot + 1 + i == k as usize)
            } else {
                open && k as usize == spot || item.given && k as usize == spot && spots[spot].kind == Kind::Exclusive
            }
        };
        for x in all(&item.value).iter().filter(|x| !stays(*x) && !self.is_shut_for(inner, *x, into, known)).collect::<Vec<_>>() {
            match self.origins[x] {
                Origin::Capture(from, k, _) => self.stores.push((into, from, k)),
                _ if self.lasts(x, pointer) => {}
                _ => self.refuse_store(pointer, x, pos),
            }
        }
    }
    /// The name of a parameter, with a `*` in front if this is about what it refers to.
    fn source_name(&self, i: u32, spot: u32) -> (String, &'static str) {
        let c = self.c;
        let own = c.known.closure.is_some() as u32;
        let borrow = i >= own && c.referent(c.known.params[(i - own) as usize]).is_some();
        (c.local_name(i + 1).unwrap_or("a parameter").to_string(), if spot > 0 && borrow { "*" } else { "" })
    }
    fn refuse_store(&mut self, pointer: &Place, x: usize, pos: Pos) {
        let c = self.c;
        if !self.speaks || !self.reported.insert((usize::MAX, pos)) {
            return;
        }
        let into = c.quoted(pointer);
        if let Origin::Loan(l) = &self.origins[x]
            && self.within(*l, pointer)
        {
            let (place, at) = (c.quoted(&self.loans[*l].place), c.at(self.loans[*l].pos));
            let hint = "nothing can keep a borrow of itself: keep an index or a copy instead";
            return c.report("MEM-24", pos, format!("this stores a borrow of {place}, made at {at}, in what {into} refers to, which would then borrow from itself"), Some(hint.into()));
        }
        let (what, hint) = match &self.origins[x] {
            Origin::Loan(l) => {
                let place = &self.loans[*l].place;
                (format!("a borrow of {}, made at {}", c.quoted(place), c.at(self.loans[*l].pos)), None)
            }
            Origin::Param(i, spot, _) => {
                let (name, star) = self.source_name(*i, *spot);
                let target = c.local_name(pointer.local).map_or("the parameter that it goes into".to_string(), |x| format!("the parameter `{x}`"));
                let hint = if c.known.closure.is_some() { "a closure can store what it has captured, and a function can name what it stores in a clause".to_string() } else { format!("add the clause `in {star}{name}` to {target}, so that callers know") };
                (format!("something that borrows from `{name}`"), Some(hint))
            }
            Origin::Capture(..) => ("something that this closure has captured".into(), None),
        };
        c.report("MEM-24", pos, format!("this stores {what}, behind {into}, and the signature does not say so"), hint);
    }

    /// A closure that changes what it has captured may store other captures there.
    fn capture(&mut self, state: &mut State, k: u32, parts: &[(u32, Operand)], pos: Pos) {
        let c = self.c;
        for (into, from, spot) in self.flows.get(k as usize).cloned().unwrap_or_default() {
            let part = |i: u32| parts.iter().find(|p| p.0 == i).map(|p| &p.1);
            let (Some(to), Some(source)) = (part(into), part(from)) else { continue };
            let (Operand::Copy(p) | Operand::Move(p)) = to else { continue };
            let new = self.operand(state, source).get(spot as usize).map(|s| self.spots().mix(s)).unwrap_or_default();
            let spots = c.spots(self.type_of(to));
            let target = fit(self.operand(state, to), spots.len());
            let item = Item { ty: None, value: vec![new; spots.len()], spots: spots.clone(), given: false };
            for (_, set) in spots.iter().zip(&target).filter(|x| self.leads(x.0, false)).map(|x| (x.0, x.1.clone())).collect::<Vec<_>>() {
                self.store(state, p, &set, &item, false, pos);
            }
        }
    }

    // ---- calls ----

    /// Follows a call. Returns what the result depends on.
    fn call(&mut self, state: &mut State, call: &Call, pos: Pos) -> Value {
        let c = self.c;
        let types: Vec<Ty> = call.args.iter().map(|a| self.type_of(a)).collect();
        let values: Vec<Value> = call.args.iter().zip(&types).map(|(a, t)| fit(self.operand(state, a), c.count(*t))).collect();
        let out = self.spots().call(call, &types, &values, c.count(call.dest.ty(c.mir)));
        for (i, stored) in out.stored.into_iter().enumerate() {
            let (Some(Stored { ways, value, .. }), Operand::Copy(p) | Operand::Move(p)) = (stored, &call.args[i]) else { continue };
            let spots = c.spots(types[i]);
            // Where the argument's own type says `static`, it has fewer parts than the parameter. It has been given away then:
            // what is stored there is seen by nobody else, and what is only lent comes to `store`.
            for (w, hidden) in ways.into_iter().filter(|(w, _)| *w < spots.len()) {
                let inner = c.referent(spots[w].ty).filter(|_| spots[w].kind == Kind::Exclusive).map(|t| c.cx.types.plain(t));
                let item = match inner {
                    // Nobody knows what is behind a trait object.
                    Some(t) => Item { ty: (!is_object(c.cx, t)).then_some(t), spots: c.spots(t), value: fit(value.get(w + 1..).unwrap_or_default().to_vec(), c.count(t)), given: true },
                    None => Item { ty: None, spots: spots.clone(), value: value.clone(), given: true },
                };
                if !item.value.iter().all(Set::is_empty) {
                    self.store(state, p, &values[i][w], &item, !hidden, pos);
                }
            }
        }
        out.result
    }

    /// The result of the function: it may depend on what its clause names, and on nothing else
    /// (MEM-19).
    fn result(&mut self, v: &Value, pos: Pos) {
        if !self.speaks {
            return;
        }
        let c = self.c;
        let own = c.known.closure.is_some() as u32;
        let clause = c.known.clauses.ret.clone();
        for (part, x) in v.iter().enumerate().flat_map(|(k, s)| s.iter().map(move |x| (k, x))).collect::<Vec<_>>() {
            let (i, spot) = match self.origins[x] {
                Origin::Loan(_) => continue, // reported where the local ends, if it does
                Origin::Param(i, ..) if i < own => {
                    if self.reported.insert((usize::MAX, pos)) {
                        c.report("MEM-25", pos, "the result of a closure cannot borrow from what the closure holds", Some("return a copy, or take what is borrowed as a parameter and name it: `in x`".into()));
                    }
                    continue;
                }
                Origin::Capture(..) => {
                    if self.reported.insert((usize::MAX, pos)) {
                        c.report("MEM-25", pos, "the result of a closure cannot borrow from what the closure has captured", Some("take it as a parameter and name it: `in x`".into()));
                    }
                    continue;
                }
                Origin::Param(i, spot, _) => (i, spot),
            };
            let named = clause.as_ref().is_some_and(|l| l.iter().any(|(n, behind)| n + own == i && (!behind || spot > 0)));
            let broken = self.contracts.iter().find(|k| !k.result.get(part).is_some_and(|s| s.has(x) || s.has(self.mixed[x])));
            if named && broken.is_none() || !self.reported.insert((usize::MAX, pos)) {
                continue;
            }
            let (name, star) = self.source_name(i, spot);
            if named {
                let (message, hint) = match broken.and_then(|k| k.of) {
                    Some(m) => (
                        format!("this moves what one part of `{name}` borrows to another part of the result, and whoever calls `{}` through the trait relies on its place", c.cx.def(m).name),
                        "keep each borrow in the part where it was",
                    ),
                    None => (
                        format!("a value of a type parameter in this result comes from `{name}` in a way that the signature does not show"),
                        "take the function that makes such values as a parameter with a bound, as in `F: Fn(T) -> T`",
                    ),
                };
                c.report("MEM-19", pos, message, Some(hint.into()));
                continue;
            }
            let says = match &clause {
                None => "the signature does not say so".to_string(),
                Some(l) => {
                    let names: Vec<String> = l.iter().map(|(n, behind)| format!("{}{}", if *behind { "*" } else { "" }, c.local_name(n + own + 1).unwrap_or("_"))).collect();
                    let list = if let [one] = &names[..] { one.clone() } else { format!("[{}]", names.join(", ")) };
                    format!("the signature says `in {list}`")
                }
            };
            let hint = if clause.as_ref().is_some_and(|l| l.iter().any(|(n, behind)| c.local_name(n + own + 1) == Some(&name) && *behind)) {
                format!("`in *{name}` covers what `{name}` refers to borrows itself; a new borrow of what it refers to is `in {name}`")
            } else {
                format!("name it: `in {star}{name}`, with everything else in brackets")
            };
            c.report("MEM-19", pos, format!("this returns something that borrows from `{name}`, and {says}"), Some(hint));
        }
    }

    // ---- accesses ----

    /// What a statement does with its operands, given what is needed before it and after it.
    fn accesses(&mut self, state: &State, needs: &[Set], s: &Stmt, at: (Bb, usize)) {
        let pos = s.pos;
        let live = &needs[0];
        match &s.kind {
            StmtKind::Assign(to, r) => {
                let mut after = needs[1].clone();
                if to.steps.is_empty() {
                    after.remove(to.local as usize);
                } else {
                    self.mentions(&s.kind, &mut |l, used| if used && l == self.key(to).0 { after.insert(l as usize) });
                }
                self.reads(state, after, &Mir::reads(r), pos, at);
                match r {
                    Rvalue::Ref(true, p) => self.access(state, live, p, Access::BorrowExclusive, pos, at),
                    Rvalue::Reborrow(p) => self.access(state, live, &self.content(p), Access::BorrowExclusive, pos, at),
                    Rvalue::Ref(false, p) | Rvalue::Address(p) => self.access(state, live, p, Access::Borrow, pos, at),
                    Rvalue::Variant(p) => self.access(state, live, p, Access::Read, pos, at),
                    _ => {}
                }
            }
            StmtKind::End(l) => self.access(state, live, &Place::of(*l), Access::End, pos, at),
            other => other.operands().into_iter().for_each(|o| self.read(state, live, o, pos, at)),
        }
    }
    fn accesses_at_end(&mut self, state: &State, live: &Set, b: Bb) {
        let block = &self.c.mir.blocks[b as usize];
        let (pos, at) = (block.pos, (b, block.stmts.len()));
        match &block.term {
            Term::Switch(o, ..) | Term::Trap(Trap::Message(o)) => self.read(state, live, o, pos, at),
            Term::Call(c) => {
                // The function that a pointer leads to is read last.
                let callee = if let Callee::Pointer(o, _) | Callee::Callable(o, _) = &c.callee { Some(o) } else { None };
                let list: Vec<&Operand> = c.args.iter().chain(callee).collect();
                let mut after = Set::default();
                block.term.successors().iter().for_each(|s| { after.add(&self.needed[*s as usize]); });
                for to in std::iter::once(&c.dest).chain(c.fail.as_ref().map(|f| &f.0)) {
                    if to.steps.is_empty() {
                        after.remove(to.local as usize);
                    } else if live.has(self.key(to).0 as usize) {
                        after.insert(self.key(to).0 as usize);
                    }
                }
                self.reads(state, after, &list, pos, at);
            }
            Term::Drop(p, _) => self.access(state, live, p, Access::Drop, pos, at),
            _ => {}
        }
    }
    /// The operands of one operation are read one after the other. What has been read counts as a value of its own, and not
    /// as the place that it came from.
    fn reads(&mut self, state: &State, after: Set, list: &[&Operand], pos: Pos, at: (Bb, usize)) {
        let mut taken: Vec<(Key, Set)> = Vec::new();
        for (i, o) in list.iter().enumerate() {
            let mut live = after.clone();
            for o in &list[i..] {
                self.mentions(&StmtKind::Assert((*o).clone(), Trap::Assert), &mut |l, _| live.insert(l as usize));
            }
            if let Operand::Copy(p) | Operand::Move(p) = o {
                let how = if matches!(o, Operand::Move(_)) { Access::Move } else { Access::Read };
                self.access_with(state, &live, &taken, p, how, pos, at);
                taken.push((self.key(p).0, all(&self.operand(state, o))));
            }
        }
    }
    fn read(&mut self, state: &State, live: &Set, o: &Operand, pos: Pos, at: (Bb, usize)) {
        match o {
            Operand::Copy(p) => self.access(state, live, p, Access::Read, pos, at),
            Operand::Move(p) => self.access(state, live, p, Access::Move, pos, at),
            Operand::Const(..) => {}
        }
    }

    fn access(&mut self, state: &State, live: &Set, p: &Place, how: Access, pos: Pos, at: (Bb, usize)) {
        self.access_with(state, live, &[], p, how, pos, at);
    }
    /// The types say this already. It is asked again here, where every borrow comes by, because nothing else would notice it.
    fn is_behind_shared(&self, p: &Place) -> bool {
        (1..=p.steps.len()).any(|n| {
            let from = self.c.cx.types.kind(self.c.cx.types.plain(p.ty_before(self.c.mir, n)));
            let step = &p.steps[p.steps.len() - n].0;
            matches!((step, &*from), (Proj::Deref, TyKind::Ref(_)) | (Proj::Index(_), TyKind::Span(_)))
        })
    }
    /// The same, where values have been taken out of places already.
    #[allow(clippy::too_many_arguments)]
    fn access_with(&mut self, state: &State, live: &Set, taken: &[(Key, Set)], p: &Place, how: Access, pos: Pos, at: (Bb, usize)) {
        let c = self.c;
        if matches!(how, Access::BorrowExclusive | Access::Write) && self.is_behind_shared(p) {
            c.report("MEM-10", pos, "this is behind a shared borrow, so it cannot be changed or borrowed exclusively", None);
            return;
        }
        let changes = !matches!(how, Access::Read | Access::Borrow);
        let mut held: BTreeMap<usize, Vec<Key>> = BTreeMap::new();
        let values = state.iter().filter(|(l, _)| live.has(**l as usize)).map(|(l, v)| (*l, all(v)));
        for (l, v) in values.chain(taken.iter().cloned()) {
            for x in v.iter() {
                if let Origin::Loan(i) = self.origins[x] {
                    held.entry(i).or_default().push(l);
                }
            }
        }
        for (i, holders) in held {
            let loan = &self.loans[i];
            if !(changes || loan.exclusive) || !self.conflict(&loan.place, p, how) {
                continue;
            }
            // A guard's own watch is not an access; and a loop comes to each element once.
            let once = |s: &(Proj, Ty)| matches!(s.0, Proj::Index(l) if c.mir.counters.contains(&l));
            if loan.at == at && loan.place.steps.iter().any(once) {
                continue;
            }
            self.refuse(i, p, how, pos, at, &holders);
        }
    }

    /// Whether an access to one place touches what a loan of another is about (MEM-14).
    fn conflict(&self, loan: &Place, p: &Place, how: Access) -> bool {
        if loan.local != p.local {
            return false;
        }
        let c = self.c;
        for (k, (a, b)) in loan.steps.iter().zip(&p.steps).enumerate() {
            match (&a.0, &b.0) {
                (Proj::Field(x), Proj::Field(y)) if x != y => {
                    let before = loan.ty_before(c.mir, loan.steps.len() - k);
                    return matches!(&*c.kind(before), TyKind::Adt(d, _) if c.cx.def(*d).kind == DefKind::Union);
                }
                (Proj::Variant(x), Proj::Variant(y)) if x != y => return false,
                _ => {}
            }
        }
        if loan.steps.len() <= p.steps.len() {
            return true;
        }
        // The access is to something around the borrowed place. What a pointer leads to stays when
        // the pointer goes.
        for (t, s) in c.steps(loan).skip(p.steps.len()) {
            match c.through(t, s) {
                Some(Through::Shared | Through::Raw) => return false,
                Some(Through::Exclusive) if matches!(how, Access::Write | Access::Drop | Access::End) => return false,
                Some(Through::Owned) if matches!(how, Access::Write | Access::End) => return false,
                _ => {}
            }
        }
        true
    }

    // ---- saying what is wrong ----

    fn refuse(&mut self, loan: usize, p: &Place, how: Access, pos: Pos, at: (Bb, usize), holders: &[Key]) {
        let c = self.c;
        let m = c.mir;
        let l = &self.loans[loan];
        let ends = how == Access::End || how == Access::Drop && {
            let Term::Drop(_, next) = &m.blocks[at.0 as usize].term else { unreachable!("a drop") };
            matches!(m.blocks[*next as usize].stmts.first(), Some(Stmt { kind: StmtKind::End(x), .. }) if *x == p.local)
        };
        let kind = if ends { Pos { module: pos.module, start: u32::MAX, end: p.local } } else { pos };
        if !self.reported.insert((loan, kind)) {
            return;
        }
        let (place, lent, made) = (c.quoted(p), c.quoted(&l.place), c.at(l.pos));
        let later = self.later(at, holders);
        let again = match later {
            Some(x) if x.start != pos.start => format!(", and that borrow is used again at {}", c.at(x)),
            Some(_) => ", and that borrow is used again in the next round of the loop".into(),
            None => String::new(),
        };
        if ends {
            let name = c.local_name(p.local);
            if holders.contains(&0) {
                let what = if name.is_some() { format!("{place}, which ends when the function returns") } else { "a value that ends with this statement".into() };
                return c.report("MEM-19", if name.is_some() { pos } else { l.pos }, format!("this returns a borrow of {what}"), Some("return a value that owns its data, or borrow from a parameter".into()));
            }
            if name.is_none() {
                let value = c.source(m.locals[p.local as usize].pos).map_or("a value".to_string(), |s| format!("the value of `{s}`"));
                return c.report("MEM-1", l.pos, format!("this borrows from {value}, which ends with the statement{again}"), Some("give the value a name first: `let v: .. = ..;`, and borrow from that".into()));
            }
            return c.report("MEM-11", l.pos, format!("{place} ends at {} while it is still borrowed here{again}", c.at(pos)), Some("declare it outside the block, so that it lives as long as the borrow".into()));
        }
        if l.watch {
            return c.report("MEM-12", pos, format!("a guard must not change {lent}, which the `match` is looking at"), None);
        }
        let verb = match how {
            Access::Read => "read",
            Access::Borrow => "borrowed",
            Access::BorrowExclusive => "borrowed exclusively",
            Access::Write => "assigned",
            Access::Move => "moved",
            Access::Drop | Access::End => "replaced",
        };
        let own = if place == lent { "it".to_string() } else { lent };
        let lent_how = if l.exclusive { "borrowed exclusively" } else { "borrowed" };
        let hint = match (l.exclusive, how) {
            (true, Access::Read | Access::Borrow) => "read what is needed before the exclusive borrow is made, or after its last use",
            (false, Access::BorrowExclusive) => "finish with the borrow first, or copy or clone out of it what is needed later",
            _ => "do this after the last use of the borrow",
        };
        let code = if l.exclusive { "MEM-13" } else { "MEM-12" };
        c.report(code, pos, format!("{place} cannot be {verb} here: {own} is {lent_how} at {made}{again}"), Some(hint.into()));
    }

    /// Where one of these locals is used next.
    fn later(&self, from: (Bb, usize), holders: &[Key]) -> Option<Pos> {
        let m = self.c.mir;
        let mut seen = HashSet::default();
        let mut work = VecDeque::from([(from.0, from.1 + 1)]);
        while let Some((b, start)) = work.pop_front() {
            let block = &m.blocks[b as usize];
            for i in start..=block.stmts.len() {
                let mut found = false;
                let mut look = |l: Key, used: bool| found |= used && holders.contains(&l);
                let pos = if i == block.stmts.len() {
                    self.mentions_at_end(b, &mut look);
                    block.pos
                } else {
                    self.mentions(&block.stmts[i].kind, &mut look);
                    block.stmts[i].pos
                };
                if found {
                    return Some(pos);
                }
            }
            if start <= block.stmts.len() || start == from.1 + 1 {
                for s in block.term.successors() {
                    if seen.insert(s) {
                        work.push_back((s, 0));
                    }
                }
            }
        }
        None
    }
}

/// What a place goes through, and what its value depends on.
struct Walk {
    /// The position of the step, how it leads on, and what the borrow depends on.
    through: Vec<(usize, Through, Set)>,
    value: Value,
}
