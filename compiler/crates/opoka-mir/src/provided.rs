//! Functions that no source declares: destruction, the traits of the types that the language has
//! built in, and the code that lets one kind of callable stand for another.

use crate::build::{Builder, Unsupported};
use crate::layout::Layouts;
use crate::mir::*;
use opoka_types::cx::{CallKind, DefKind};
use opoka_types::ty::*;
use std::rc::Rc;

pub fn make(layouts: &Layouts, inst: &Instance, name: String) -> Result<Mir, Unsupported> {
    let mut b = Builder::new(layouts, name, Vec::new(), Rc::default(), true, 0);
    b.mir.blocks[1].term = Term::Return;
    match inst {
        Instance::Drop(t) => b.destroy(*t),
        Instance::Provided(m, t, own) => b.trait_method(*m, *t, own),
        Instance::Call(t) => b.call_through(*t),
        Instance::Bare(c, args) => b.bare(*c, args),
        _ => unreachable!("the function has a source"),
    }
    b.goto(1);
    b.finish()
}

impl Builder<'_, '_, '_> {
    fn signature_of(&mut self, params: &[Ty], ret: Ty, fails: Option<Ty>) -> Vec<Place> {
        let ret = self.cx.types.plain(ret);
        self.local(ret, None);
        let out = params.iter().map(|t| { let t = self.cx.types.plain(*t); Place::of(self.local(t, None)) }).collect();
        self.mir.params = params.len();
        if let Some(e) = fails {
            self.mir.error = Some(self.local(e, None));
        }
        out
    }

    fn drop_place(&mut self, p: Place) {
        if self.needs_drop(p.ty(&self.mir)) {
            let next = self.block();
            self.end(Term::Drop(p, next));
            self.start(next);
        }
    }

    /// Destroys the value behind a pointer: its `Drop`, then its parts in the order in which they are
    /// declared (MEM-7).
    fn destroy(&mut self, t: Ty) {
        let pointer = self.mk(TyKind::PtrMut(t));
        let unit = self.unit();
        let p = self.signature_of(&[pointer], unit, None).remove(0);
        let value = p.then(Proj::Deref, t);
        if let Some(def) = self.cx.lang("Drop") {
            let r = TraitRef { def, args: vec![Arg::Ty(t)] };
            if self.cx.prove(&r, &[]).is_some() {
                let m = self.cx.def(def).members[0];
                let callee = self.method(&r, m, Vec::new());
                let borrow_ty = self.mk(TyKind::RefMut(t));
                let me = self.value(Rvalue::Ref(true, value.clone()), borrow_ty);
                self.call_value(callee, vec![me], unit);
            }
        }
        let count = |ty: &Self, n: usize| (0..n as u32).map(|i| (i, ty.field_ty(t, 0, i))).collect::<Vec<_>>();
        let fields = match &*self.kind(t) {
            TyKind::Tuple(e) => count(self, e.len()),
            TyKind::Closure(c, _) => { let n = self.cx.closures.borrow()[*c as usize].captures.len(); count(self, n) }
            TyKind::Adt(d, _) if self.cx.def(*d).kind == DefKind::Struct => { let n = self.cx.variants(*d)[0].fields.len(); count(self, n) }
            TyKind::Adt(d, _) if self.cx.def(*d).kind == DefKind::Enum => {
                self.each_variant(&value, *d, |b, v, i, n| {
                    for k in 0..n {
                        let ty = b.field_ty(t, i, k);
                        b.drop_place(v.then(Proj::Field(k), ty));
                    }
                });
                return;
            }
            TyKind::Array(e, Const::Value(n)) => {
                let (e, n) = (self.cx.types.plain(*e), *n);
                self.count_to(n, |b, i| b.drop_place(value.then(Proj::Index(i), e)));
                return;
            }
            _ => return,
        };
        for (i, ty) in fields {
            self.drop_place(value.then(Proj::Field(i), ty));
        }
    }

    /// Runs code for the variant that a place holds, with the place of its payload, its position and
    /// the number of its fields.
    fn each_variant(&mut self, value: &Place, d: DefId, mut each: impl FnMut(&mut Self, Place, u32, u32)) {
        let variants = self.cx.variants(d);
        let u32_ = self.cx.types.int(Int::U(32));
        let which = self.value(Rvalue::Variant(value.clone()), u32_);
        let done = self.block();
        let blocks: Vec<Bb> = variants.iter().map(|_| self.block()).collect();
        self.end(Term::Switch(which, blocks.iter().enumerate().map(|(i, b)| (i as u128, *b)).collect(), done));
        let t = value.ty(&self.mir);
        for (i, v) in variants.iter().enumerate() {
            self.start(blocks[i]);
            each(self, value.then(Proj::Variant(i as u32), t), i as u32, v.fields.len() as u32);
            self.goto(done);
        }
        self.start(done);
    }

    /// Makes the array that is the result, one element at a time. Until all are there, they are not a value, and only
    /// a pointer leads to them.
    fn elements(&mut self, array: Ty, element: Ty, n: u64, make: impl FnOnce(&mut Self, Local, Place)) {
        let pointer = self.mk(TyKind::PtrMut(array));
        let (room, p) = (self.temp(array), self.temp(pointer));
        self.assign(p.clone(), Rvalue::Address(room));
        let all = p.then(Proj::Deref, array);
        self.count_to(n, |b, i| make(b, i, all.then(Proj::Index(i), element)));
        self.assign(Place::of(0), Rvalue::Use(Operand::Move(all)));
    }

    /// Runs code for each index below `n`.
    fn count_to(&mut self, n: u64, each: impl FnOnce(&mut Self, Local)) {
        let usize_ = self.usize();
        let i = self.temp(usize_);
        let (zero, one, end) = (self.size(0), self.size(1), self.size(n));
        self.assign(i.clone(), Rvalue::Use(zero));
        let (head, body, done) = (self.block(), self.block(), self.block());
        self.goto(head);
        self.start(head);
        let more = self.compare(BinOp::Lt, Operand::Copy(i.clone()), end);
        self.end(Term::Switch(more, vec![(0, done)], body));
        self.start(body);
        each(self, i.local);
        self.assign(i.clone(), Rvalue::Binary(BinOp::Add, Operand::Copy(i), one));
        self.goto(head);
        self.start(done);
    }

    /// Calls the closure or the function pointer behind the first parameter.
    fn call_through(&mut self, t: Ty) {
        let (sig, me_ty) = match &*self.kind(t) {
            TyKind::Closure(c, args) => (self.cx.closure_sig(*c, args), self.mk(TyKind::Ref(t))),
            TyKind::Fn(s) => ((**s).clone(), self.mk(TyKind::Ref(t))),
            _ => return self.give_up("this cannot be called"),
        };
        let mut params = vec![me_ty];
        params.extend(&sig.params);
        let places = self.signature_of(&params, sig.ret, sig.fails);
        let mut args: Vec<Operand> = places.iter().map(|p| self.take(p.clone())).collect();
        let callee = match &*self.kind(t) {
            TyKind::Closure(c, targs) => Callee::Direct(Instance::Closure(*c, targs.clone())),
            _ => {
                args.remove(0);
                Callee::Pointer(Operand::Copy(places[0].then(Proj::Deref, t)), Box::new(sig.clone()))
            }
        };
        self.forward(callee, args, &sig);
    }

    /// The code of a closure that captures nothing.
    fn bare(&mut self, c: u32, args: &[Arg]) {
        let sig = self.cx.closure_sig(c, args);
        let kind = self.cx.closures.borrow()[c as usize].kind;
        let places = self.signature_of(&sig.params, sig.ret, sig.fails);
        let me = self.mk(TyKind::Closure(c, args.to_vec()));
        let empty = self.temp(me);
        self.assign(empty.clone(), Rvalue::New(0, Vec::new()));
        let first = if kind == CallKind::FnOnce {
            Operand::Move(empty)
        } else {
            let t = self.mk(TyKind::RefMut(me));
            self.value(Rvalue::Ref(true, empty), t)
        };
        let mut list = vec![first];
        list.extend(places.into_iter().map(|p| self.take(p)));
        self.forward(Callee::Direct(Instance::Closure(c, args.to_vec())), list, &sig);
    }

    fn forward(&mut self, callee: Callee, args: Vec<Operand>, sig: &FnTy) {
        let next = self.block();
        let fail = sig.fails.map(|_| (Place::of(self.mir.error.expect("set with the signature")), 2));
        let never = *self.kind(sig.ret) == TyKind::Never;
        self.end(Term::Call(Box::new(Call { callee, args, dest: Place::of(0), next: (!never).then_some(next), fail })));
        self.start(next);
    }

    // ---- traits of built-in types ----

    fn trait_method(&mut self, m: DefId, t: Ty, own: &[Arg]) {
        let def = self.cx.def(m);
        let of = def.parent.expect("a method belongs to a trait");
        let sig = self.cx.sig(m);
        let mut full = vec![Arg::Ty(t)];
        full.extend(own.iter().cloned());
        let sig = self.cx.types.subst_fn(&sig.ty, &full);
        let places = self.signature_of(&sig.params, sig.ret, None);
        let r = TraitRef { def: of, args: vec![Arg::Ty(t)] };
        match def.name {
            "eq" => self.equal(m, &r, t, places),
            "lt" | "le" | "gt" | "ge" => {
                let op = match def.name {
                    "lt" => BinOp::Lt,
                    "le" => BinOp::Le,
                    "gt" => BinOp::Gt,
                    _ => BinOp::Ge,
                };
                let [a, b] = self.behind(places, t);
                self.assign(Place::of(0), Rvalue::Binary(op, a, b));
            }
            "partial_cmp" | "cmp" => self.order(m, &r, t, places, def.name == "partial_cmp"),
            "clone" => self.duplicate(m, &r, t, places),
            "hash" => self.hash(m, &r, t, places, own),
            "format" => self.format_value(m, &r, t, places),
            "default" => self.default_value(m, &r, t),
            name => self.give_up(format!("the compiler has no `{name}` for `{}`", self.cx.show(t))),
        }
    }

    fn behind<const N: usize>(&self, places: Vec<Place>, t: Ty) -> [Operand; N] {
        let list: Vec<Operand> = places.iter().take(N).map(|p| Operand::Copy(p.then(Proj::Deref, t))).collect();
        list.try_into().unwrap_or_else(|_| unreachable!("one parameter for each"))
    }
    fn is_scalar(&self, t: Ty) -> bool {
        matches!(&*self.kind(t), TyKind::Int(_) | TyKind::Float(_) | TyKind::Bool | TyKind::Char | TyKind::Ptr(_) | TyKind::PtrMut(_))
    }
    /// A borrow of a part of what a parameter borrows.
    fn part(&mut self, p: &Place, t: Ty, i: u32) -> (Operand, Ty) {
        let ty = self.field_ty(t, 0, i);
        let borrow = self.mk(TyKind::Ref(ty));
        (self.value(Rvalue::Ref(false, p.then(Proj::Deref, t).then(Proj::Field(i), ty)), borrow), ty)
    }
    /// A view of the elements of an array or a view behind a parameter.
    fn view(&mut self, p: &Place, t: Ty) -> Option<(Operand, Ty)> {
        match &*self.kind(t) {
            TyKind::Span(e) => Some((Operand::Copy(p.then(Proj::Deref, t)), *e)),
            TyKind::Array(e, Const::Value(n)) => {
                let (pointer, span, n) = (self.mk(TyKind::Ptr(*e)), self.mk(TyKind::Span(*e)), self.size(*n));
                let first = self.value(Rvalue::Convert(Convert::Bits, Operand::Copy(p.clone())), pointer);
                Some((self.value(Rvalue::View(first, n), span), *e))
            }
            _ => None,
        }
    }
    /// The same method for the type behind a borrow.
    fn inner(&mut self, m: DefId, r: &TraitRef, e: Ty, places: &[Place], count: usize, own: &[Arg]) {
        let t = self.mk(TyKind::Ref(e));
        let mut args: Vec<Operand> = Vec::new();
        for (i, p) in places.iter().enumerate() {
            if i < count {
                let me = places[i].ty(&self.mir);
                let outer = self.target_ty(me);
                // A shared borrow of what an exclusive one leads to.
                let place = p.then(Proj::Deref, outer).then(Proj::Deref, self.cx.types.plain(e));
                args.push(self.value(Rvalue::Ref(false, place), t));
            } else {
                args.push(self.take(p.clone()));
            }
        }
        let callee = self.method(&TraitRef { def: r.def, args: vec![Arg::Ty(e)] }, m, own.to_vec());
        self.call(callee, args, Place::of(0));
    }

    fn equal(&mut self, m: DefId, r: &TraitRef, t: Ty, places: Vec<Place>) {
        if self.is_scalar(t) {
            let [a, b] = self.behind(places, t);
            return self.assign(Place::of(0), Rvalue::Binary(BinOp::Eq, a, b));
        }
        match &*self.kind(t) {
            TyKind::Str => {
                let f = self.library("core.str.same", Vec::new());
                let [a, b] = self.behind(places, t);
                self.call(Callee::Direct(f), vec![a, b], Place::of(0));
            }
            TyKind::Ref(e) => self.inner(m, r, *e, &places, 2, &[]),
            TyKind::Tuple(e) => {
                let bool_ = self.bool();
                for i in 0..e.len() as u32 {
                    let (a, ty) = self.part(&places[0], t, i);
                    let (b, _) = self.part(&places[1], t, i);
                    let callee = self.method(&TraitRef { def: r.def, args: vec![Arg::Ty(ty)] }, m, Vec::new());
                    let same = self.call_value(callee, vec![a, b], bool_);
                    let (_, no) = self.branch(same);
                    let next = self.at;
                    self.start(no);
                    let v = self.int(0, bool_);
                    self.assign(Place::of(0), Rvalue::Use(v));
                    self.goto(1);
                    self.start(next);
                }
                let v = self.int(1, bool_);
                self.assign(Place::of(0), Rvalue::Use(v));
            }
            _ => {
                let (Some((a, e)), Some((b, _))) = (self.view(&places[0], t), self.view(&places[1], t)) else { return self.give_up("these cannot be compared") };
                let f = self.library("core.span.same", vec![Arg::Ty(e)]);
                self.call(Callee::Direct(f), vec![a, b], Place::of(0));
            }
        }
    }

    /// `less` is 0, `equal` 1 and `greater` 2 in `core.cmp.Ordering`.
    fn ordering(&mut self, which: u32, partial: bool) {
        let ty = self.cx.types.mk(TyKind::Adt(self.cx.lang("Ordering").expect("the library has Ordering"), Vec::new()));
        if partial {
            let v = self.value(Rvalue::New(which, Vec::new()), ty);
            self.assign(Place::of(0), Rvalue::New(1, vec![(0, v)]));
        } else {
            self.assign(Place::of(0), Rvalue::New(which, Vec::new()));
        }
    }
    fn order(&mut self, m: DefId, r: &TraitRef, t: Ty, places: Vec<Place>, partial: bool) {
        if self.is_scalar(t) {
            let [a, b] = self.behind(places, t);
            for (op, which) in [(BinOp::Lt, 0), (BinOp::Eq, 1), (BinOp::Gt, 2)] {
                let holds = self.compare(op, a.clone(), b.clone());
                let (_, no) = self.branch(holds);
                self.ordering(which, partial);
                self.goto(1);
                self.start(no);
            }
            // One of them is NaN.
            if partial {
                self.assign(Place::of(0), Rvalue::New(0, Vec::new()));
            } else {
                self.end(Term::Unreachable);
            }
            return;
        }
        let ordering = self.cx.types.mk(TyKind::Adt(self.cx.lang("Ordering").expect("the library has Ordering"), Vec::new()));
        match &*self.kind(t) {
            TyKind::Str => {
                let f = self.library("core.str.order", Vec::new());
                let [a, b] = self.behind(places, t);
                if partial {
                    let v = self.call_value(Callee::Direct(f), vec![a, b], ordering);
                    self.assign(Place::of(0), Rvalue::New(1, vec![(0, v)]));
                } else {
                    self.call(Callee::Direct(f), vec![a, b], Place::of(0));
                }
            }
            TyKind::Ref(e) => self.inner(m, r, *e, &places, 2, &[]),
            TyKind::Tuple(e) => {
                let u32_ = self.cx.types.int(Int::U(32));
                let ret = self.mir.locals[0].ty;
                for i in 0..e.len() as u32 {
                    let (a, ty) = self.part(&places[0], t, i);
                    let (b, _) = self.part(&places[1], t, i);
                    let callee = self.method(&TraitRef { def: r.def, args: vec![Arg::Ty(ty)] }, m, Vec::new());
                    self.call(callee, vec![a, b], Place::of(0));
                    // Anything but `equal` decides.
                    let mut at = Place::of(0);
                    if partial {
                        let which = self.value(Rvalue::Variant(at.clone()), u32_);
                        let some = self.block();
                        self.end(Term::Switch(which, vec![(0, 1)], some));
                        self.start(some);
                        at = at.then(Proj::Variant(1), ret).then(Proj::Field(0), ordering);
                    }
                    let which = self.value(Rvalue::Variant(at), u32_);
                    let next = self.block();
                    self.end(Term::Switch(which, vec![(1, next)], 1));
                    self.start(next);
                }
                self.ordering(1, partial);
            }
            _ => {
                let (Some((a, e)), Some((b, _))) = (self.view(&places[0], t), self.view(&places[1], t)) else { return self.give_up("these cannot be ordered") };
                let f = self.library(if partial { "core.span.partial_order" } else { "core.span.order" }, vec![Arg::Ty(e)]);
                self.call(Callee::Direct(f), vec![a, b], Place::of(0));
            }
        }
    }

    fn duplicate(&mut self, m: DefId, r: &TraitRef, t: Ty, places: Vec<Place>) {
        let from = places[0].then(Proj::Deref, t);
        if self.is_copy(t) {
            return self.assign(Place::of(0), Rvalue::Use(Operand::Copy(from)));
        }
        match &*self.kind(t) {
            TyKind::Tuple(e) => {
                let mut parts = Vec::new();
                for i in 0..e.len() as u32 {
                    let (a, ty) = self.part(&places[0], t, i);
                    let callee = self.method(&TraitRef { def: r.def, args: vec![Arg::Ty(ty)] }, m, Vec::new());
                    parts.push((i, self.call_value(callee, vec![a], ty)));
                }
                self.assign(Place::of(0), Rvalue::New(0, parts));
            }
            TyKind::Array(e, Const::Value(n)) => {
                let (e, n) = (self.cx.types.plain(*e), *n);
                let borrow = self.mk(TyKind::Ref(e));
                let r = TraitRef { def: r.def, args: vec![Arg::Ty(e)] };
                self.elements(t, e, n, |b, i, to| {
                    let x = b.value(Rvalue::Ref(false, from.then(Proj::Index(i), e)), borrow);
                    let callee = b.method(&r, m, Vec::new());
                    b.call(callee, vec![x], to);
                });
            }
            _ => self.give_up(format!("the compiler cannot clone `{}`", self.cx.show(t))),
        }
    }

    fn hash(&mut self, m: DefId, r: &TraitRef, t: Ty, places: Vec<Place>, own: &[Arg]) {
        let unit = self.unit();
        let hasher = own[0].ty().expect("the hasher is a type");
        self.assign(Place::of(0), Rvalue::New(0, Vec::new()));
        let state = self.mir.locals[places[1].local as usize].ty;
        let lend = |b: &mut Self| b.value(Rvalue::Ref(true, places[1].then(Proj::Deref, b.target_ty(state))), state);
        if self.is_scalar(t) {
            let [v] = self.behind(places.clone(), t);
            let def = self.cx.lang("Hasher").expect("the library has Hasher");
            let write = *self.cx.def(def).members.iter().find(|m| self.cx.def(**m).name == "write_u64").expect("a hasher takes numbers");
            let u64_ = self.cx.types.int(Int::U(64));
            let wide = matches!(&*self.kind(t), TyKind::Int(i) if i.bits() > 64);
            let mut words = vec![self.value(Rvalue::Convert(Convert::Int, v.clone()), u64_)];
            if wide {
                let u = self.cx.types.int(Int::U(128));
                let (x, by) = (self.value(Rvalue::Convert(Convert::Int, v), u), self.int(64, u));
                let high = self.binary(BinOp::Shr, x, by, u);
                words.push(self.value(Rvalue::Convert(Convert::Int, high), u64_));
            }
            for w in words {
                let callee = self.method(&TraitRef { def, args: vec![Arg::Ty(hasher)] }, write, Vec::new());
                let s = lend(self);
                self.call_value(callee, vec![s, w], unit);
            }
            return;
        }
        match &*self.kind(t) {
            TyKind::Str => {
                let f = self.library("core.str.hash_into", vec![Arg::Ty(hasher)]);
                let s = lend(self);
                self.call(Callee::Direct(f), vec![Operand::Copy(places[0].then(Proj::Deref, t)), s], Place::of(0));
            }
            TyKind::Ref(e) => self.inner(m, r, *e, &places, 1, own),
            TyKind::Tuple(e) => {
                for i in 0..e.len() as u32 {
                    let (a, ty) = self.part(&places[0], t, i);
                    let callee = self.method(&TraitRef { def: r.def, args: vec![Arg::Ty(ty)] }, m, own.to_vec());
                    let s = lend(self);
                    self.call_value(callee, vec![a, s], unit);
                }
            }
            _ => {
                let Some((v, e)) = self.view(&places[0], t) else { return self.give_up("this cannot be hashed") };
                let f = self.library("core.span.hash_into", vec![Arg::Ty(e), Arg::Ty(hasher)]);
                let s = lend(self);
                self.call(Callee::Direct(f), vec![v, s], Place::of(0));
            }
        }
    }

    fn format_value(&mut self, m: DefId, r: &TraitRef, t: Ty, places: Vec<Place>) {
        let unit = self.unit();
        self.assign(Place::of(0), Rvalue::New(0, Vec::new()));
        let out_ty = self.mir.locals[places[1].local as usize].ty;
        let formatter = self.target_ty(out_ty);
        let lend = |b: &mut Self| b.value(Rvalue::Ref(true, places[1].then(Proj::Deref, formatter)), out_ty);
        let value = places[0].then(Proj::Deref, t);
        let call = |b: &mut Self, path: &str, args: Vec<Arg>, mut rest: Vec<Operand>| {
            let f = b.library(path, args);
            let out = b.value(Rvalue::Ref(true, places[1].then(Proj::Deref, formatter)), out_ty);
            rest.insert(0, out);
            b.call_value(Callee::Direct(f), rest, unit);
        };
        match &*self.kind(t) {
            TyKind::Int(i) => {
                let (u, u128_, bool_) = (self.cx.types.int(i.unsigned()), self.cx.types.int(Int::U(128)), self.bool());
                let v = self.value(Rvalue::Use(Operand::Copy(value)), t);
                let zero = self.int(0, t);
                let negative = if i.signed() { self.compare(BinOp::Lt, v.clone(), zero) } else { self.int(0, bool_) };
                let size = self.temp(u);
                let (x, y) = (size.clone(), size.clone());
                self.choose(
                    negative.clone(),
                    |b| {
                        let n = b.value(Rvalue::Neg(v.clone()), t);
                        b.assign(x, Rvalue::Convert(Convert::Int, n));
                    },
                    |b| b.assign(y, Rvalue::Convert(Convert::Int, v.clone())),
                );
                let size = self.value(Rvalue::Convert(Convert::Int, Operand::Copy(size)), u128_);
                call(self, "core.fmt.format_int", Vec::new(), vec![negative, size]);
            }
            TyKind::Float(n) => {
                let (double, bool_) = (self.mk(TyKind::Float(64)), self.bool());
                let v = self.value(Rvalue::Convert(Convert::Float, Operand::Copy(value)), double);
                let single = self.int((*n == 32) as u128, bool_);
                call(self, "core.fmt.format_float", Vec::new(), vec![v, single]);
            }
            TyKind::Bool => call(self, "core.fmt.format_bool", Vec::new(), vec![Operand::Copy(value)]),
            TyKind::Char => call(self, "core.fmt.format_char", Vec::new(), vec![Operand::Copy(value)]),
            TyKind::Str => call(self, "core.fmt.format_str", Vec::new(), vec![Operand::Copy(value)]),
            TyKind::Ref(e) | TyKind::RefMut(e) => self.inner(m, r, *e, &places, 1, &[]),
            TyKind::Tuple(e) => {
                for i in 0..e.len() as u32 {
                    let before = self.text(if i == 0 { "(" } else { ", " });
                    call(self, "core.fmt.write_text", Vec::new(), vec![before]);
                    let (a, ty) = self.part(&places[0], t, i);
                    let callee = self.method(&TraitRef { def: r.def, args: vec![Arg::Ty(ty)] }, m, Vec::new());
                    let out = lend(self);
                    self.call_value(callee, vec![a, out], unit);
                }
                let after = self.text(if e.is_empty() { "()" } else { ")" });
                call(self, "core.fmt.write_text", Vec::new(), vec![after]);
            }
            _ => {
                let Some((v, e)) = self.view(&places[0], t) else { return self.give_up("this cannot be formatted") };
                call(self, "core.fmt.format_span", vec![Arg::Ty(e)], vec![v]);
            }
        }
    }

    fn default_value(&mut self, m: DefId, r: &TraitRef, t: Ty) {
        match &*self.kind(t) {
            TyKind::Tuple(e) => {
                let mut parts = Vec::new();
                for (i, ty) in e.iter().enumerate() {
                    let callee = self.method(&TraitRef { def: r.def, args: vec![Arg::Ty(*ty)] }, m, Vec::new());
                    parts.push((i as u32, self.call_value(callee, Vec::new(), *ty)));
                }
                self.assign(Place::of(0), Rvalue::New(0, parts));
            }
            TyKind::Float(_) => self.assign(Place::of(0), Rvalue::Use(Operand::Const(Constant::Float(0.0), t))),
            TyKind::Ptr(_) | TyKind::PtrMut(_) => {
                let null = self.size(0);
                self.assign(Place::of(0), Rvalue::Convert(Convert::Bits, null));
            }
            TyKind::Array(e, Const::Value(n)) => {
                let (e, n) = (self.cx.types.plain(*e), *n);
                let r = TraitRef { def: r.def, args: vec![Arg::Ty(e)] };
                if self.is_copy(e) {
                    let callee = self.method(&r, m, Vec::new());
                    let v = self.call_value(callee, Vec::new(), e);
                    return self.assign(Place::of(0), Rvalue::Repeat(v, n));
                }
                self.elements(t, e, n, |b, _, to| {
                    let callee = b.method(&r, m, Vec::new());
                    b.call(callee, Vec::new(), to);
                });
            }
            _ => {
                let v = self.int(0, t);
                self.assign(Place::of(0), Rvalue::Use(v));
            }
        }
    }
}
