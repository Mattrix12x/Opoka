//! Turns the typed tree of a function into its graph.

use crate::build::*;
use crate::layout::Layouts;
use crate::mir::*;
use crate::tasks::TASKS;
use opoka_types::cx::{CallKind, DefKind, Pred};
use opoka_types::hir::{self, ArmBody, Body, Coercion, Expr, ExprKind, Handler, Mode, Over, Pat, PatKind, Piece, StmtKind as S};
use opoka_types::ty::*;
use opoka_types::Program;
use opoka_tree::Span;
use std::rc::Rc;

/// Makes the graph of a function. With `concrete`, the arguments of the instance hold no
/// parameters.
pub fn lower<'a>(p: &Program<'a>, layouts: &Layouts<'_, 'a>, inst: &Instance, concrete: bool) -> Result<Mir, Unsupported> {
    let cx = &p.cx;
    let env = |d: DefId| -> Rc<Vec<Pred>> { if concrete { Rc::default() } else { cx.preds(d) } };
    match inst {
        Instance::Fn(d, args) | Instance::Value(d, args) => {
            let def = cx.def(*d);
            let body = p.body(*d).ok_or_else(|| Unsupported { pos: Pos::default(), message: format!("`{}` has no body", cx.path(*d)) })?;
            if concrete && cx.is_troubled(*d) {
                return Err(Unsupported { pos: Pos::default(), message: format!("`{}` has an error", cx.path(*d)) });
            }
            // A method keeps the contracts of its trait (CTR-7).
            let promised = promises(p, *d, args);
            let mut b = Builder::new(layouts, name_of(p, inst), args.clone(), env(*d), concrete, def.module as u32);
            b.features = cx.features(*d);
            if !concrete {
                b.generics = cx.generics(*d);
            }
            b.names = body.locals.iter().map(|l| (l.name.clone(), l.ty)).collect();
            b.frame(&body, &body.locals[..body.params].iter().map(|l| (l.ty, Some(l.name.as_str()))).collect::<Vec<_>>());
            b.vars = (0..body.params).map(|i| Some(Place::of(i as Local + 1))).chain((body.params..body.locals.len()).map(|_| None)).collect();
            if let Some((contracts, args)) = &promised {
                b.contracts(contracts, args.clone(), &body);
            } else {
                b.contracts(&body, args.clone(), &body);
            }
            b.finish()
        }
        Instance::Closure(c, args) => {
            let closure = cx.closures.borrow()[*c as usize].clone();
            let body = closure.body.clone().expect("a closure has a body");
            let mut b = Builder::new(layouts, name_of(p, inst), args.clone(), env(closure.owner), concrete, closure.module as u32);
            b.features = cx.features(closure.owner);
            if !concrete {
                b.generics = cx.generics(closure.owner);
            }
            b.names = body.locals.iter().map(|l| (l.name.clone(), l.ty)).collect();
            let me = b.mk(TyKind::Closure(*c, args.clone()));
            let env_ty = match closure.kind {
                CallKind::Fn => b.mk(TyKind::Ref(me)),
                CallKind::FnMut => b.mk(TyKind::RefMut(me)),
                CallKind::FnOnce => me,
            };
            let mut params = vec![(env_ty, Some("closure"))];
            params.extend(body.locals[body.captures..body.params].iter().map(|l| (l.ty, Some(l.name.as_str()))));
            b.frame(&body, &params);
            let base = match closure.kind {
                CallKind::FnOnce => Place::of(1),
                _ => Place::of(1).then(Proj::Deref, me),
            };
            let captures: Vec<Option<Place>> = (0..body.captures as u32).map(|i| Some(base.then(Proj::Field(i), b.field_ty(me, 0, i)))).collect();
            let own = (body.captures..body.params).enumerate().map(|(i, _)| Some(Place::of(i as Local + 2)));
            b.vars = captures.into_iter().chain(own).chain((body.params..body.locals.len()).map(|_| None)).collect();
            b.whole(&body);
            b.mir.blocks[1].term = Term::Return;
            b.finish()
        }
        _ => crate::provided::make(layouts, inst, name_of(p, inst)),
    }
}

pub fn name_of(p: &Program, inst: &Instance) -> String {
    let cx = &p.cx;
    let list = |args: &[Arg]| {
        let types: Vec<String> = args.iter().filter_map(|a| match a {
            Arg::Ty(t) => Some(cx.show(*t)),
            Arg::Const(c) => Some(opoka_types::cx::show_const(c)),
            Arg::Effects(_) => None,
        }).collect();
        if types.is_empty() { String::new() } else { format!("[{}]", types.join(", ")) }
    };
    match inst {
        Instance::Fn(d, args) | Instance::Value(d, args) => format!("{}{}", cx.path(*d), list(args)),
        Instance::Closure(c, args) => format!("{}.closure{c}{}", cx.path(cx.closures.borrow()[*c as usize].owner), list(args)),
        Instance::Bare(c, args) => format!("{}.closure{c}.bare{}", cx.path(cx.closures.borrow()[*c as usize].owner), list(args)),
        Instance::Drop(t) => format!("drop[{}]", cx.show(*t)),
        Instance::Provided(m, t, args) => format!("{}.{}{}", cx.show(*t), cx.path(*m), list(args)),
        Instance::Call(t) => format!("call[{}]", cx.show(*t)),
        // Whoever looks for the function finds it under its name.
        Instance::Task(Task::Resume, i) => name_of(p, i),
        Instance::Task(t, i) => format!("{}.{}", name_of(p, i), TASKS.iter().find(|x| x.0 == *t).expect("each has a name").1),
    }
}

/// The contracts that a trait puts on a method of an implementation, with the trait's arguments.
fn promises(p: &Program, d: DefId, args: &[Arg]) -> Option<(Rc<Body>, Vec<Arg>)> {
    let cx = &p.cx;
    let block = cx.def(d).parent.filter(|b| cx.def(*b).kind == DefKind::Impl)?;
    let header = cx.header(block);
    let r = header.trait_ref.as_ref()?;
    let &m = cx.def(r.def).members.iter().find(|m| cx.def(**m).name == cx.def(d).name)?;
    if cx.def(m).node.kind != opoka_tree::Kind::Fn || cx.def(m).node.list(opoka_tree::field::FN_CONTRACTS).is_empty() {
        return None;
    }
    let own = cx.generics(d).own;
    let r = cx.types.subst_trait(r, args);
    Some((p.body(m)?, r.args.into_iter().chain(args[own..].iter().cloned()).collect()))
}

/// Whether evaluating an expression can change a place that another one reads.
fn quiet(e: &Expr) -> bool {
    match &*e.kind {
        ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bytes(_) | ExprKind::ConstParam(_) | ExprKind::Fn(..) => true,
        ExprKind::Local(_) | ExprKind::Static(_) | ExprKind::Const(..) => true,
        ExprKind::Field(b, _) | ExprKind::Deref(b) | ExprKind::Ref(_, b) | ExprKind::Neg(b) | ExprKind::Not(b) | ExprKind::Coerce(_, b) | ExprKind::Receiver(b) => quiet(b),
        ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) | ExprKind::Slice(a, b) | ExprKind::Logic(_, a, b) => quiet(a) && quiet(b),
        ExprKind::Range { lo, hi, .. } => quiet(lo) && quiet(hi),
        ExprKind::Cond(a, b, c) => quiet(a) && quiet(b) && quiet(c),
        ExprKind::Tuple(x) | ExprKind::Array(x) => x.iter().all(quiet),
        ExprKind::New(_, _, _, x) => x.iter().all(|x| quiet(&x.1)),
        _ => false,
    }
}

/// Whether evaluating a quiet expression lends something exclusively, so that nothing of it can be read after that.
fn lends(e: &Expr) -> bool {
    match &*e.kind {
        ExprKind::Ref(true, _) | ExprKind::Coerce(Coercion::Reborrow, _) => true,
        ExprKind::Slice(v, _) => lends(v),
        ExprKind::Field(b, _) | ExprKind::Deref(b) | ExprKind::Ref(_, b) | ExprKind::Neg(b) | ExprKind::Not(b) | ExprKind::Coerce(_, b) | ExprKind::Receiver(b) => lends(b),
        ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) | ExprKind::Logic(_, a, b) => lends(a) || lends(b),
        ExprKind::Cond(a, b, c) => lends(a) || lends(b) || lends(c),
        ExprKind::Tuple(x) | ExprKind::Array(x) => x.iter().any(lends),
        ExprKind::New(_, _, _, x) => x.iter().any(|x| lends(&x.1)),
        _ => false,
    }
}

/// An or-pattern whose alternatives bind names, as one pattern for each choice.
fn choices(p: &Pat) -> Vec<Pat> {
    let with = |kind| Pat { kind, ty: p.ty, span: p.span };
    match &p.kind {
        PatKind::Or(alts) => alts.iter().flat_map(choices).collect(),
        PatKind::Deref(x) => choices(x).into_iter().map(|x| with(PatKind::Deref(Box::new(x)))).collect(),
        PatKind::Tuple(e) => combine(e.iter()).into_iter().map(|e| with(PatKind::Tuple(e))).collect(),
        PatKind::Variant(d, i, fields) => {
            combine(fields.iter().map(|x| &x.1)).into_iter().map(|e| with(PatKind::Variant(*d, *i, fields.iter().map(|x| x.0).zip(e).collect()))).collect()
        }
        _ => vec![p.clone()],
    }
}
fn combine<'x>(parts: impl Iterator<Item = &'x Pat>) -> Vec<Vec<Pat>> {
    let mut out = vec![Vec::new()];
    for p in parts {
        let c = choices(p);
        out = out.into_iter().flat_map(|row| c.iter().map(move |x| { let mut r = row.clone(); r.push(x.clone()); r })).collect();
    }
    out
}

impl<'b> Builder<'_, '_, 'b> {
    fn frame(&mut self, body: &Body, params: &[(Ty, Option<&str>)]) {
        let ret = self.ty(body.ret);
        self.local(ret, None);
        let first = body.params - body.captures;
        for (i, (t, name)) in params.iter().enumerate() {
            let (t, lasts) = (self.ty(*t), self.is_static(*t));
            // A closure comes before its own parameters.
            let own = (i + first).checked_sub(params.len()).and_then(|i| body.locals.get(body.captures + i));
            self.pos = self.position(own.map_or(body.block.span, |l| l.span));
            let l = self.local(t, *name);
            self.mir.locals[l as usize].lasts = lasts;
            self.schedule(l);
        }
        self.mir.params = params.len();
        if let Some(e) = body.fails {
            let e = self.ty(e);
            self.mir.error = Some(self.local(e, None));
        }
        // The two ways out end in blocks of their own.
        self.start(0);
    }

    /// Lowers `inside` between the checks of `requires` and `ensures`, which may be those of a trait,
    /// with arguments of its own.
    fn contracts(&mut self, body: &'b Body, args: Vec<Arg>, inside: &'b Body) {
        if body.requires.is_empty() && body.ensures.is_empty() {
            self.whole(inside);
            let at = self.exits[0];
            self.mir.blocks[at as usize].term = Term::Return;
            return;
        }
        let before = std::mem::replace(&mut self.args, args.clone());
        let mut vars: Vec<Option<Place>> = (0..body.params).map(|i| Some(Place::of(i as Local + 1))).collect();
        vars.resize(body.locals.len(), None);
        let vars = std::mem::replace(&mut self.vars, vars);
        for (e, text) in &body.requires {
            self.promise(e, Trap::Requires(text.clone()));
        }
        for (l, e) in &body.old {
            let ty = self.ty(e.ty);
            let local = self.local(ty, None);
            self.vars[*l as usize] = Some(Place::of(local));
            self.into(Place::of(local), e);
        }
        self.args = before;
        let kept = std::mem::replace(&mut self.vars, vars);
        self.whole(inside);
        self.start(self.exits[0]);
        let before = std::mem::replace(&mut self.args, args.clone());
        let vars = std::mem::replace(&mut self.vars, kept);
        if let Some(r) = body.result {
            self.vars[r as usize] = Some(Place::of(0));
        }
        for (e, text) in &body.ensures {
            self.promise(e, Trap::Ensures(text.clone()));
        }
        self.args = before;
        self.vars = vars;
        self.end(Term::Return);
    }
    fn promise(&mut self, e: &'b Expr, trap: Trap) {
        self.open();
        self.pos = self.position(e.span);
        let holds = self.operand(e);
        self.assert(holds, trap);
        self.close();
    }

    fn whole(&mut self, body: &'b Body) {
        self.statements(&body.block);
        self.pos = self.closing(body.block.span);
        self.exit(Exit::Return);
    }
    /// The brace that closes a block.
    fn closing(&self, s: Span) -> Pos {
        Pos { start: s.end.saturating_sub(1).max(s.start), ..self.position(s) }
    }

    pub fn position(&self, s: Span) -> Pos {
        Pos { module: self.module, start: s.start, end: s.end }
    }

    // ---- ways out ----

    fn finish_entry(&mut self, s: usize, e: usize) {
        match self.scopes[s].entries[e].0 {
            Entry::Local(l) => {
                let ty = self.mir.locals[l as usize].ty;
                if self.needs_drop(ty) {
                    let next = self.block();
                    self.end(Term::Drop(Place::of(l), next));
                    self.start(next);
                }
                self.push(StmtKind::End(l));
            }
            Entry::Defer(b) => self.nested(b),
        }
    }
    /// Ends the innermost scope: its locals and deferred blocks, the last first (MEM-9).
    pub fn close(&mut self) {
        let s = self.scopes.len() - 1;
        for e in (0..self.scopes[s].entries.len()).rev() {
            self.finish_entry(s, e);
        }
        self.scopes.pop();
    }
    /// Ends scopes on the way to a jump, down to `depth`, which stay open for the code after it.
    fn leave(&mut self, depth: usize) {
        let before = std::mem::replace(&mut self.leaving, true);
        for s in (depth..self.scopes.len()).rev() {
            for e in (0..self.scopes[s].entries.len()).rev() {
                self.finish_entry(s, e);
            }
        }
        self.leaving = before;
    }
    /// Leaves the function. What has been written once for a scope is used again by the next exit,
    /// except in a graph that is checked, where each exit has a position of its own.
    pub fn exit(&mut self, how: Exit) {
        for s in (0..self.scopes.len()).rev() {
            for e in (0..self.scopes[s].entries.len()).rev() {
                if let Some(b) = self.scopes[s].entries[e].1[how as usize].filter(|_| self.concrete) {
                    return self.goto(b);
                }
                let b = self.block();
                self.goto(b);
                self.start(b);
                self.scopes[s].entries[e].1[how as usize] = Some(b);
                self.finish_entry(s, e);
            }
        }
        self.goto(self.exits[how as usize]);
    }

    // ---- statements ----

    fn nested(&mut self, b: &'b hir::Block) {
        self.open();
        self.statements(b);
        self.pos = self.closing(b.span);
        self.close();
    }

    fn statements(&mut self, b: &'b hir::Block) {
        for s in &b.stmts {
            self.pos = self.position(s.span);
            self.statement(s);
        }
    }

    fn is_static(&self, t: Ty) -> bool {
        matches!(&*self.kind(t), TyKind::Static(_))
    }

    /// A local of the function, made when it is first bound.
    fn variable(&mut self, l: hir::LocalId, ty: Ty) -> Place {
        if let Some(p) = &self.vars[l as usize] {
            return p.clone();
        }
        let name = self.names.get(l as usize).cloned();
        let local = self.local(ty, name.as_ref().map(|n| n.0.as_str()));
        self.mir.locals[local as usize].lasts = name.is_some_and(|n| self.is_static(n.1));
        self.vars[l as usize] = Some(Place::of(local));
        Place::of(local)
    }

    fn statement(&mut self, s: &'b hir::Stmt) {
        match &s.kind {
            S::Let(p, e) => self.let_(p, e),
            S::Declare(l, ty) => {
                let ty = self.ty(*ty);
                self.vars[*l as usize] = None;
                let p = self.variable(*l, ty);
                self.schedule(p.local);
            }
            S::Expr(e) => {
                self.open();
                self.discard(e);
                self.close();
            }
            S::Assign(to, e) => {
                self.open();
                let v = self.operand(e);
                let v = self.settled(v, to);
                let p = self.place(to);
                self.pos = self.position(s.span);
                // In `v = v`, the value leaves before the old one is destroyed: nothing is.
                let v = if matches!(&v, Operand::Move(q) if q.local == p.local) { self.copied(v) } else { v };
                self.store(p, v);
                self.close();
            }
            S::AssignOp(op, to, e) => {
                self.open();
                let v = self.operand(e);
                let v = self.settled(v, to);
                let p = self.place(to);
                self.pos = self.position(s.span);
                let r = self.arithmetic(*op, Operand::Copy(p.clone()), v);
                self.assign(p, r);
                self.close();
            }
            S::If(c, a, b) => {
                let c = self.condition(c);
                let done = self.block();
                let (_, no) = self.branch(c);
                self.nested(a);
                self.goto(done);
                self.start(no);
                if let Some(b) = b {
                    self.nested(b);
                }
                self.goto(done);
                self.start(done);
            }
            S::Match(m) => {
                self.open();
                self.match_(m, None);
                self.close();
            }
            S::While(id, c, b) => {
                let (next, done) = (self.block(), self.block());
                self.goto(next);
                self.start(next);
                let c = self.condition(c);
                let body = self.block();
                self.end(Term::Switch(c, vec![(0, done)], body));
                self.start(body);
                self.looped(*id, next, done, b);
                self.goto(next);
                self.start(done);
            }
            S::Loop(id, b, _) => {
                let (next, done) = (self.block(), self.block());
                self.goto(next);
                self.start(next);
                self.looped(*id, next, done, b);
                self.goto(next);
                self.start(done);
            }
            S::For(f) => self.for_(f),
            S::Return(e) => {
                if let Some(e) = e {
                    self.open();
                    self.into(Place::of(0), e);
                    self.close();
                }
                self.pos = self.position(s.span);
                self.leaving = true;
                self.exit(Exit::Return);
                self.leaving = false;
            }
            S::Fail(e) => {
                // A `fail` that does not belong here has been reported.
                let Some(error) = self.mir.error else { return self.give_up("this has an error") };
                self.open();
                self.into(Place::of(error), e);
                self.close();
                self.pos = self.position(s.span);
                self.leaving = true;
                self.exit(Exit::Fail);
                self.leaving = false;
            }
            S::Break(id) | S::Continue(id) => {
                let Some(l) = self.loops.iter().rev().find(|l| l.id == *id) else { return self.give_up("this has an error") };
                let (to, depth) = (if matches!(s.kind, S::Break(_)) { l.done } else { l.next }, l.depth);
                self.leave(depth);
                self.goto(to);
            }
            S::Defer(b) => self.scopes.last_mut().expect("a scope is open").entries.push((Entry::Defer(b), [None; 2])),
            S::Block(b) => self.nested(b),
            S::Asm(a) => self.assembly(a),
        }
    }

    /// The function or the static that an expression names.
    fn named(&mut self, e: &'b Expr) -> Operand {
        let ty = self.ty(e.ty);
        match &*e.kind {
            ExprKind::Fn(d, args) => Operand::Const(Constant::Fn(Instance::Fn(*d, self.subst_args(args))), ty),
            ExprKind::Static(d) => Operand::Const(Constant::Static(*d), self.mk(TyKind::Ptr(ty))),
            _ => unreachable!("the checker has seen that it is a name"),
        }
    }

    /// Results go to locals of their own first, and from there to the places that get them.
    fn assembly(&mut self, a: &'b hir::Asm) {
        let known = |o: &hir::AsmOperand| match &o.flow {
            hir::AsmFlow::In(e) if o.register == Register::Symbol => matches!(&*e.kind, ExprKind::Fn(..) | ExprKind::Static(_)),
            _ => true,
        };
        if !a.operands.iter().all(known) {
            // Nobody knows what the name means, and that has been reported.
            return self.give_up("this has an error");
        }
        self.open();
        let pos = self.pos;
        let places: Vec<Option<Place>> = a.operands.iter().map(|o| match &o.flow {
            hir::AsmFlow::Out(Some(e), _) | hir::AsmFlow::InOut(e) => Some(self.place(e)),
            _ => None,
        }).collect();
        let value = |o: &'b hir::AsmOperand| match &o.flow {
            hir::AsmFlow::In(e) if o.register != Register::Symbol => Some(e),
            _ => None,
        };
        let inputs: Vec<&Expr> = a.operands.iter().filter_map(value).collect();
        let mut inputs = self.operand_list(&inputs).into_iter();
        let mut results = Vec::new();
        let operands = a.operands.iter().zip(places).map(|(o, place)| {
            let input = match (&o.flow, &place) {
                (hir::AsmFlow::In(e), _) if o.register == Register::Symbol => Some(self.named(e)),
                (hir::AsmFlow::In(_), _) => Some(inputs.next().expect("one for each")),
                (hir::AsmFlow::InOut(_), Some(p)) => Some(Operand::Copy(p.clone())),
                _ => None,
            };
            let output = place.map(|p| {
                let ty = p.ty(&self.mir);
                let l = self.local(ty, None);
                results.push((p, l));
                l
            });
            AsmOperand { register: o.register.clone(), input, output, late: matches!(o.flow, hir::AsmFlow::Out(_, true)) }
        });
        let operands = operands.collect();
        self.pos = pos;
        self.push(StmtKind::Asm(Box::new(Asm { template: a.template.clone(), operands, options: a.options })));
        for (p, l) in results {
            self.assign(p, Rvalue::Use(Operand::Copy(Place::of(l))));
        }
        self.close();
        if a.options.no_return {
            self.end(Term::Unreachable);
        }
    }

    /// A condition, whose temporaries end before anything that depends on it runs.
    fn condition(&mut self, e: &'b Expr) -> Operand {
        let bool_ = self.bool();
        let to = Place::of(self.local(bool_, None));
        self.open();
        self.into(to.clone(), e);
        self.close();
        Operand::Copy(to)
    }

    fn looped(&mut self, id: hir::LoopId, next: Bb, done: Bb, b: &'b hir::Block) {
        self.loops.push(LoopTarget { id, next, done, depth: self.scopes.len() });
        self.nested(b);
        self.loops.pop();
    }

    fn let_(&mut self, p: &'b Pat, e: &'b Expr) {
        self.open();
        match &p.kind {
            // The value is made where it stays.
            PatKind::Bind(l, Mode::Value) => {
                let ty = self.ty(p.ty);
                self.vars[*l as usize] = None;
                let to = self.variable(*l, ty);
                self.into(to.clone(), e);
                let outer = self.scopes.len() - 2;
                self.scopes[outer].entries.push((Entry::Local(to.local), [None; 2]));
            }
            // The value ends here, also if a variable has had it (ERR-9).
            PatKind::Wild => {
                let ty = self.ty(e.ty);
                let to = self.temp(ty);
                self.into(to, e);
            }
            _ => {
                let from = self.looked_at(e);
                let outer = self.scopes.len() - 2;
                self.forget(p);
                self.bind(p, &from, false, Some(outer));
            }
        }
        self.close();
    }

    /// Stores a value in a place and destroys the one before it (MEM-6).
    fn store(&mut self, p: Place, v: Operand) {
        if self.needs_drop(p.ty(&self.mir)) {
            let next = self.block();
            self.end(Term::Drop(p.clone(), next));
            self.start(next);
        }
        self.assign(p, Rvalue::Use(v));
    }
    /// The value to store, in a temporary if finding the place could change it.
    fn settled(&mut self, v: Operand, to: &Expr) -> Operand {
        if quiet(to) { v } else { self.copied(v) }
    }
    fn copied(&mut self, v: Operand) -> Operand {
        let ty = match &v {
            Operand::Copy(p) | Operand::Move(p) => p.ty(&self.mir),
            _ => return v,
        };
        self.value(Rvalue::Use(v), ty)
    }

    // ---- loops ----

    fn for_(&mut self, f: &'b hir::For) {
        self.open();
        let done = self.block();
        let usize_ = self.usize();
        match &f.over {
            Over::Range(i) => {
                let ty = self.cx.types.int(*i);
                let (lo, hi, inclusive) = self.range_parts(&f.iter);
                let next = self.temp(ty);
                self.assign(next.clone(), Rvalue::Use(lo));
                // The last number, so that the loop never steps past the largest one of the type.
                let last = self.temp(ty);
                self.assign(last.clone(), Rvalue::Use(hi));
                let cond = match inclusive {
                    Operand::Const(Constant::Int(v), _) => self.compare(if v == 1 { BinOp::Le } else { BinOp::Lt }, Operand::Copy(next.clone()), Operand::Copy(last.clone())),
                    dynamic => {
                        let below = self.compare(BinOp::Lt, Operand::Copy(next.clone()), Operand::Copy(last.clone()));
                        let equal = self.compare(BinOp::Eq, Operand::Copy(next.clone()), Operand::Copy(last.clone()));
                        let bool_ = self.bool();
                        let dynamic = self.copied(dynamic);
                        let one = self.int(1, ty);
                        // Without the end, the last number is the one before it.
                        let some = self.block();
                        let after = self.block();
                        let open = self.block();
                        self.end(Term::Switch(dynamic.clone(), vec![(0, open)], after));
                        self.start(open);
                        self.end(Term::Switch(below.clone(), vec![(0, done)], some));
                        self.start(some);
                        self.assign(last.clone(), Rvalue::Binary(BinOp::Sub, Operand::Copy(last.clone()), one));
                        let go = self.block();
                        self.goto(go);
                        self.start(after);
                        let within = self.value(Rvalue::Binary(BinOp::Or, below, equal), bool_);
                        self.end(Term::Switch(within, vec![(0, done)], go));
                        self.start(go);
                        self.int(1, bool_)
                    }
                };
                let exclusive = matches!(&*f.iter.kind, ExprKind::Range { inclusive: false, .. });
                let (yes, no) = self.branch(cond);
                self.start(no);
                self.goto(done);
                self.start(yes);
                if exclusive {
                    let one = self.int(1, ty);
                    self.assign(last.clone(), Rvalue::Binary(BinOp::Sub, Operand::Copy(last.clone()), one));
                }
                let (body, step) = (self.block(), self.block());
                self.goto(body);
                self.start(body);
                self.open();
                let item = self.temp(ty);
                self.assign(item.clone(), Rvalue::Use(Operand::Copy(next.clone())));
                self.element(f, &item, step, done);
                self.close();
                self.goto(step);
                self.start(step);
                self.pos = self.position(f.iter.span);
                let end = self.compare(BinOp::Eq, Operand::Copy(next.clone()), Operand::Copy(last));
                let more = self.block();
                self.end(Term::Switch(end, vec![(0, more)], done));
                self.start(more);
                let one = self.int(1, ty);
                self.assign(next.clone(), Rvalue::Binary(BinOp::Add, Operand::Copy(next), one));
                self.goto(body);
            }
            Over::Span(e) | Over::SpanMut(e) => {
                let exclusive = matches!(f.over, Over::SpanMut(_));
                let e = self.ty(*e);
                let ty = self.ty(f.iter.ty);
                let view = self.temp(ty);
                self.into(view.clone(), &f.iter);
                let count = self.temp(usize_);
                self.assign(count.clone(), Rvalue::ViewLen(Operand::Copy(view.clone())));
                let i = self.temp(usize_);
                self.mir.counters.push(i.local);
                let zero = self.size(0);
                self.assign(i.clone(), Rvalue::Use(zero));
                let (head, body, step) = (self.block(), self.block(), self.block());
                self.goto(head);
                self.start(head);
                let more = self.compare(BinOp::Lt, Operand::Copy(i.clone()), Operand::Copy(count));
                self.end(Term::Switch(more, vec![(0, done)], body));
                self.start(body);
                self.open();
                let item_ty = self.mk(if exclusive { TyKind::RefMut(e) } else { TyKind::Ref(e) });
                let item = self.temp(item_ty);
                self.assign(item.clone(), Rvalue::Ref(exclusive, view.then(Proj::Index(i.local), e)));
                self.element(f, &item, step, done);
                self.close();
                self.goto(step);
                self.start(step);
                let one = self.size(1);
                self.assign(i.clone(), Rvalue::Binary(BinOp::Add, Operand::Copy(i), one));
                self.goto(head);
            }
            Over::Iterator { next, item, borrowed } => {
                let ty = self.ty(f.iter.ty);
                let it = self.temp(ty);
                self.into(it.clone(), &f.iter);
                let item = self.ty(*item);
                let option = self.cx.lang("Option").expect("the library has Option");
                let option_ty = self.mk(TyKind::Adt(option, vec![Arg::Ty(item)]));
                let head = self.block();
                self.goto(head);
                self.start(head);
                self.open();
                let me = if *borrowed { let t = self.target_ty(ty); it.then(Proj::Deref, t) } else { it };
                let me_ty = self.mk(TyKind::RefMut(me.ty(&self.mir)));
                let me = self.value(Rvalue::Ref(true, me), me_ty);
                let got = self.temp(option_ty);
                let callee = self.callee(next);
                self.pos = self.position(f.iter.span);
                self.call(callee, vec![me], got.clone());
                let u32_ = self.cx.types.int(Int::U(32));
                let which = self.value(Rvalue::Variant(got.clone()), u32_);
                let (some, none) = (self.block(), self.block());
                self.end(Term::Switch(which, vec![(0, none)], some));
                self.start(none);
                self.leave(self.scopes.len() - 1);
                self.goto(done);
                self.start(some);
                let step = self.block();
                let payload = got.then(Proj::Variant(1), option_ty).then(Proj::Field(0), item);
                self.element(f, &payload, step, done);
                self.close();
                self.goto(step);
                self.start(step);
                self.goto(head);
            }
        }
        self.start(done);
        self.close();
    }
    /// Runs the body of a loop for an element.
    fn element(&mut self, f: &'b hir::For, item: &Place, next: Bb, done: Bb) {
        let scope = self.scopes.len() - 1;
        self.forget(&f.pat);
        self.bind(&f.pat, item, false, Some(scope));
        self.loops.push(LoopTarget { id: f.id, next, done, depth: scope });
        self.nested(&f.body);
        self.loops.pop();
    }
    /// The start, the end and whether the end belongs to a range.
    fn range_parts(&mut self, e: &'b Expr) -> (Operand, Operand, Operand) {
        let bool_ = self.bool();
        if let ExprKind::Range { lo, hi, inclusive } = &*e.kind {
            let [a, b] = self.operands([lo, hi]);
            return (a, b, self.int(*inclusive as u128, bool_));
        }
        let r = self.looked_at(e);
        let t = self.field_ty(r.ty(&self.mir), 0, 0);
        let part = |i: u32, t: Ty| Operand::Copy(r.then(Proj::Field(i), t));
        (part(0, t), part(1, t), part(2, bool_))
    }

    // ---- patterns ----

    /// The names of a pattern get new locals, as when a loop comes to it again.
    fn forget(&mut self, p: &Pat) {
        match &p.kind {
            PatKind::Bind(l, _) => self.vars[*l as usize] = None,
            PatKind::Deref(p) => self.forget(p),
            PatKind::Tuple(e) | PatKind::Or(e) => e.iter().for_each(|p| self.forget(p)),
            PatKind::Variant(_, _, x) => x.iter().for_each(|x| self.forget(&x.1)),
            _ => {}
        }
    }

    /// Binds the names of a pattern to the parts of a place that it matches. `peek` leaves the
    /// place as it is, for a guard. New locals end with the scope given.
    fn bind(&mut self, p: &Pat, at: &Place, peek: bool, scope: Option<usize>) {
        match &p.kind {
            PatKind::Bind(l, mode) => {
                let ty = self.ty(p.ty);
                let new = self.vars[*l as usize].is_none();
                let to = self.variable(*l, ty);
                if let (true, Some(s)) = (new, scope) {
                    self.scopes[s].entries.push((Entry::Local(to.local), [None; 2]));
                }
                let r = match mode {
                    Mode::Value if peek => Rvalue::Use(Operand::Copy(at.clone())),
                    Mode::Value => Rvalue::Use(self.take(at.clone())),
                    Mode::Ref => Rvalue::Ref(false, at.clone()),
                    Mode::RefMut => Rvalue::Ref(true, at.clone()),
                };
                self.assign(to, r);
            }
            PatKind::Deref(x) => {
                let t = self.target_ty(at.ty(&self.mir));
                self.bind(x, &at.then(Proj::Deref, t), peek, scope);
            }
            PatKind::Tuple(e) => {
                for (i, x) in e.iter().enumerate() {
                    let t = self.field_ty(at.ty(&self.mir), 0, i as u32);
                    self.bind(x, &at.then(Proj::Field(i as u32), t), peek, scope);
                }
                self.opened(p, at, 0, peek);
            }
            PatKind::Variant(d, i, fields) => {
                let t = at.ty(&self.mir);
                let base = if self.cx.def(*d).kind == DefKind::Enum { at.then(Proj::Variant(*i), t) } else { at.clone() };
                for (k, x) in fields {
                    let ft = self.field_ty(t, *i, *k);
                    self.bind(x, &base.then(Proj::Field(*k), ft), peek, scope);
                }
                self.opened(p, at, *i, peek);
            }
            PatKind::Or(alts) => self.bind(&alts[0], at, peek, scope),
            PatKind::Error => self.give_up("this has an error"),
            PatKind::Wild | PatKind::Int(_) | PatKind::Str(_) | PatKind::Range(..) => {}
        }
    }

    /// Notes that a pattern has taken a linear value apart, unless it only looks at one through a
    /// borrow.
    fn opened(&mut self, p: &Pat, at: &Place, variant: u32, peek: bool) {
        let owned = !at.steps.iter().any(|s| matches!(s.0, Proj::Deref | Proj::Index(_)));
        if !self.concrete && !peek && owned && self.cx.is_linear(at.ty(&self.mir), &self.generics) {
            let before = self.pos;
            self.pos = self.position(p.span);
            self.push(StmtKind::Open(at.clone(), variant));
            self.pos = before;
        }
    }

    /// Goes on if a place matches a pattern, and to `other` if not.
    fn test(&mut self, p: &Pat, at: &Place, other: Bb) {
        let ty = at.ty(&self.mir);
        match &p.kind {
            PatKind::Error => self.give_up("this has an error"),
            PatKind::Wild | PatKind::Bind(..) => {}
            PatKind::Deref(x) => {
                let t = self.target_ty(ty);
                self.test(x, &at.then(Proj::Deref, t), other);
            }
            PatKind::Tuple(e) => {
                for (i, x) in e.iter().enumerate() {
                    let t = self.field_ty(ty, 0, i as u32);
                    self.test(x, &at.then(Proj::Field(i as u32), t), other);
                }
            }
            PatKind::Variant(d, i, fields) => {
                let mut base = at.clone();
                if self.cx.def(*d).kind == DefKind::Enum {
                    if self.cx.variants(*d).len() > 1 {
                        let u32_ = self.cx.types.int(Int::U(32));
                        let which = self.value(Rvalue::Variant(at.clone()), u32_);
                        let yes = self.block();
                        self.end(Term::Switch(which, vec![(*i as u128, yes)], other));
                        self.start(yes);
                    }
                    base = at.then(Proj::Variant(*i), ty);
                }
                for (k, x) in fields {
                    let t = self.field_ty(ty, *i, *k);
                    self.test(x, &base.then(Proj::Field(*k), t), other);
                }
            }
            PatKind::Int(v) => {
                let yes = self.block();
                self.end(Term::Switch(Operand::Copy(at.clone()), vec![(*v, yes)], other));
                self.start(yes);
            }
            PatKind::Range(a, b) => {
                for (op, v) in [(BinOp::Ge, *a), (BinOp::Le, *b)] {
                    let bound = self.int(v, ty);
                    let holds = self.compare(op, Operand::Copy(at.clone()), bound);
                    let yes = self.block();
                    self.end(Term::Switch(holds, vec![(0, other)], yes));
                    self.start(yes);
                }
            }
            PatKind::Str(s) => {
                let equal = self.library("core.str.same", Vec::new());
                let (a, b, bool_) = (Operand::Copy(at.clone()), self.text(s), self.bool());
                let same = self.call_value(Callee::Direct(equal), vec![a, b], bool_);
                let yes = self.block();
                self.end(Term::Switch(same, vec![(0, other)], yes));
                self.start(yes);
            }
            PatKind::Or(alts) => {
                let yes = self.block();
                for a in alts {
                    let next = self.block();
                    self.test(a, at, next);
                    self.goto(yes);
                    self.start(next);
                }
                self.goto(other);
                self.start(yes);
            }
        }
    }

    fn match_(&mut self, m: &'b hir::Match, to: Option<Place>) {
        let from = self.looked_at(&m.scrutinee);
        let done = self.block();
        for a in &m.arms {
            self.pos = self.position(a.span);
            self.open();
            self.forget(&a.pat);
            let scope = self.scopes.len() - 1;
            let body = self.block();
            for p in choices(&a.pat) {
                let other = self.block();
                self.test(&p, &from, other);
                if let Some(g) = &a.guard {
                    self.bind(&p, &from, true, Some(scope));
                    let watch = (!self.concrete).then(|| {
                        let t = self.mk(TyKind::Ref(from.ty(&self.mir)));
                        let l = self.local(t, None);
                        self.push(StmtKind::Watch(l, from.clone()));
                        Place::of(l)
                    });
                    let holds = self.condition(g);
                    if let Some(w) = watch {
                        self.discarded_copy(w);
                    }
                    let yes = self.block();
                    self.end(Term::Switch(holds, vec![(0, other)], yes));
                    self.start(yes);
                }
                self.bind(&p, &from, false, Some(scope));
                self.goto(body);
                self.start(other);
            }
            let next = self.at;
            self.start(body);
            match (&a.body, &to) {
                (ArmBody::Block(b), _) => self.nested(b),
                (ArmBody::Expr(e), Some(to)) => {
                    self.open();
                    self.into(to.clone(), e);
                    self.close();
                }
                (ArmBody::Expr(e), None) => {
                    self.open();
                    self.discard(e);
                    self.close();
                }
            }
            self.close();
            self.goto(done);
            self.start(next);
        }
        self.end(Term::Unreachable);
        self.start(done);
    }

    /// Reads a place to no end but to need it here.
    fn discarded_copy(&mut self, p: Place) {
        let to = self.temp(p.ty(&self.mir));
        self.assign(to, Rvalue::Use(Operand::Copy(p)));
    }

    /// The place that an expression names, or one that holds its value, for a pattern to look at.
    fn looked_at(&mut self, e: &'b Expr) -> Place {
        self.place(e)
    }

    // ---- expressions ----

    fn discard(&mut self, e: &'b Expr) {
        let ty = self.ty(e.ty);
        if self.is_place(e) {
            self.place(e);
            return;
        }
        let to = self.temp(ty);
        self.into(to, e);
    }
    fn is_place(&self, e: &Expr) -> bool {
        matches!(&*e.kind, ExprKind::Local(_) | ExprKind::Static(_) | ExprKind::Field(..) | ExprKind::Index(..) | ExprKind::Deref(_))
    }

    /// The operands of an operation, evaluated from left to right (TYP-4).
    fn operands<const N: usize>(&mut self, es: [&'b Expr; N]) -> [Operand; N] {
        let list = self.operand_list(&es);
        list.try_into().unwrap_or_else(|_| unreachable!("one operand for each expression"))
    }
    fn operand_list(&mut self, es: &[&'b Expr]) -> Vec<Operand> {
        (0..es.len())
            .map(|i| {
                let o = self.operand(es[i]);
                if self.can_wait(&es[i + 1..]) { o } else { self.copied(o) }
            })
            .collect()
    }

    /// Whether an operand can be read after the later ones. It is read before them if they may change it. Borrows change nothing, so
    /// they matter only to the check.
    fn can_wait(&self, later: &[&Expr]) -> bool {
        later.iter().all(|e| quiet(e) && (self.concrete || !lends(e) && !self.is_slice_of_mut(e)))
    }
    fn is_slice_of_mut(&self, e: &Expr) -> bool {
        matches!(&*e.kind, ExprKind::Slice(..)) && matches!(&*self.kind(self.ty(e.ty)), TyKind::SpanMut(_))
    }

    pub fn operand(&mut self, e: &'b Expr) -> Operand {
        let ty = self.ty(e.ty);
        match &*e.kind {
            ExprKind::Int(v) => Operand::Const(Constant::Int(*v), ty),
            ExprKind::Float(v) => Operand::Const(Constant::Float(*v), ty),
            ExprKind::Str(s) => Operand::Const(Constant::Str(s.clone()), ty),
            ExprKind::Bytes(s) => Operand::Const(Constant::Bytes(s.clone()), ty),
            ExprKind::ConstParam(c) => match subst_const(c, &self.args) {
                Const::Value(v) => Operand::Const(Constant::Int(v as u128), ty),
                _ => Operand::Const(Constant::Unknown, ty),
            },
            ExprKind::Fn(d, args) => Operand::Const(Constant::Fn(Instance::Fn(*d, self.subst_args(args))), ty),
            // Its end is no event, so nothing has to hold it.
            ExprKind::New(_, v, ..) if self.layouts.is_choice(ty) && !self.needs_drop(ty) => Operand::Const(Constant::Variant(*v), ty),
            ExprKind::Coerce(Coercion::Pointer, x) => match &*self.kind(self.ty(x.ty)) {
                TyKind::Closure(c, args) => Operand::Const(Constant::Fn(Instance::Bare(*c, args.clone())), ty),
                _ => self.operand(x),
            },
            _ if self.is_place(e) => {
                let p = self.place(e);
                self.take(p)
            }
            _ => {
                self.pos = self.position(e.span);
                let to = self.temp(ty);
                self.into(to.clone(), e);
                self.take(to)
            }
        }
    }

    pub fn place(&mut self, e: &'b Expr) -> Place {
        let ty = self.ty(e.ty);
        match &*e.kind {
            ExprKind::Local(l) => match &self.vars[*l as usize] {
                Some(p) => p.clone(),
                None => {
                    self.give_up("this name has no place");
                    self.temp(ty)
                }
            },
            ExprKind::Static(d) => {
                let mutable = self.cx.def(*d).node.flag(opoka_tree::field::STATIC_MUTABLE);
                let pointer = self.mk(if mutable { TyKind::PtrMut(ty) } else { TyKind::Ptr(ty) });
                let p = self.temp(pointer);
                self.assign(p.clone(), Rvalue::Use(Operand::Const(Constant::Static(*d), pointer)));
                p.then(Proj::Deref, ty)
            }
            ExprKind::Field(b, i) => {
                let p = self.place(b);
                p.then(Proj::Field(*i), ty)
            }
            ExprKind::Deref(b) => {
                let p = self.place(b);
                p.then(Proj::Deref, ty)
            }
            ExprKind::Index(b, i) => {
                let p = self.place(b);
                let known = matches!((&*self.kind(p.ty(&self.mir)), &*i.kind), (TyKind::Array(_, Const::Value(n)), ExprKind::Int(at)) if *at < *n as u128);
                let i = self.operand(i);
                let i = self.copied(i);
                let i = self.hold(i);
                self.pos = self.position(e.span);
                let count = match &*self.kind(p.ty(&self.mir)) {
                    TyKind::Array(_, Const::Value(n)) => self.size(*n),
                    TyKind::Array(..) => Operand::Const(Constant::Unknown, self.usize()),
                    _ => {
                        let usize_ = self.usize();
                        self.value(Rvalue::ViewLen(Operand::Copy(p.clone())), usize_)
                    }
                };
                // The checker has compared a number that stands in the program with the length of an array.
                if !known {
                    let inside = self.compare(BinOp::Lt, Operand::Copy(i.clone()), count);
                    self.assert(inside, Trap::Index);
                }
                p.then(Proj::Index(i.local), ty)
            }
            _ => {
                self.pos = self.position(e.span);
                let to = self.temp(ty);
                self.into(to.clone(), e);
                to
            }
        }
    }

    /// Evaluates an expression into a place that holds nothing.
    pub fn into(&mut self, to: Place, e: &'b Expr) {
        let pos = self.position(e.span);
        self.pos = pos;
        let ty = self.ty(e.ty);
        match &*e.kind {
            ExprKind::Error => self.give_up("this has an error"),
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bytes(_) | ExprKind::ConstParam(_) | ExprKind::Fn(..) => {
                let o = self.operand(e);
                self.assign(to, Rvalue::Use(o));
            }
            ExprKind::Local(_) | ExprKind::Static(_) | ExprKind::Field(..) | ExprKind::Index(..) | ExprKind::Deref(_) => {
                let o = self.operand(e);
                self.pos = pos;
                self.assign(to, Rvalue::Use(o));
            }
            ExprKind::Const(d, args) => {
                let inst = self.constant(*d, args);
                self.call(Callee::Direct(inst), Vec::new(), to);
            }
            ExprKind::Ref(exclusive, x) => {
                let p = self.place(x);
                self.pos = pos;
                self.assign(to, Rvalue::Ref(*exclusive, p));
            }
            ExprKind::Receiver(x) => {
                let p = self.place(x);
                self.pos = pos;
                self.assign(to, Rvalue::Ref(true, p));
            }
            ExprKind::Neg(x) => {
                let o = self.operand(x);
                self.pos = pos;
                let float = matches!(&*self.kind(ty), TyKind::Float(_));
                self.assign(to, if float { Rvalue::Neg(o) } else { Rvalue::CheckedNeg(o) });
            }
            ExprKind::Not(x) => {
                let o = self.operand(x);
                self.assign(to, Rvalue::Not(o));
            }
            ExprKind::Binary(op, a, b) => {
                let [a, b] = self.operands([a, b]);
                self.pos = pos;
                let r = if matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) { Rvalue::Binary(*op, a, b) } else { self.arithmetic(*op, a, b) };
                self.assign(to, r);
            }
            ExprKind::Logic(and, a, b) => {
                let a = self.operand(a);
                let (yes, no) = self.branch(a);
                let done = self.block();
                let bool_ = self.bool();
                let (more, known) = if *and { (yes, no) } else { (no, yes) };
                self.start(known);
                let v = self.int(!*and as u128, bool_);
                self.assign(to.clone(), Rvalue::Use(v));
                self.goto(done);
                self.start(more);
                self.into(to, b);
                self.goto(done);
                self.start(done);
            }
            ExprKind::Cond(c, a, b) => {
                let c = self.operand(c);
                let (_, no) = self.branch(c);
                let done = self.block();
                self.into(to.clone(), a);
                self.goto(done);
                self.start(no);
                self.into(to, b);
                self.goto(done);
                self.start(done);
            }
            ExprKind::Range { lo, hi, inclusive } => {
                let [a, b] = self.operands([lo, hi]);
                let bool_ = self.bool();
                let i = self.int(*inclusive as u128, bool_);
                self.assign(to, Rvalue::New(0, vec![(0, a), (1, b), (2, i)]));
            }
            ExprKind::Slice(v, r) => self.slice(to, v, r, pos),
            ExprKind::Tuple(x) => {
                let parts = self.operand_list(&x.iter().collect::<Vec<_>>());
                self.assign(to, Rvalue::New(0, (0..).zip(parts).collect()));
            }
            ExprKind::Array(x) => {
                let parts = self.operand_list(&x.iter().collect::<Vec<_>>());
                self.assign(to, Rvalue::Array(parts));
            }
            ExprKind::Repeat(x, n) => {
                let n = match subst_const(n, &self.args) {
                    Const::Value(n) => n,
                    _ if self.concrete => return self.give_up("this length is not known"),
                    _ => 1,
                };
                if let ExprKind::Const(d, args) = &*x.kind {
                    let constant = self.constant(*d, args);
                    return self.assign(to, Rvalue::Constants(constant, n));
                }
                let t = self.ty(x.ty);
                if n == 0 && !self.is_copy(t) {
                    // The array does not take the value, so it is destroyed like every temporary one.
                    let v = self.temp(t);
                    self.into(v, x);
                    return self.assign(to, Rvalue::Array(Vec::new()));
                }
                let v = self.operand(x);
                self.assign(to, Rvalue::Repeat(v, n));
            }
            ExprKind::New(_, variant, _, fields) => {
                let parts = self.operand_list(&fields.iter().map(|x| &x.1).collect::<Vec<_>>());
                self.assign(to, Rvalue::New(*variant, fields.iter().map(|x| x.0).zip(parts).collect()));
            }
            ExprKind::Closure(_, _, captures) => {
                let parts = self.operand_list(&captures.iter().collect::<Vec<_>>());
                self.assign(to, Rvalue::New(0, (0..).zip(parts).collect()));
            }
            ExprKind::Format(pieces) => self.format(to, pieces, ty),
            ExprKind::Match(m) => self.match_(m, Some(to)),
            ExprKind::Jump(s) => self.statement(s),
            ExprKind::Todo(note) => self.end(Term::Trap(Trap::Hole(note.clone()))),
            ExprKind::Coerce(c, x) => self.coerce(to, c, x, pos),
            ExprKind::Try(x) => {
                let before = std::mem::replace(&mut self.failure, Failure::Out);
                self.into(to, x);
                self.failure = before;
            }
            ExprKind::Catch(x, binder, handler) => self.catch(to, x, *binder, handler),
            ExprKind::OrElse(x, handler) => {
                let option = self.looked_at(x);
                let u32_ = self.cx.types.int(Int::U(32));
                let which = self.value(Rvalue::Variant(option.clone()), u32_);
                let (some, none, done) = (self.block(), self.block(), self.block());
                self.end(Term::Switch(which, vec![(0, none)], some));
                self.start(some);
                let option_ty = option.ty(&self.mir);
                let payload = option.then(Proj::Variant(1), option_ty).then(Proj::Field(0), ty);
                let v = self.take(payload);
                self.assign(to.clone(), Rvalue::Use(v));
                self.goto(done);
                self.start(none);
                self.handler(to, handler);
                self.goto(done);
                self.start(done);
            }
            ExprKind::Call(callee, args, fails) => {
                // What never returns puts nothing into the place where a value was wanted.
                let never = e.never
                    && match callee {
                        hir::Callee::Fn(d, _) | hir::Callee::Method(_, d, _) => *self.kind(self.cx.sig(*d).ty.ret) == TyKind::Never,
                        hir::Callee::Value(_, _, sig) => *self.kind(sig.ret) == TyKind::Never,
                        _ => false,
                    };
                let to = if never { Place::of(self.local(self.cx.types.never(), None)) } else { to };
                self.call_expr(to, callee, args, *fails, pos)
            }
        }
    }

    fn handler(&mut self, to: Place, h: &'b Handler) {
        match h {
            Handler::Expr(e) => self.into(to, e),
            Handler::Block(b) => {
                self.nested(b);
                // It can end only if the value is `()` (ERR-6).
                if to.ty(&self.mir) == self.cx.types.unit() {
                    self.assign(to, Rvalue::New(0, Vec::new()));
                }
            }
        }
    }

    fn catch(&mut self, to: Place, x: &'b Expr, binder: Option<hir::LocalId>, handler: &'b Handler) {
        let ExprKind::Call(_, _, Some(error)) = &*x.kind else { return self.give_up("this handler has no failing call") };
        let error = self.ty(*error);
        let failed = self.block();
        let name = binder.and_then(|l| self.names.get(l as usize)).map(|n| n.0.clone());
        let local = self.local(error, name.as_deref());
        let target = Failure::Handler(failed, Place::of(local), self.scopes.len());
        let before = std::mem::replace(&mut self.failure, target);
        self.into(to.clone(), x);
        self.failure = before;
        let done = self.block();
        self.goto(done);
        self.start(failed);
        self.open();
        self.schedule(local);
        if let Some(l) = binder {
            self.vars[l as usize] = Some(Place::of(local));
        }
        self.handler(to, handler);
        self.close();
        self.goto(done);
        self.start(done);
    }

    fn coerce(&mut self, to: Place, c: &'b Coercion, x: &'b Expr, pos: Pos) {
        let from = self.ty(x.ty);
        let target = to.ty(&self.mir);
        match c {
            Coercion::Same => {
                if let (TyKind::RefMut(e), TyKind::Ref(_)) = (&*self.kind(from), &*self.kind(target)) {
                    let (p, e) = (self.place(x), *e);
                    let e = self.cx.types.plain(e);
                    self.assign(to, Rvalue::Ref(false, p.then(Proj::Deref, e)));
                } else {
                    self.into(to, x);
                }
            }
            Coercion::Count => {
                let y = self.operand(x);
                self.pos = pos;
                let v = self.shift_count(y, target);
                self.assign(to, Rvalue::Use(v));
            }
            Coercion::Reborrow => {
                let p = self.place(x);
                self.pos = pos;
                let r = self.reborrow(p, from);
                self.assign(to, r);
            }
            Coercion::Dyn(r) => {
                let r = self.subst_trait(r);
                let o = self.operand(x);
                if let TyKind::Adt(_, _) = &*self.kind(from) {
                    // A box: its pointer gets the table, and the allocator stays.
                    let from_place = self.hold(o);
                    let (thin, fat) = (self.field_ty(from, 0, 0), self.field_ty(target, 0, 0));
                    let p = self.value(Rvalue::Dyn(Operand::Copy(from_place.then(Proj::Field(0), thin)), r), fat);
                    let source_ty = self.field_ty(from, 0, 1);
                    let source = from_place.then(Proj::Field(1), source_ty);
                    self.assign(to, Rvalue::New(0, vec![(0, p), (1, Operand::Copy(source))]));
                    // The old box is empty now, and must not be destroyed.
                    let old = self.local(from, None);
                    self.assign(Place::of(old), Rvalue::Use(Operand::Move(from_place)));
                } else {
                    self.assign(to, Rvalue::Dyn(o, r));
                }
            }
            Coercion::Callable => {
                let o = self.operand(x);
                let what = self.target_ty(from);
                self.assign(to, Rvalue::Callable(o, what));
            }
            Coercion::Pointer => {
                let o = Operand::Const(
                    match &*self.kind(from) {
                        TyKind::Closure(c, args) => Constant::Fn(Instance::Bare(*c, args.clone())),
                        _ => Constant::Unknown,
                    },
                    target,
                );
                self.assign(to, Rvalue::Use(o));
            }
        }
    }

    /// `v[a..b]`: traps unless `a <= b <= v.len()` (TYP-18).
    fn slice(&mut self, to: Place, v: &'b Expr, r: &'b Expr, pos: Pos) {
        let ty = to.ty(&self.mir);
        let usize_ = self.usize();
        let view = self.place(v);
        let view = if let TyKind::SpanMut(_) = &*self.kind(ty) {
            let o = self.value(Rvalue::Reborrow(view), ty);
            self.hold(o)
        } else if quiet(r) { view } else { let t = view.ty(&self.mir); let o = self.value(Rvalue::Use(Operand::Copy(view)), t); self.hold(o) };
        let (lo, hi, inclusive) = self.range_parts(r);
        let (lo, mut hi) = (self.copied(lo), self.copied(hi));
        self.pos = pos;
        if !matches!(inclusive, Operand::Const(Constant::Int(0), _)) {
            let extra = self.value(Rvalue::Convert(Convert::Int, inclusive), usize_);
            let (value, over) = (self.temp(usize_), self.bool());
            let over = self.temp(over);
            self.push(StmtKind::Overflowing { op: BinOp::Add, a: hi, b: extra, value: value.clone(), overflow: over.clone() });
            let bool_ = self.bool();
            let fine = self.value(Rvalue::Not(Operand::Copy(over)), bool_);
            self.assert(fine, Trap::Slice);
            hi = Operand::Copy(value);
        }
        if let TyKind::Str = &*self.kind(ty) {
            let slice = self.library("core.str.slice", Vec::new());
            return self.call(Callee::Direct(slice), vec![Operand::Copy(view), lo, hi], to);
        }
        let element = match &*self.kind(ty) {
            TyKind::Span(e) | TyKind::SpanMut(e) => *e,
            _ => self.cx.types.error(),
        };
        let count = self.value(Rvalue::ViewLen(Operand::Copy(view.clone())), usize_);
        let ordered = self.compare(BinOp::Le, lo.clone(), hi.clone());
        self.assert(ordered, Trap::Slice);
        let inside = self.compare(BinOp::Le, hi.clone(), count);
        self.assert(inside, Trap::Slice);
        let pointer = self.mk(TyKind::Ptr(element));
        let start = self.value(Rvalue::ViewPtr(Operand::Copy(view)), pointer);
        let start = self.value(Rvalue::Offset(start, lo.clone()), pointer);
        let length = self.binary(BinOp::Sub, hi, lo, usize_);
        self.assign(to, Rvalue::View(start, length));
    }

    fn arithmetic(&mut self, op: BinOp, a: Operand, b: Operand) -> Rvalue {
        let ty = self.operand_ty(&a);
        let whole = matches!(&*self.kind(ty), TyKind::Int(_));
        match op {
            BinOp::And | BinOp::Or | BinOp::Xor => Rvalue::Binary(op, a, b),
            _ if whole => Rvalue::Checked(op, a, b),
            _ => Rvalue::Binary(op, a, b),
        }
    }

    /// The value of a constant, or of an implementation's version of a trait's constant.
    fn constant(&mut self, d: DefId, args: &[Arg]) -> Instance {
        let args = self.subst_args(args);
        let parent = self.cx.def(d).parent.filter(|p| self.cx.def(*p).kind == DefKind::Trait);
        if let Some(t) = parent {
            let r = TraitRef { def: t, args: args.clone() };
            if let Some(opoka_types::cx::Proof::Impl(i, own)) = self.cx.prove(&r, &self.env) {
                let name = self.cx.def(d).name;
                if let Some(&m) = self.cx.def(i).members.iter().find(|m| self.cx.def(**m).name == name) {
                    return Instance::Value(m, own);
                }
            }
        }
        Instance::Value(d, args)
    }

    /// An f-string: a piece for each operand with the text before it, and one for the text at the end.
    fn format(&mut self, to: Place, pieces: &'b [Piece], ty: Ty) {
        let types = &self.cx.types;
        let (piece, spec) = (self.cx.absolute(&["core", "fmt", "Piece"]), self.cx.absolute(&["core", "fmt", "Spec"]));
        let (Some((opoka_types::cx::Res::Def(piece), _)), Some((opoka_types::cx::Res::Def(spec), _))) = (piece, spec) else { panic!("the library has no fmt") };
        let (piece_ty, spec_ty) = (types.mk(TyKind::Adt(piece, Vec::new())), types.mk(TyKind::Adt(spec, Vec::new())));
        let write_ty = self.field_ty(piece_ty, 0, 2);
        let bytes = self.bytes();
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut made = Vec::new();
        for p in pieces {
            match p {
                Piece::Text(t) => text.push_str(t),
                Piece::Value(e, r, s) => {
                    let e = self.operand(e);
                    let e = self.copied(e);
                    made.push((std::mem::take(&mut text), Some((e, self.subst_trait(r).self_ty(), s))));
                }
            }
        }
        if !text.is_empty() || made.is_empty() {
            made.push((text, None));
        }
        let count = made.len() as u64;
        for (text, value) in made {
            let text = self.text(&text);
            let (value, write, s) = match value {
                Some((e, t, s)) => {
                    let v = self.value(Rvalue::Convert(Convert::Bits, e), bytes);
                    (v, self.library("core.fmt.write_operand", vec![Arg::Ty(t)]), s.as_str())
                }
                None => (self.int(0, bytes), self.library("core.fmt.write_nothing", Vec::new()), ""),
            };
            let spec = match self.spec(s) {
                Some(parts) => self.value(Rvalue::New(0, parts), spec_ty),
                None => return self.give_up(format!("`{s}` is not a format; the forms are described in `core.fmt`")),
            };
            let write = Operand::Const(Constant::Fn(write), write_ty);
            parts.push(self.value(Rvalue::New(0, vec![(0, text), (1, value), (2, write), (3, spec)]), piece_ty));
        }
        let array_ty = self.mk(TyKind::Array(piece_ty, Const::Value(count)));
        let array = self.temp(array_ty);
        self.assign(array.clone(), Rvalue::Array(parts));
        let first = self.field_ty(ty, 0, 0);
        let pointer = self.value(Rvalue::Address(array), first);
        let count = self.size(count);
        self.assign(to, Rvalue::New(0, vec![(0, pointer), (1, count)]));
    }

    /// The fields of a `Spec`, from the text after `:`.
    fn spec(&mut self, text: &str) -> Option<Vec<(u32, Operand)>> {
        let s = hir::Spec::parse(text)?;
        let (u8_, u32_, bool_, char_) = (self.cx.types.int(Int::U(8)), self.cx.types.int(Int::U(32)), self.bool(), self.mk(TyKind::Char));
        let values = [
            (s.fill as u128, char_), (s.align as u128, u8_), (s.plus as u128, bool_), (s.zeros as u128, bool_), (s.width as u128, u32_),
            (s.precision as u128, u32_), (s.base as u128, u8_), (s.upper as u128, bool_),
        ];
        Some((0..).zip(values).map(|(i, (v, t))| (i, self.int(v, t))).collect())
    }

    // ---- calls ----

    /// Who a call calls, when that is a function or a method of a trait.
    fn callee(&mut self, c: &hir::Callee) -> Callee {
        match c {
            hir::Callee::Fn(d, args) => {
                let foreign = self.cx.def(*d).parent.is_some_and(|p| self.cx.def(p).kind == DefKind::Extern);
                if foreign { Callee::Foreign(*d) } else { Callee::Direct(Instance::Fn(*d, self.subst_args(args))) }
            }
            hir::Callee::Method(r, m, own) => {
                let r = self.subst_trait(r);
                let own = self.subst_args(own);
                self.method(&r, *m, own)
            }
            _ => unreachable!("the caller handles values and operations"),
        }
    }

    /// What a program without a system gives the library: the function that ends it when it traps, and the
    /// allocator behind `Global`, which is the first argument of its methods.
    fn given(&mut self, d: DefId) -> Option<(Callee, Option<Operand>)> {
        let (role, method, why) = match self.cx.def(d).name {
            "handle_trap" => ("trap_handler", None, "it can trap"),
            "global_allocate" => ("global_allocator", Some("allocate"), "it uses memory of `Global`"),
            "global_deallocate" => ("global_allocator", Some("deallocate"), "it uses memory of `Global`"),
            _ => return None,
        };
        let Some(&found) = self.cx.marked(role).first() else {
            if self.concrete {
                self.give_up(format!("nothing in this program is marked `@{role}`, and {why} (ATT-8)"));
            }
            return Some((Callee::Foreign(d), None));
        };
        let Some(method) = method else { return Some((Callee::Direct(Instance::Fn(found, Vec::new())), None)) };
        let allocator = self.cx.lang("Allocator").expect("the library has it");
        let m = *self.cx.def(allocator).members.iter().find(|m| self.cx.def(**m).name == method).expect("the trait has it");
        let t = self.cx.const_type(found);
        let me = Operand::Const(Constant::Static(found), self.mk(TyKind::Ref(t)));
        Some((self.method(&TraitRef { def: allocator, args: vec![Arg::Ty(t)] }, m, Vec::new()), Some(me)))
    }

    /// `assert(a and b)` is `assert(a)` and `assert(b)`, so that a report shows which of them is false.
    fn assert_each(&mut self, cond: &'b Expr) {
        if let ExprKind::Logic(true, a, b) = &*cond.kind {
            self.assert_each(a);
            self.assert_each(b);
            return;
        }
        let o = self.operand(cond);
        self.pos = self.position(cond.span);
        self.assert(o, Trap::Assert);
    }

    fn call_expr(&mut self, to: Place, callee: &'b hir::Callee, args: &'b [Expr], fails: Option<Ty>, pos: Pos) {
        if let (hir::Callee::Assert, [Expr { kind, .. }]) = (callee, args)
            && let ExprKind::Logic(true, ..) = &**kind {
                self.assert_each(&args[0]);
                self.pos = pos;
                return self.assign(to, Rvalue::New(0, Vec::new()));
            }
        // The exclusive borrow of a receiver comes after the arguments (MEM-16).
        let late = match args.first().map(|a| (&*a.kind, a)) {
            Some((ExprKind::Receiver(x), a)) => Some((self.place(x), self.ty(a.ty))),
            _ => None,
        };
        let value = match callee {
            hir::Callee::Value(kind, x, sig) => {
                let p = self.place(x);
                // A function pointer is read before the arguments; a closure is borrowed after them.
                let p = if args.iter().all(quiet) || !self.is_copy(p.ty(&self.mir)) { p } else { let o = self.copied(Operand::Copy(p)); self.hold(o) };
                Some((*kind, p, sig))
            }
            _ => None,
        };
        let rest: Vec<&'b Expr> = args.iter().skip(late.is_some() as usize).collect();
        // An exclusive borrow that is passed on is lent after the other arguments as well.
        let mut lent = Vec::new();
        let mut list = Vec::new();
        for (i, e) in rest.iter().enumerate() {
            match &*e.kind {
                ExprKind::Coerce(Coercion::Reborrow, x) if i + 1 < rest.len() => lent.push((i, self.place(x), self.ty(x.ty), self.ty(e.ty))),
                _ => {
                    let o = self.operand(e);
                    list.push(if self.can_wait(&rest[i + 1..]) { o } else { self.copied(o) });
                }
            }
        }
        self.pos = pos;
        if !self.concrete && (late.is_some() || value.is_some() || !lent.is_empty()) {
            // Reading an argument comes before the borrow, which matters only to the check.
            list = list.into_iter().map(|o| self.copied(o)).collect();
        }
        if !rest.iter().all(|e| quiet(e)) {
            // The arguments may have changed the view that an element of the receiver is in.
            let places = late.iter().map(|l| &l.0).chain(value.iter().map(|v| &v.1)).chain(lent.iter().map(|l| &l.1));
            for p in places.cloned().collect::<Vec<_>>() {
                self.check_again(&p);
            }
        }
        for (i, p, from, to) in lent {
            let o = self.lend_again(p, from, to);
            list.insert(i, o);
        }
        if let Some((p, t)) = late {
            let r = self.value(Rvalue::Ref(true, p), t);
            list.insert(0, r);
        }
        let done = matches!(&*self.kind(to.ty(&self.mir)), TyKind::Never);
        let scopes = self.scopes.len();
        let target = match callee {
            hir::Callee::Trap => {
                let message = list.pop().expect("`trap` has a message");
                return self.end(Term::Trap(Trap::Message(message)));
            }
            hir::Callee::Assert => {
                let cond = list.pop().expect("`assert` has a condition");
                self.assert(cond, Trap::Assert);
                return self.assign(to, Rvalue::New(0, Vec::new()));
            }
            hir::Callee::Op(op, types) => {
                let types: Vec<Ty> = types.iter().map(|t| self.ty(*t)).collect();
                return self.operation(to, *op, &types, list);
            }
            hir::Callee::Fn(d, targs) if self.cx.is_intrinsic(*d) => match self.given(*d) {
                Some((callee, me)) => {
                    list.splice(0..0, me);
                    callee
                }
                None => {
                    let targs = self.subst_args(targs);
                    return self.intrinsic(to, self.cx.def(*d).name, &targs, list, pos);
                }
            },
            hir::Callee::Value(..) => {
                let (kind, v, sig) = value.expect("evaluated above");
                let sig = Box::new(self.signature(sig));
                self.value_callee(kind, v, sig, &mut list)
            }
            _ => self.callee(callee),
        };
        let used_up = self.scopes.len() > scopes;
        let next = self.block();
        let fail = fails.map(|e| {
            let e = self.ty(e);
            match self.failure.clone() {
                Failure::Handler(b, p, _) => (p, b),
                Failure::Out => {
                    let b = self.block();
                    (Place::of(self.mir.error.unwrap_or_else(|| self.local(e, None))), b)
                }
            }
        });
        let out = fail.as_ref().filter(|_| matches!(self.failure, Failure::Out)).map(|f| f.1);
        let depth = match self.failure {
            Failure::Handler(b, _, depth) if fail.is_some() && depth < self.scopes.len() => Some((b, depth)),
            _ => None,
        };
        // Scopes that were opened since the handler end on the way to it.
        let between = depth.map(|_| self.block());
        let fail = fail.map(|(p, b)| (p, between.unwrap_or(b)));
        self.end(Term::Call(Box::new(Call { callee: target, args: list, dest: to, next: (!done).then_some(next), fail })));
        if let Some(b) = out {
            self.start(b);
            self.leaving = true;
            self.exit(Exit::Fail);
            self.leaving = false;
        }
        if let (Some(b), Some((handler, depth))) = (between, depth) {
            self.start(b);
            self.leave(depth);
            self.goto(handler);
        }
        if done {
            let dead = self.block();
            self.start(dead);
        } else {
            self.start(next);
        }
        if used_up {
            self.close();
        }
    }

    fn signature(&self, s: &FnTy) -> FnTy {
        let s = self.cx.types.subst_fn(s, &self.args);
        FnTy { params: s.params.iter().map(|t| self.ty(*t)).collect(), ret: self.ty(s.ret), fails: s.fails.map(|t| self.ty(t)), ..s }
    }

    /// Checks the indices in a place against views that may have changed.
    fn check_again(&mut self, p: &Place) {
        for k in 0..p.steps.len() {
            let view = Place { local: p.local, steps: p.steps[..k].to_vec() };
            if let (Proj::Index(i), TyKind::Span(_) | TyKind::SpanMut(_)) = (&p.steps[k].0, &*self.kind(view.ty(&self.mir))) {
                let usize_ = self.usize();
                let count = self.value(Rvalue::ViewLen(Operand::Copy(view)), usize_);
                let inside = self.compare(BinOp::Lt, Operand::Copy(Place::of(*i)), count);
                self.assert(inside, Trap::Index);
            }
        }
    }

    /// A new exclusive borrow of what another one leads to (MEM-15).
    fn reborrow(&mut self, p: Place, from: Ty) -> Rvalue {
        if let TyKind::RefMut(_) = &*self.kind(from) {
            let e = self.target_ty(from);
            Rvalue::Ref(true, p.then(Proj::Deref, e))
        } else {
            Rvalue::Reborrow(p)
        }
    }
    fn lend_again(&mut self, p: Place, from: Ty, to: Ty) -> Operand {
        let r = self.reborrow(p, from);
        self.value(r, to)
    }

    /// A call through a value: a closure is called directly, with a borrow of itself as its first
    /// argument if its body only needs that. If the call uses the closure up, what it has captured ends with the
    /// call all the same: this opens a scope for it.
    fn value_callee(&mut self, kind: CallKind, v: Place, sig: Box<FnTy>, args: &mut Vec<Operand>) -> Callee {
        let ty = v.ty(&self.mir);
        let (shared, exclusive) = (matches!(&*self.kind(ty), TyKind::Ref(_)), matches!(&*self.kind(ty), TyKind::RefMut(_)));
        let target = if shared || exclusive { let t = self.target_ty(ty); v.then(Proj::Deref, t) } else { v };
        let inner = target.ty(&self.mir);
        let (own, callee) = match &*self.kind(inner) {
            TyKind::Closure(c, targs) => (self.cx.closures.borrow()[*c as usize].kind, Callee::Direct(Instance::Closure(*c, targs.clone()))),
            TyKind::Fn(_) => return Callee::Pointer(Operand::Copy(target), sig),
            TyKind::Callable(_) => return Callee::Callable(Operand::Copy(target), sig),
            _ => (kind, Callee::Abstract(None, sig)),
        };
        let me = match own {
            CallKind::FnOnce => self.take(target),
            _ => {
                let target = if kind == CallKind::FnOnce && !shared && !exclusive && self.needs_drop(inner) {
                    self.open();
                    let to = self.temp(inner);
                    let v = self.take(target);
                    self.assign(to.clone(), Rvalue::Use(v));
                    to
                } else {
                    target
                };
                let change = own == CallKind::FnMut;
                let t = self.mk(if change { TyKind::RefMut(inner) } else { TyKind::Ref(inner) });
                self.value(Rvalue::Ref(change, target), t)
            }
        };
        args.insert(0, me);
        callee
    }
}
