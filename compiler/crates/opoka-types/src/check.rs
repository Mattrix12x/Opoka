//! Checks the bodies of functions and closures and the values of constants, and builds their typed
//! form. This file holds what expressions and statements share, and the statements.

use crate::cx::*;
use crate::hir::*;
use crate::ty::*;
use opoka_diag::{Fix, Grade, Replacement};
use opoka_syntax::print::print_flat;
use opoka_tree::{field as f, Kind as K, Node, Span};
use std::rc::Rc;

/// A place for code that is not written yet, with what HOL-2 reports about it.
#[derive(Clone, Debug)]
pub struct Hole {
    pub module: usize,
    pub span: Span,
    pub note: Option<String>,
    pub expected: Option<Ty>,
    pub effects: Effects,
    pub names: Vec<(String, Ty)>,
}

/// What handles the failing calls of an expression (ERR-3).
pub(crate) enum Handling {
    /// With whether a failing call has been seen.
    Try(bool),
    /// The call that is handled, and the type of its error.
    Catch(*const Node, Option<Ty>),
}

pub(crate) struct Loop<'a> {
    label: Option<&'a str>,
    id: LoopId,
    breaks: bool,
}

/// A variable of a loop whose values are plain numbers, so that they are `i64`.
pub struct Counter<'a> {
    pub variable: LocalId,
    pub name: &'a str,
    /// The first of these numbers.
    pub first: &'a Node,
    pub over: &'a Node,
}

/// The variables of a loop, each with the expression of its first value, for ranges and arrays that are written out.
fn counters<'a>(pattern: &'a Node, source: &'a Node) -> Vec<(&'a str, &'a Node)> {
    match source.kind {
        K::Binary => source.node(f::BINARY_LHS).map_or(Vec::new(), |x| parts(pattern, x)),
        K::Array => source.list(f::ARRAY_ELEMS).first().map_or(Vec::new(), |x| parts(pattern, x)),
        // `(0..9).rev()` and others with the same elements.
        K::Call => match source.node(f::CALL_CALLEE).filter(|c| c.kind == K::Dot && matches!(c.text(f::DOT_MEMBER), Some("rev" | "step_by" | "skip" | "take"))) {
            Some(c) => c.node(f::DOT_BASE).map_or(Vec::new(), |b| counters(pattern, b)),
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// The names in a pattern, each with the part of a value that it gets.
fn parts<'a>(pattern: &'a Node, value: &'a Node) -> Vec<(&'a str, &'a Node)> {
    match (pattern.kind, value.kind) {
        (K::PatBind, _) => pattern.text(f::PAT_BIND_NAME).map(|n| (n, value)).into_iter().collect(),
        (K::PatTuple, K::Tuple) => pattern.list(f::PAT_TUPLE_ELEMS).iter().zip(value.list(f::TUPLE_ELEMS)).flat_map(|(p, v)| parts(p, v)).collect(),
        _ => Vec::new(),
    }
}

/// A function body or a closure body that is being checked.
pub(crate) struct Frame<'a> {
    pub locals: Vec<Local>,
    pub scopes: Vec<Vec<(&'a str, LocalId)>>,
    pub ret: Ty,
    pub fails: Option<Ty>,
    /// `None` in a closure without a clause, which has the effects of its body (EFF-9).
    pub allowed: Option<Effects>,
    pub used: Effects,
    pub reported: Effects,
    pub loops: Vec<Loop<'a>>,
    next_loop: LoopId,
    pub unsafe_depth: u32,
    pub handling: Vec<Handling>,
    /// For each `await` around this, whether a call that can suspend has been seen.
    pub awaiting: Vec<bool>,
    pub old: Vec<(LocalId, Expr)>,
    /// Variables of loops over plain numbers, such as `0..3`, and these loops. They count with `i64` only
    /// because nothing says another type.
    pub counters: Vec<Counter<'a>>,
    /// In a contract, its clause, or `old` inside `old(..)`.
    pub clause: Option<&'static str>,
    /// The value parameters, which `ensures` may only use inside `old(..)` (CTR-3).
    params: usize,
}

impl<'a> Frame<'a> {
    pub fn new(ret: Ty, fails: Option<Ty>, allowed: Option<Effects>) -> Frame<'a> {
        Frame {
            locals: Vec::new(),
            scopes: vec![Vec::new()],
            ret,
            fails,
            allowed,
            used: Effects::default(),
            reported: Effects::default(),
            loops: Vec::new(),
            next_loop: 0,
            unsafe_depth: 0,
            handling: Vec::new(),
            awaiting: Vec::new(),
            old: Vec::new(),
            counters: Vec::new(),
            clause: None,
            params: 0,
        }
    }
}

pub(crate) struct Fcx<'c, 'a> {
    pub cx: &'c Cx<'a>,
    pub owner: DefId,
    pub sc: Scope<'a>,
    pub env: Rc<Vec<Pred>>,
    pub frames: Vec<Frame<'a>>,
    /// What the closure that is read next will be called with, if that is known.
    pub given: Option<Vec<Ty>>,
    pub holes: Vec<Hole>,
    /// An expression that was checked before its turn.
    pub ready: Option<(&'a Node, Expr)>,
    /// What is looked at is the name of something for assembly, and not its value.
    pub naming: bool,
    /// A pattern chooses between cases, so a bare name may be meant as one (SYN-40).
    pub choosing: bool,
    /// The whole sum that this is a part of: `a + b + c` for `a + b`.
    pub sum: Option<&'a Node>,
    /// The expression in the braces of an f-string that is looked at.
    pub interpolated: Option<&'a Node>,
}

/// Where a checker can return to, when an expression is tried without an expected type first.
pub(crate) struct Mark {
    pub problems: usize,
    closures: usize,
    locals: usize,
    holes: usize,
    used: Effects,
    pub reported: Effects,
    handling: Option<bool>,
}

pub(crate) fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// What is borrowed, when an expression is a borrow of something: a method is called on that.
pub(crate) fn unborrowed(n: &Node) -> &Node {
    if n.kind != K::Unary || !matches!(n.word(f::UNARY_OP), Some("ref" | "ref_mut")) {
        return n;
    }
    n.node(f::UNARY_OPERAND).unwrap_or(n)
}

/// An expression as it is written, or a stand-in when it is long.
pub(crate) fn short(n: &Node) -> String {
    let text = print_flat(n);
    match text {
        text if text.len() <= 40 => text,
        text if text.starts_with('"') && text.ends_with('"') => "\"..\"".into(),
        _ => "x".into(),
    }
}

/// Whether finding a place does nothing that can be noticed, so that it can be found twice.
fn is_still(e: &Expr) -> bool {
    match &*e.kind {
        ExprKind::Local(_) | ExprKind::Static(_) => true,
        ExprKind::Field(b, _) | ExprKind::Deref(b) => is_still(b),
        _ => false,
    }
}

impl<'c, 'a> Fcx<'c, 'a> {
    pub fn new(cx: &'c Cx<'a>, owner: DefId) -> Fcx<'c, 'a> {
        Fcx { cx, owner, sc: cx.scope(owner), env: cx.preds(owner), frames: Vec::new(), given: None, holes: Vec::new(), ready: None, naming: false, choosing: false, sum: None, interpolated: None }
    }

    pub fn module(&self) -> usize {
        self.sc.module
    }
    pub fn frame(&mut self) -> &mut Frame<'a> {
        self.frames.last_mut().expect("a body is being checked")
    }
    pub fn here(&self) -> &Frame<'a> {
        self.frames.last().expect("a body is being checked")
    }
    pub fn kind(&self, t: Ty) -> Rc<TyKind> {
        self.cx.types.kind(t)
    }
    pub fn show(&self, t: Ty) -> String {
        self.cx.show(t)
    }
    pub fn report(&self, code: &'static str, at: &Node, message: impl Into<String>, hint: Option<String>) {
        self.cx.report(self.module(), code, at, message, hint);
    }
    /// A type without `static` and with its associated types replaced.
    pub fn plain(&self, t: Ty) -> Ty {
        self.cx.types.plain(self.cx.norm(t, &self.env))
    }
    pub fn is_copy(&self, t: Ty) -> bool {
        self.cx.is_copy(t, &self.env)
    }
    pub fn is_box(&self, t: Ty) -> Option<Ty> {
        match &*self.kind(t) {
            TyKind::Adt(d, args) if self.cx.is_lang(*d, "Box") => args[0].ty(),
            _ => None,
        }
    }

    // ---- building expressions ----

    pub fn mk(&self, kind: ExprKind, ty: Ty, at: &Node) -> Expr {
        Expr { kind: Box::new(kind), ty, span: at.span, never: *self.kind(ty) == TyKind::Never }
    }
    pub fn error(&self, at: &Node) -> Expr {
        self.mk(ExprKind::Error, self.cx.types.error(), at)
    }
    pub fn is_error(&self, e: &Expr) -> bool {
        self.cx.types.has_error(e.ty)
    }

    // ---- trying ----

    pub fn mark(&self) -> Mark {
        let fr = self.here();
        Mark {
            problems: self.cx.problems.borrow().len(),
            closures: self.cx.closures.borrow().len(),
            locals: fr.locals.len(),
            holes: self.holes.len(),
            used: fr.used.clone(),
            reported: fr.reported.clone(),
            handling: match fr.handling.last() {
                Some(Handling::Try(seen)) => Some(*seen),
                _ => None,
            },
        }
    }
    pub fn troubled(&self, m: &Mark) -> bool {
        self.cx.problems.borrow().len() > m.problems
    }
    pub fn back(&mut self, m: Mark) {
        self.cx.problems.borrow_mut().truncate(m.problems);
        self.cx.closures.borrow_mut().truncate(m.closures);
        self.holes.truncate(m.holes);
        let fr = self.frame();
        fr.locals.truncate(m.locals);
        fr.used = m.used;
        fr.reported = m.reported;
        if let (Some(Handling::Try(seen)), Some(before)) = (fr.handling.last_mut(), m.handling) {
            *seen = before;
        }
    }

    // ---- names ----

    pub fn lookup(&self, name: &str) -> Option<LocalId> {
        self.here().scopes.iter().rev().flat_map(|s| s.iter().rev()).find(|x| x.0 == name).map(|x| x.1)
    }
    /// Whether a name is a local of a function around this closure, which must be captured (SYN-37).
    pub fn outside(&self, name: &str) -> bool {
        let outer = self.frames.len() - 1;
        self.frames[..outer].iter().any(|fr| fr.scopes.iter().flatten().any(|x| x.0 == name))
    }
    pub fn declare(&mut self, name: &'a str, ty: Ty, mutable: bool, span: Span) -> LocalId {
        let fr = self.frame();
        let id = fr.locals.len() as LocalId;
        fr.locals.push(Local { name: name.to_string(), ty, mutable, span, changed: Default::default() });
        fr.scopes.last_mut().expect("a scope is open").push((name, id));
        id
    }
    pub fn scoped<T>(&mut self, body: impl FnOnce(&mut Self) -> T) -> T {
        self.frame().scopes.push(Vec::new());
        let out = body(self);
        self.frame().scopes.pop();
        out
    }

    // ---- effects and failures ----

    pub fn effect(&mut self, e: &Effects, at: &Node, what: &str) {
        let e = &self.cx.settled(e, &self.env);
        let fr = self.frame();
        fr.used.add(e);
        let Some(allowed) = &fr.allowed else { return };
        let over = e.beyond(allowed);
        if over.beyond(&fr.reported).is_empty() {
            return;
        }
        let mut all = allowed.clone();
        all.add(&fr.used);
        fr.reported.add(&over);
        let names: Vec<String> = over.names().iter().map(|n| format!("`{n}`")).collect();
        let s = plural(names.len());
        if fr.clause.is_some() {
            let message = format!("{what} has the effect{s} {}, and a contract may at most trap", names.join(" and "));
            return self.report("CTR-2", at, message, None);
        }
        let (message, hint) = match self.cx.def(self.owner).kind {
            DefKind::Const | DefKind::Static => (format!("{what} has the effect{s} {}, and this value is computed at compile time, where code may only trap", names.join(" and ")), None),
            _ => (format!("{what} has the effect{s} {}, which this function does not declare", names.join(" and ")), Some(format!("declare `effects {all}`"))),
        };
        let code = if hint.is_none() { "CMP-3" } else { "EFF-6" };
        let own = hint.is_some() && self.frames.len() == 1;
        // To declare more would only be another mistake.
        if own && let Some((name, most)) = self.most().filter(|m| !all.beyond(&m.1).is_empty()) {
            let without = if over.known & TRAP != 0 { "; `checked_add`, `wrapping_add`, `saturating_add` and `v.get(i)` cannot trap" } else { "" };
            let hint = format!("`{name}` may have no more than `effects {most}`, so this has to be done in another way{without}");
            return self.report(code, at, message, Some(hint));
        }
        let fix = if own { self.with_effects(&all) } else { None };
        self.report_fixed(code, at, message, hint, fix.into_iter().collect());
    }
    /// Notes a call, which is marked if it can suspend (CON-10).
    pub fn suspending(&mut self, e: &Effects, at: &Node, name: &str) {
        if e.known & SUSPEND == 0 {
            return;
        }
        match self.frame().awaiting.last_mut() {
            Some(seen) => *seen = true,
            None => self.report("CON-10", at, format!("this call of `{name}` can suspend, and is not marked"), Some("write `await` before it".into())),
        }
    }
    pub fn traps(&mut self, at: &Node, what: &str) {
        self.effect(&Effects::of(TRAP), at, what);
    }

    /// Notes a call that can fail with `error`, and checks that something handles it.
    pub fn failing(&mut self, call: &Node, error: Ty) {
        let own = self.here().fails;
        let show = self.show(error);
        let fr = self.frame();
        match fr.handling.last_mut() {
            Some(Handling::Try(seen)) => {
                *seen = true;
                match own {
                    Some(t) if t == error || self.cx.types.has_error(t) || self.cx.types.has_error(error) => {}
                    Some(t) => {
                        let t = self.show(t);
                        let hint = format!("`try` never converts an error; write `{} catch e => fail ..` with a `{t}` made from `e`", short(call));
                        self.report("ERR-4", call, format!("this call fails with `{show}`, and the function around it fails with `{t}`"), Some(hint));
                    }
                    None => {
                        let hint = format!("declare `fails {show}`, or handle the failure with `catch`");
                        self.report("ERR-4", call, "`try` passes the failure on, and this function has no `fails` clause", Some(hint));
                    }
                }
            }
            Some(Handling::Catch(handled, found)) if std::ptr::eq(*handled, call) => *found = Some(error),
            Some(Handling::Catch(..)) => {
                let hint = "bind the inner call's value with `let` first, and handle its failure there";
                self.report("ERR-6", call, "`catch` handles one call, and this is a second call that can fail", Some(hint.into()));
            }
            None => {
                let hint = match own {
                    Some(t) if t == error => format!("write `try {}` to pass the failure on, or handle it with `catch`", short(call)),
                    _ => format!("handle it: `{} catch e => ..`", short(call)),
                };
                self.report("ERR-3", call, format!("this call can fail with `{show}`, and nothing handles that"), Some(hint));
            }
        }
    }

    // ---- types where they are expected ----

    /// `e` as a value of type `to`, by a coercion of TYP-3 if its own type is another.
    pub fn coerce(&mut self, e: Expr, to: Ty, at: &Node) -> Expr {
        let to = self.cx.norm(to, &self.env);
        let e = self.as_args(e, to, at);
        let from = self.cx.norm(e.ty, &self.env);
        if from == to {
            return Expr { ty: to, ..e };
        }
        if self.cx.types.has_error(from) || self.cx.types.has_error(to) {
            return Expr { ty: to, ..e };
        }
        if *self.kind(from) == TyKind::Never {
            return Expr { ty: to, never: true, ..e };
        }
        if let Some(layers) = self.unboxed(from, to) {
            let exclusive = matches!(&*self.kind(to), TyKind::RefMut(_));
            let e = layers.into_iter().fold(e, |e, t| self.mk(ExprKind::Deref(e), t, at));
            return self.borrow(exclusive, e, at);
        }
        let borrowing = self.is_box(from).is_some_and(|t| self.cx.is_ref(t, &self.sc.generics));
        match self.coercion(from, to) {
            Some(Coercion::Dyn(r)) if borrowing => {
                self.hides_a_borrow(&r, at);
                self.error(at)
            }
            Some(c) => {
                let (span, never) = (e.span, e.never);
                Expr { kind: Box::new(ExprKind::Coerce(c, e)), ty: to, span, never }
            }
            // An exclusive borrow that nobody else has can be given up for a shared one, for as long.
            None if says_more(self.cx, from, to) || !self.is_place(&e) && self.shared_for_ever(from) == Some(to) || self.cx.looser(to) == self.cx.looser(from) && self.lasting(&e) => {
                let (span, never) = (e.span, e.never);
                Expr { kind: Box::new(ExprKind::Coerce(Coercion::Same, e)), ty: to, span, never }
            }
            None => {
                self.mismatch(from, to, at);
                self.error(at)
            }
        }
    }

    /// An expression with the type that says so if it borrows only static data.
    pub fn forever(&self, e: Expr) -> Expr {
        // The parts of a tuple that is taken apart at once are looked at one by one.
        if let ExprKind::Tuple(_) = &*e.kind
            && !matches!(&*self.kind(e.ty), TyKind::Static(_))
            && !self.lasting(&e) {
                let ExprKind::Tuple(all) = *e.kind else { unreachable!() };
                let all: Vec<Expr> = all.into_iter().map(|x| if self.is_place(&x) && !self.is_copy(x.ty) { x } else { self.forever(x) }).collect();
                let ty = self.cx.types.mk(TyKind::Tuple(all.iter().map(|x| x.ty).collect()));
                return Expr { kind: Box::new(ExprKind::Tuple(all)), ty, span: e.span, never: e.never };
            }
        if e.never || self.cx.types.has_error(e.ty) || !self.cx.borrows(self.plain(e.ty), &self.env) || !self.lasting(&e) {
            return e;
        }
        let ty = self.cx.norm(self.cx.types.mk(TyKind::Static(e.ty)), &self.env);
        if ty == self.cx.norm(e.ty, &self.env) {
            return e;
        }
        let (span, never) = (e.span, e.never);
        Expr { kind: Box::new(ExprKind::Coerce(Coercion::Same, e)), ty, span, never }
    }

    /// Whether a value borrows only static data, which it does if all that it is made of does (TYP-29). An exclusive
    /// borrow never counts: a shorter one can be made from it, and it can be used again when that has ended.
    fn lasting(&self, e: &Expr) -> bool {
        if e.never {
            return true;
        }
        match &*e.kind {
            // A block does not come to its end there.
            ExprKind::OrElse(x, h) | ExprKind::Catch(x, _, h) => return self.lasting(x) && !matches!(h, Handler::Expr(y) if !self.lasting(y)),
            ExprKind::Try(x) => return self.lasting(x),
            _ => {}
        }
        if !self.cx.borrows(self.plain(e.ty), &self.env) {
            return true;
        }
        if !self.is_copy(self.plain(e.ty)) {
            return match &*e.kind {
                ExprKind::New(.., fields) => fields.iter().all(|x| self.lasting(&x.1)),
                ExprKind::Tuple(all) | ExprKind::Array(all) => all.iter().all(|x| self.lasting(x)),
                ExprKind::Call(..) => self.lasting_call(e),
                _ => false,
            };
        }
        if matches!(&*self.kind(e.ty), TyKind::Static(_)) {
            return true;
        }
        match &*e.kind {
            ExprKind::Ref(false, place) => self.lasting_place(place),
            ExprKind::Static(_) | ExprKind::Field(..) | ExprKind::Index(..) | ExprKind::Deref(_) => self.lasting_place(e) || self.holds_static(e),
            ExprKind::Slice(v, _) | ExprKind::Coerce(_, v) | ExprKind::Repeat(v, _) => self.lasting(v),
            ExprKind::Cond(_, a, b) => self.lasting(a) && self.lasting(b),
            ExprKind::Tuple(all) | ExprKind::Array(all) => all.iter().all(|x| self.lasting(x)),
            ExprKind::New(.., fields) => fields.iter().all(|x| self.lasting(&x.1)),
            ExprKind::Call(..) => self.lasting_call(e),
            _ => false,
        }
    }

    /// The result of a function borrows only what its clause names.
    fn lasting_call(&self, e: &Expr) -> bool {
        if let ExprKind::Call(Callee::Op(Op::ArraySpan, _), args, _) = &*e.kind {
            return args.iter().all(|x| self.lasting(x));
        }
        let ExprKind::Call(Callee::Fn(d, _) | Callee::Method(_, d, _), args, _) = &*e.kind else { return false };
        // Without a clause it borrows nothing that could end.
        self.cx.clauses(*d).ret.is_none_or(|c| {
            c.iter().all(|(i, behind)| {
                let Some(mut x) = args.get(*i as usize) else { return false };
                // What a borrow of a value without a name leads to is nobody's but the function's.
                if *behind && let ExprKind::Ref(_, inner) | ExprKind::Receiver(inner) = &*x.kind && matches!(&*inner.kind, ExprKind::Call(..)) {
                    x = inner;
                }
                !matches!(&*self.kind(self.plain(x.ty)), TyKind::RefMut(_) | TyKind::SpanMut(_)) && self.lasting(x)
            })
        })
    }

    /// Whether a place is a part of a value that holds only borrows of static data.
    fn holds_static(&self, e: &Expr) -> bool {
        matches!(&*self.kind(e.ty), TyKind::Static(_))
            || match &*e.kind {
                ExprKind::Field(b, _) => self.holds_static(b),
                ExprKind::Index(b, _) => matches!(&*self.kind(self.plain(b.ty)), TyKind::Array(..)) && self.holds_static(b),
                _ => false,
            }
    }

    /// Whether a place is in an immutable static, or behind something shared that lasts as long.
    fn lasting_place(&self, e: &Expr) -> bool {
        match &*e.kind {
            ExprKind::Static(d) => !self.cx.def(*d).node.flag(f::STATIC_MUTABLE),
            // Nothing is behind a view of nothing.
            ExprKind::Array(all) => all.is_empty(),
            ExprKind::Field(b, _) | ExprKind::Coerce(Coercion::Same, b) => self.lasting_place(b),
            ExprKind::Index(b, _) | ExprKind::Deref(b) => match &*self.kind(self.plain(b.ty)) {
                TyKind::Ref(_) | TyKind::Span(_) => self.lasting(b),
                TyKind::RefMut(_) | TyKind::SpanMut(_) | TyKind::Ptr(_) | TyKind::PtrMut(_) => false,
                _ => self.lasting_place(b),
            },
            _ => false,
        }
    }

    /// A trait object in a box says nothing about what it borrows, so it borrows nothing (TYP-41).
    fn hides_a_borrow(&self, r: &TraitRef, at: &Node) {
        let (held, name) = (r.self_ty(), self.cx.def(r.def).name);
        let what = if matches!(&*self.kind(held), TyKind::Closure(..)) { "this closure".into() } else { format!("`{}`", self.show(held)) };
        let hint = match &*self.kind(held) {
            TyKind::Param(_, f) => format!("let the parameter have the type `static {f}`, which borrows nothing"),
            _ => format!("own what it needs, or use `&dyn {name}`, which borrows the value where it is"),
        };
        self.report("TYP-41", at, format!("a `Box[dyn {name}]` does not show what it borrows, and {what} may hold a borrow"), Some(hint));
    }

    fn lent_type(&self, t: Ty) -> Option<Ty> {
        match &*self.kind(self.plain(t)) {
            TyKind::Ref(x) | TyKind::RefMut(x) => Some(*x),
            _ => None,
        }
    }

    /// A borrow of boxes and borrows is given where a borrow of what they lead to is expected: what is
    /// behind each of them. An exclusive borrow leads through one box.
    fn unboxed(&self, from: Ty, to: Ty) -> Option<Vec<Ty>> {
        let (inside, exclusive) = match *self.kind(to) {
            TyKind::Ref(x) => (self.plain(x), false),
            TyKind::RefMut(x) => (self.plain(x), true),
            _ => return None,
        };
        let shared = matches!(&*self.kind(self.plain(from)), TyKind::Ref(_));
        let mut layers = vec![self.plain(self.lent_type(from)?)];
        while let Some(&last) = layers.last().filter(|t| **t != inside) {
            let next = if exclusive { self.is_box(last) } else { self.lent_type(last).or_else(|| self.is_box(last)) };
            layers.push(self.plain(next?));
        }
        (layers.len() > 1 && !(exclusive && (shared || layers.len() > 2))).then_some(layers)
    }

    pub fn is_args(&self, t: Ty) -> bool {
        matches!(&*self.kind(t), TyKind::Adt(d, _) if self.cx.is_lang(*d, "Args"))
    }

    /// A value that can be written, where the parts of an f-string are expected (TYP-3). Braces in a literal are meant as places for
    /// values, so that one is still a mistake.
    pub fn as_args(&mut self, e: Expr, to: Ty, at: &Node) -> Expr {
        let ty = self.plain(e.ty);
        if !self.is_args(to) || self.is_args(ty) || has_braces(at) || self.is_error(&e) || e.never {
            return e;
        }
        let (Some(format), Some(args)) = (self.cx.lang("Format"), self.cx.lang("Args")) else { return e };
        let r = TraitRef { def: format, args: vec![Arg::Ty(ty)] };
        if self.cx.prove(&r, &self.env).is_none() {
            return e;
        }
        let mut effects = Effects::default();
        if let Some(&m) = self.cx.def(format).members.first() {
            effects.add(&self.implementation(r.clone(), m, Vec::new()).1);
        }
        let e = Expr { ty, ..e };
        let value = self.look_at(e, at);
        let ty = self.cx.types.mk(TyKind::Adt(args, vec![Arg::Effects(effects)]));
        self.mk(ExprKind::Format(vec![Piece::Value(value, r, String::new())]), ty, at)
    }

    /// `static &T` for `static &mut T`.
    fn shared_for_ever(&self, t: Ty) -> Option<Ty> {
        let TyKind::Static(x) = *self.kind(t) else { return None };
        let TyKind::RefMut(x) = *self.kind(x) else { return None };
        Some(self.cx.types.mk(TyKind::Static(self.cx.types.mk(TyKind::Ref(x)))))
    }

    fn coercion(&self, from: Ty, to: Ty) -> Option<Coercion> {
        use TyKind as T;
        match (&*self.kind(from), &*self.kind(to)) {
            (T::Static(a), _) => {
                if *a == to { Some(Coercion::Same) } else { self.coercion(*a, to) }
            }
            // What borrows nothing borrows only static data.
            (_, T::Static(b)) if *b == from && !self.cx.is_ref(from, &self.sc.generics) => Some(Coercion::Same),
            (T::Ref(a) | T::RefMut(a), T::Ref(b)) if self.plain(*a) == *b => Some(Coercion::Same),
            (T::Ref(a) | T::RefMut(a), T::Ref(b)) | (T::RefMut(a), T::RefMut(b)) => self.unsize(*a, *b),
            (T::Adt(d, a), T::Adt(o, b)) if d == o && self.cx.is_lang(*d, "Box") && a[1..] == b[1..] => self.unsize(a[0].ty()?, b[0].ty()?),
            (T::Ref(a) | T::RefMut(a), T::Callable(want)) => {
                let (kind, sig) = self.callable(*a)?;
                (kind == CallKind::Fn && fits(&sig, want)).then_some(Coercion::Callable)
            }
            (T::Callable(a), T::Callable(b)) | (T::Fn(a), T::Fn(b)) => fits(a, b).then_some(Coercion::Same),
            (T::Closure(c, args), T::Fn(want)) => {
                let bare = self.cx.closures.borrow()[*c as usize].captures.is_empty();
                (bare && fits(&self.cx.closure_sig(*c, args), want)).then_some(Coercion::Pointer)
            }
            _ => None,
        }
    }

    fn unsize(&self, a: Ty, b: Ty) -> Option<Coercion> {
        let TyKind::Dyn(r) = &*self.kind(b) else { return None };
        let types = &self.cx.types;
        let (send, sync) = types.marked(r);
        if let TyKind::Dyn(x) = &*self.kind(a) {
            // It may forget that what it holds can be sent.
            let has = types.marked(x);
            return (x.def == r.def && x.args[1..] == r.args[1..] && has.0 >= send && has.1 >= sync).then_some(Coercion::Same);
        }
        for (asked, name) in [(send, "Send"), (sync, "Sync")] {
            if asked {
                self.cx.prove(&TraitRef { def: self.cx.lang(name)?, args: vec![Arg::Ty(a)] }, &self.env)?;
            }
        }
        let own = TraitRef { def: r.def, args: std::iter::once(Arg::Ty(a)).chain(r.args[1..].iter().cloned()).collect() };
        self.cx.prove(&own, &self.env)?;
        Some(Coercion::Dyn(own))
    }

    /// How a value of a type can be called.
    pub fn callable(&self, t: Ty) -> Option<(CallKind, FnTy)> {
        self.cx.callable(t, &self.env)
    }

    /// Checks an expression that must have a type.
    pub fn check(&mut self, n: &'a Node, ty: Ty) -> Expr {
        let e = self.expr(n, Some(ty));
        self.coerce(e, ty, n)
    }
    pub fn lower(&self, n: &Node) -> Ty {
        self.cx.norm(self.cx.lower(n, &self.sc), &self.env)
    }

    // ---- places ----

    /// Whether an expression names storage, rather than a value that has just been made (MEM-1).
    pub fn is_place(&self, e: &Expr) -> bool {
        match &*e.kind {
            ExprKind::Local(_) | ExprKind::Static(_) | ExprKind::Deref(_) => true,
            ExprKind::Index(b, _) => !matches!(&*self.kind(self.plain(b.ty)), TyKind::Array(..)) || self.is_place(b),
            ExprKind::Field(b, _) => self.is_place(b),
            _ => false,
        }
    }

    /// Whether a place is reached through a borrow, a box or a view.
    fn is_behind(&self, e: &Expr) -> bool {
        match &*e.kind {
            ExprKind::Deref(_) | ExprKind::Index(..) => true,
            ExprKind::Field(b, _) => self.is_behind(b),
            _ => false,
        }
    }

    /// The place `e`, to be changed: checks that it may be (MEM-10), and goes through the exclusive
    /// versions of `Deref` and `Index` on the way.
    pub fn exclusive(&mut self, e: Expr, at: &Node) -> Expr {
        let Expr { kind, ty, span, never } = e;
        let kind = match *kind {
            ExprKind::Local(l) => {
                let local = &self.here().locals[l as usize];
                local.changed.set(true);
                if !local.mutable {
                    let (name, declared) = (local.name.clone(), local.span);
                    let shared = matches!(&*self.kind(local.ty), TyKind::Ref(_));
                    let hint = match (&*self.kind(local.ty), (l as usize) < self.here().params) {
                        (TyKind::Ref(_), _) => format!("`{name}` is a shared borrow"),
                        (_, true) if name == "self" => "take `&mut self` instead".into(),
                        (_, true) => format!("parameters do not change; copy it into a `var`, or take `{name}: &mut {}`", self.show(local.ty)),
                        _ => format!("declare it with `var {name}` instead of `let {name}`"),
                    };
                    let message = format!("`{name}` is not mutable, so it cannot be changed or borrowed with `&mut`");
                    self.report_fixed("MEM-10", at, message, Some(hint), self.as_variable(&name, declared).filter(|_| !shared).into_iter().collect());
                }
                ExprKind::Local(l)
            }
            ExprKind::Static(d) => {
                if !self.cx.def(d).node.flag(f::STATIC_MUTABLE) {
                    self.report("MEM-10", at, format!("the static `{}` is not mutable", self.cx.def(d).name), None);
                }
                ExprKind::Static(d)
            }
            ExprKind::Field(b, i) => ExprKind::Field(self.exclusive(b, at), i),
            ExprKind::Index(b, i) => {
                let b = match &*self.kind(self.plain(b.ty)) {
                    TyKind::SpanMut(_) => self.reached(b, at),
                    TyKind::Span(_) => {
                        self.shared(at, "a `Span` is a shared view, so its elements cannot be changed; use a `SpanMut`");
                        b
                    }
                    _ => self.exclusive(b, at),
                };
                ExprKind::Index(b, i)
            }
            ExprKind::Deref(b) => ExprKind::Deref(self.behind(b, at)),
            other => other,
        };
        Expr { kind: Box::new(kind), ty, span, never }
    }

    /// What is dereferenced on the way to a place that is to be changed.
    fn behind(&mut self, b: Expr, at: &Node) -> Expr {
        match &*self.kind(self.plain(b.ty)) {
            TyKind::RefMut(_) => {
                // `*Deref.target(&x)` becomes `*DerefMut.target_mut(&mut x)`; the borrow is the call.
                self.reached(b, at)
            }
            TyKind::Ref(_) => {
                if let ExprKind::Call(Callee::Method(..) | Callee::Fn(..), _, None) = &*b.kind
                    && let Some(e) = self.exclusive_call(&b, at) {
                        return e;
                    }
                let fix = self.captured_mut(&b);
                self.report_fixed("MEM-10", at, "this is behind a shared borrow, `&`, so it cannot be changed; it needs `&mut`".into(), None, fix.into_iter().collect());
                b
            }
            _ => self.exclusive(b, at), // a Box
        }
    }

    /// The capture `&x` of a closure that changes `x`, as `&mut x`.
    fn captured_mut(&self, b: &Expr) -> Option<Fix> {
        let ExprKind::Local(l) = &*b.kind else { return None };
        let Local { name, span, .. } = &self.here().locals[*l as usize];
        let (start, end) = (span.start as usize, span.end as usize);
        let written = self.cx.modules[self.module()].text.get(start..end)?;
        (written.strip_prefix('&') == Some(name)).then(|| Fix {
            title: format!("capture `&mut {name}`"),
            grade: Grade::Auto,
            replace: vec![Replacement { start, end, text: format!("&mut {name}") }],
        })
    }

    /// The borrow or view through which something is changed. It need not be mutable itself, but it
    /// must be reached exclusively.
    pub fn reached(&mut self, e: Expr, at: &Node) -> Expr {
        let Expr { kind, ty, span, never } = e;
        let kind = match *kind {
            ExprKind::Field(b, i) => ExprKind::Field(self.reached(b, at), i),
            ExprKind::Deref(b) => ExprKind::Deref(self.behind(b, at)),
            ExprKind::Index(b, i) => {
                let b = match &*self.kind(self.plain(b.ty)) {
                    TyKind::Span(_) => {
                        self.shared(at, "this is behind a shared view, so it cannot be changed");
                        b
                    }
                    _ => self.reached(b, at),
                };
                ExprKind::Index(b, i)
            }
            other => other,
        };
        Expr { kind: Box::new(kind), ty, span, never }
    }
    fn shared(&self, at: &Node, message: &str) {
        self.report("MEM-10", at, message, None);
    }

    /// Borrows a place or a value.
    pub fn borrow(&mut self, exclusive: bool, e: Expr, at: &Node) -> Expr {
        let e = if exclusive { self.exclusive(e, at) } else { e };
        if let Some((code, why)) = self.no_borrow(&e) {
            self.report(code, at, why, Some("read it into a variable first, and borrow that".into()));
        }
        let ty = e.ty;
        let ty = self.cx.types.mk(if exclusive { TyKind::RefMut(ty) } else { TyKind::Ref(ty) });
        self.mk(ExprKind::Ref(exclusive, e), ty, at)
    }

    /// Borrows something that is only looked at, as `==` and an interpolation do.
    pub fn look_at(&mut self, e: Expr, at: &Node) -> Expr {
        let e = self.addressed(e, at);
        self.borrow(false, e, at)
    }
    /// A copy of a field that cannot be borrowed, where only its value matters.
    fn addressed(&mut self, e: Expr, at: &Node) -> Expr {
        if self.no_borrow(&e).is_none() || !self.is_copy(e.ty) {
            return e;
        }
        let ty = e.ty;
        self.mk(ExprKind::Coerce(Coercion::Same, e), ty, at)
    }

    /// Why a place cannot be borrowed: it is a field of a packed struct or of a bit layout (MEM-35, MEM-36).
    fn no_borrow(&self, e: &Expr) -> Option<(&'static str, &'static str)> {
        let (mut part, mut aligned) = (e, false);
        while let ExprKind::Field(b, _) | ExprKind::Index(b, _) = &*part.kind {
            aligned |= self.aligned(part.ty);
            if let (TyKind::Adt(d, _), ExprKind::Field(..)) = (&*self.kind(self.plain(b.ty)), &*part.kind) {
                match self.cx.layout(*d) {
                    Some(Layout::Packed) if aligned => return Some(("MEM-35", "a field of a packed struct can be misaligned, so it cannot be borrowed")),
                    Some(Layout::Bits(_)) => return Some(("MEM-36", "a field of a bit layout has no address, so it cannot be borrowed")),
                    _ => {}
                }
            }
            part = b;
        }
        None
    }
    /// Whether a type may need an alignment greater than 1.
    pub(crate) fn aligned(&self, t: Ty) -> bool {
        match &*self.kind(self.plain(t)) {
            TyKind::Bool => false,
            TyKind::Int(i) => i.size() > 1,
            TyKind::Array(e, _) => self.aligned(*e),
            TyKind::Tuple(e) => e.iter().any(|t| self.aligned(*t)),
            _ => true,
        }
    }

    // ---- statements ----

    pub fn block(&mut self, n: &'a Node) -> Block {
        self.scoped(|me| me.statements(n))
    }

    fn statements(&mut self, n: &'a Node) -> Block {
        let mut stmts = Vec::new();
        for s in n.list(f::BLOCK_STMTS) {
            if let Some(kind) = self.stmt(s) {
                stmts.push(Stmt { kind, span: s.span });
            }
        }
        Block { stmts, span: n.span }
    }

    fn stmt(&mut self, n: &'a Node) -> Option<StmtKind> {
        Some(match n.kind {
            K::Let => {
                let ty = n.node(f::LET_TYPE).map(|t| self.lower(t));
                let init = n.node(f::LET_INIT)?;
                let at = init;
                let init = self.initialiser(init, ty);
                let init = self.lent_to(init, ty, at);
                let init = if ty.is_none() && (self.is_copy(init.ty) || !self.is_place(&init)) { self.forever(init) } else { init };
                let pattern = n.node(f::LET_PATTERN)?;
                let pat = self.pattern(pattern, init.ty, Mode::Value);
                self.irrefutable(&pat, pattern);
                StmtKind::Let(pat, init)
            }
            K::Var => {
                let ty = n.node(f::VAR_TYPE).map(|t| self.lower(t));
                let name = n.text(f::VAR_NAME)?;
                match n.node(f::VAR_INIT) {
                    Some(init) => {
                        let at = init;
                        let init = self.initialiser(init, ty);
                        let init = self.lent_to(init, ty, at);
                        let ty = init.ty;
                        let id = self.declare(name, ty, true, n.span);
                        StmtKind::Let(Pat { kind: PatKind::Bind(id, Mode::Value), ty, span: n.span }, init)
                    }
                    None => {
                        let ty = ty.unwrap_or_else(|| {
                            self.report("TYP-46", n, format!("`{name}` has neither a type nor a value"), Some(format!("write `var {name}: T;` with its type")));
                            self.cx.types.error()
                        });
                        StmtKind::Declare(self.declare(name, ty, true, n.span), ty)
                    }
                }
            }
            K::Assign => return self.assign(n),
            K::ExprStmt => {
                let e = self.expr(n.node(f::EXPR_STMT_EXPR)?, None);
                self.discarded(&e, n, false);
                StmtKind::Expr(e)
            }
            K::If => self.if_stmt(n)?,
            K::Match => StmtKind::Match(Box::new(self.match_(n, None, false).0)),
            K::While => {
                let cond = self.check(n.node(f::WHILE_COND)?, self.cx.types.bool());
                let (id, body, _) = self.looped(n.text(f::WHILE_LABEL), n.node(f::WHILE_BODY)?);
                StmtKind::While(id, cond, body)
            }
            K::Loop => {
                let (id, body, breaks) = self.looped(n.text(f::LOOP_LABEL), n.node(f::LOOP_BODY)?);
                StmtKind::Loop(id, body, breaks)
            }
            K::For => return self.for_(n),
            K::Return | K::Fail | K::Break | K::Continue => self.jump(n)?,
            K::Defer => StmtKind::Defer(self.block(n.node(f::DEFER_BODY)?)),
            K::UnsafeBlock => {
                self.frame().unsafe_depth += 1;
                let b = self.block(n.node(f::UNSAFE_BLOCK_BODY)?);
                self.frame().unsafe_depth -= 1;
                StmtKind::Block(b)
            }
            K::Block => StmtKind::Block(self.block(n)),
            K::Asm => self.assembly(n)?,
            _ => return None,
        })
    }

    /// `asm("..", operands)`: what goes in and out, and whether a processor can do it (HW-3).
    fn assembly(&mut self, n: &'a Node) -> Option<StmtKind> {
        if self.here().unsafe_depth == 0 {
            self.report("UNS-3", n, "inline assembly is unsafe, and is allowed only in an `unsafe` block", None);
        }
        let mut out = Asm { template: "".into(), operands: Vec::new(), options: AsmOptions::default() };
        let (mut nodes, mut types, mut fine) = (Vec::new(), Vec::new(), true);
        // Only the checker asks for this: the optimiser takes it as something that must stay where it is.
        let mut quiet = false;
        for o in n.list(f::ASM_OPERANDS) {
            let class = o.text(f::ASM_OPERAND_CLASS).unwrap_or("");
            let words = o.texts(f::ASM_OPERAND_WORDS);
            if class == "options" {
                for w in words {
                    *match w.as_str() {
                        "noio" => &mut quiet,
                        "pure" => &mut out.options.pure,
                        "nomem" => &mut out.options.no_memory,
                        "readonly" => &mut out.options.read_only,
                        "nostack" => &mut out.options.no_stack,
                        "preserves_flags" => &mut out.options.keeps_flags,
                        "noreturn" => &mut out.options.no_return,
                        _ => {
                            self.report("HW-3", o, format!("`{w}` is no option; they are pure, noio, nomem, readonly, nostack, preserves_flags and noreturn"), None);
                            fine = false;
                            continue;
                        }
                    } = true;
                }
                continue;
            }
            let register = match words {
                [one] => match one.strip_prefix('"').and_then(|w| w.strip_suffix('"')) {
                    Some(name) => Register::Named(name.into()),
                    None if one == "sym" => Register::Symbol,
                    None => Register::Class(one.clone()),
                },
                _ => {
                    self.report("HW-3", o, format!("an operand names one register or one class, as in `{class}(reg)` or `{class}(\"eax\")`"), None);
                    fine = false;
                    continue;
                }
            };
            let given = o.node(f::ASM_OPERAND_VALUE);
            let name = register == Register::Symbol;
            self.naming = name;
            let e = given.map(|v| (v, self.expr(v, None)));
            self.naming = false;
            if let (true, Some((v, e))) = (name, &e) {
                if class != "in" {
                    self.report("HW-3", o, "a name is not changed; write `in(sym)`", None);
                    fine = false;
                } else if !matches!(*e.kind, ExprKind::Fn(..) | ExprKind::Static(_)) {
                    if !self.is_error(e) {
                        self.report("HW-3", v, "`in(sym)` takes the name of a function or of a static", None);
                    }
                    fine = false;
                }
            }
            let writes = class != "in";
            let flow = match e {
                Some((v, e)) if writes => {
                    let e = self.exclusive(e, v);
                    if !self.is_place(&e) && !self.is_error(&e) {
                        self.report("HW-3", v, "the result of assembly goes to a place, such as a variable", None);
                        fine = false;
                    }
                    if class == "inout" { AsmFlow::InOut(e) } else { AsmFlow::Out(Some(e), class == "lateout") }
                }
                Some((_, e)) => AsmFlow::In(e),
                None if matches!(class, "out" | "lateout") => AsmFlow::Out(None, class == "lateout"),
                None => {
                    self.report("HW-3", o, format!("`{class}` needs a value after the register"), None);
                    fine = false;
                    continue;
                }
            };
            let ty = match &flow {
                _ if name => None,
                AsmFlow::In(e) | AsmFlow::InOut(e) | AsmFlow::Out(Some(e), _) => {
                    let t = self.asm_type(e.ty);
                    if t.is_none() {
                        let at = given.unwrap_or(o);
                        if !self.is_error(e) {
                            self.report("HW-3", at, format!("a `{}` cannot be an operand of assembly; integers of 8, 16, 32 and 64 bits, floats and raw pointers can", self.show(e.ty)), None);
                        }
                        fine = false;
                    }
                    t
                }
                AsmFlow::Out(None, _) => None,
            };
            nodes.push(o);
            types.push(ty);
            out.operands.push(AsmOperand { register, flow });
        }
        if quiet && out.options.pure {
            self.report("HW-3", n, "`pure` assembly has no effect already, so `noio` says nothing new", None);
            fine = false;
        }
        if !out.options.pure && !quiet {
            self.effect(&Effects::of(IO), n, "inline assembly without the option `pure` or `noio`");
        }
        // Each text is a line.
        let lines: Vec<String> = n.texts(f::ASM_LINES).iter().map(|l| crate::expr::unescape(l, '"').unwrap_or_default()).collect();
        out.template = lines.join("\n").into();
        if fine {
            // What the block is for the processor. Which values it takes does not matter here.
            let operands = out.operands.iter().zip(&types).map(|(o, t)| opoka_lir::AsmOperand {
                register: match &o.register {
                    Register::Class(c) => opoka_lir::Register::Class(c.clone()),
                    Register::Named(n) => opoka_lir::Register::Named(n.clone()),
                    Register::Symbol => opoka_lir::Register::Symbol(opoka_lir::Symbol::Func(opoka_lir::Func(0))),
                },
                input: (o.register != Register::Symbol && matches!(o.flow, AsmFlow::In(_) | AsmFlow::InOut(_))).then_some(opoka_lir::Value(0)),
                output: t.filter(|_| !matches!(o.flow, AsmFlow::In(_))),
                late: matches!(o.flow, AsmFlow::Out(_, true)),
            });
            let block = opoka_lir::Asm { template: out.template.to_string(), operands: operands.collect(), options: out.options };
            if let Err(w) = opoka_asm::plan(self.cx.build.target.arch, &block, &types, &|_| "name".into()) {
                self.report("HW-3", w.operand.map_or(n, |i| nodes[i]), w.what, None);
            }
        }
        Some(StmtKind::Asm(Box::new(out)))
    }
    /// What a type is in a register, if assembly can use it.
    fn asm_type(&self, t: Ty) -> Option<opoka_lir::Type> {
        Some(match &*self.kind(self.plain(t)) {
            TyKind::Int(i) if matches!(i.bits(), 8 | 16 | 32 | 64) => opoka_lir::Type::int(i.size())?,
            TyKind::Float(32) => opoka_lir::Type::F32,
            TyKind::Float(_) => opoka_lir::Type::F64,
            TyKind::Ptr(e) | TyKind::PtrMut(e) if !matches!(&*self.kind(*e), TyKind::Dyn(_)) => opoka_lir::PTR,
            _ => return None,
        })
    }

    /// The value of a `let` or a `var`, which alone gives the type if there is no annotation.
    fn initialiser(&mut self, n: &'a Node, ty: Option<Ty>) -> Expr {
        let before = self.cx.problems.borrow().len();
        let e = self.init(n, ty);
        match ty {
            Some(t) => self.coerce(e, t, n),
            None => {
                for p in &mut self.cx.problems.borrow_mut()[before..] {
                    if p.diagnostic.code == "TYP-47" && p.diagnostic.start == n.span.start as usize && p.diagnostic.end == n.span.end as usize {
                        p.diagnostic.code = "TYP-46";
                        p.diagnostic.hint = Some("annotate the binding with its type".into());
                    }
                }
                if matches!(&*self.kind(e.ty), TyKind::Dyn(_)) {
                    self.cx.no_size(self.module(), n, e.ty, "this would hold");
                    return self.mk(ExprKind::Error, self.cx.types.error(), n);
                }
                e
            }
        }
    }

    /// An expression, or a `match` that gives a value (SYN-20).
    pub fn init(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        if n.kind != K::Match {
            return self.expr(n, want);
        }
        let (m, ty) = self.match_(n, want, true);
        self.mk(ExprKind::Match(Box::new(m)), ty, n)
    }

    /// Reports a value that nothing uses. An arm of a `match` needs a block for the statement that discards it.
    fn discarded(&mut self, e: &Expr, at: &Node, of_an_arm: bool) {
        let unit = matches!(&*self.kind(e.ty), TyKind::Tuple(t) if t.is_empty());
        // What some functions return is only for those who want it (ATT-15).
        if let ExprKind::Call(Callee::Fn(d, _) | Callee::Method(_, d, _), ..) = &*e.kind {
            let of_trait = self.cx.def(*d).parent.and_then(|p| crate::repair::method_of_trait(self.cx, p, self.cx.def(*d).name));
            if [Some(*d), of_trait].into_iter().flatten().any(|d| self.cx.attribute(d, "discardable").is_some()) {
                return;
            }
        }
        if !unit && !e.never && !self.is_error(e) {
            let message = format!("this gives a `{}` that nothing uses", self.show(e.ty));
            let (start, end, title) = (at.span.start as usize, at.span.end as usize, "discard it with `let _ = `".to_string());
            let mut replace = vec![Replacement { start, end: start, text: if of_an_arm { "{ let _ = ".into() } else { "let _ = ".into() } }];
            if of_an_arm {
                replace.push(Replacement { start: end, end, text: "; }".into() });
            }
            let fix = Fix { title, grade: Grade::Review, replace };
            self.report_fixed("ERR-9", at, message, Some("write `let _ = ..;` to discard it on purpose".into()), vec![fix]);
        }
    }

    fn assign(&mut self, n: &'a Node) -> Option<StmtKind> {
        let place = n.node(f::ASSIGN_PLACE)?;
        let value = n.node(f::ASSIGN_VALUE)?;
        let to = self.place(place);
        if !self.is_place(&to) && !self.is_error(&to) {
            self.report("SYN-17", place, "this is a value, not a place that can be assigned", None);
            return None;
        }
        let to = self.starred(to, place, value, n.word(f::ASSIGN_OP) == Some("set"));
        let to = self.exclusive(to, place);
        let op = match n.word(f::ASSIGN_OP)? {
            "set" => {
                let v = self.init(value, Some(to.ty));
                let v = self.coerce(v, to.ty, value);
                let v = self.lent_to(v, Some(to.ty), value);
                return Some(StmtKind::Assign(to, v));
            }
            "add" => BinOp::Add,
            "sub" => BinOp::Sub,
            "mul" => BinOp::Mul,
            "div" => BinOp::Div,
            "rem" => BinOp::Rem,
            "and" => BinOp::And,
            "or" => BinOp::Or,
            "xor" => BinOp::Xor,
            "shl" => BinOp::Shl,
            _ => BinOp::Shr,
        };
        let v = self.expr(value, Some(to.ty));
        if let Some(method) = self.of_number(op, to.ty) {
            let v = if matches!(op, BinOp::Shl | BinOp::Shr) { self.count(v, self.cx.types.int(Int::U(32)), value) } else { self.coerce(v, to.ty, value) };
            if is_still(&to) {
                let new = self.number(method, to.clone(), v, n);
                return Some(StmtKind::Assign(to, new));
            }
            // What finds the place happens once, so the place is held: `let v = ..; let p = &mut ..; *p = p.plus(v);`.
            let (by, ty) = (v.ty, to.ty);
            let place = self.cx.types.mk(TyKind::RefMut(ty));
            let held = self.mk(ExprKind::Ref(true, to), place, n);
            let mut stmts = Vec::new();
            let v = self.held(v, by, n, &mut stmts);
            let p = self.held(held, place, n, &mut stmts);
            let behind = self.mk(ExprKind::Deref(p), ty, n);
            let new = self.number(method, behind.clone(), v, n);
            stmts.push(Stmt { kind: StmtKind::Assign(behind, new), span: n.span });
            return Some(StmtKind::Block(Block { stmts, span: n.span }));
        }
        if op == BinOp::Add && self.is_string(to.ty) && !self.is_error(&v) {
            self.append(&v, place, value, n);
            return None;
        }
        if !self.arithmetic(op, &to, &v, n) {
            return None;
        }
        let v = self.written_out(v);
        let v = if matches!(op, BinOp::Shl | BinOp::Shr) { self.count(v, to.ty, value) } else { self.coerce(v, to.ty, value) };
        Some(StmtKind::AssignOp(op, to, v))
    }

    /// A variable without a name for a value, which `stmts` gets to declare.
    fn held(&mut self, e: Expr, ty: Ty, n: &Node, stmts: &mut Vec<Stmt>) -> Expr {
        let locals = &mut self.frame().locals;
        let id = locals.len() as LocalId;
        locals.push(Local { name: String::new(), ty, mutable: false, span: n.span, changed: Default::default() });
        stmts.push(Stmt { kind: StmtKind::Let(Pat { kind: PatKind::Bind(id, Mode::Value), ty, span: n.span }, e), span: n.span });
        self.mk(ExprKind::Local(id), ty, n)
    }

    pub fn is_string(&self, t: Ty) -> bool {
        matches!(&*self.kind(self.plain(t)), TyKind::Adt(d, _) if self.cx.is_lang(*d, "String"))
    }

    /// `s += x` for a `String`: there are methods for it.
    fn append(&self, v: &Expr, place: &Node, value: &Node, n: &Node) {
        let behind = |t: Ty| self.lent_type(t).unwrap_or(t);
        let (t, by) = (behind(v.ty), self.lent_type(v.ty).is_some());
        let written = print_flat(value);
        let bare = written.strip_prefix('&').unwrap_or(&written).to_string();
        let star = if by && !written.starts_with('&') { "*" } else { "" };
        let call = match &*self.kind(self.plain(t)) {
            TyKind::Str => format!("push_str({star}{bare})"),
            TyKind::Char => format!("push({star}{bare})"),
            _ if self.is_string(t) => format!("push_str({bare}.as_str())"),
            _ => format!("write(f\"{{{bare}}}\")"),
        };
        let new = format!("{}.{call}", print_flat(place));
        let end = value.span.end as usize;
        let fixes = if written.contains(['{', '}']) && call.starts_with("write") { Vec::new() } else { vec![Fix { title: format!("write `{new}`"), grade: Grade::Auto, replace: vec![Replacement { start: place.span.start as usize, end, text: new.clone() }] }] };
        self.report_fixed("TYP-38", n, "`+` is not defined for `String`".into(), Some("`push_str` adds a text, `push` a character, and `write` an f-string".into()), fixes);
    }

    /// The place of an assignment. If it is a borrow, and what is behind it would fit, then `*` is missing. That
    /// is said once, and the rest is checked as if it were there.
    fn starred(&mut self, to: Expr, place: &'a Node, value: &'a Node, set: bool) -> Expr {
        let t = self.plain(to.ty);
        let (inner, exclusive) = match *self.kind(t) {
            TyKind::RefMut(x) => (x, true),
            TyKind::Ref(x) => (x, false),
            _ => return to,
        };
        if set {
            // A variable that holds a borrow can get another one.
            let before = self.mark();
            let v = self.init(value, Some(inner));
            let fits = !self.troubled(&before) && self.plain(v.ty) == self.plain(inner);
            self.back(before);
            if !fits {
                return to;
            }
        }
        // Behind a shared borrow, nothing can be changed, which is reported next.
        if exclusive {
            self.missing_star(place, format!("this is a `{}`, and the `{}` behind it is what changes", self.show(t), self.show(inner)));
        }
        self.mk(ExprKind::Deref(to), inner, place)
    }

    fn if_stmt(&mut self, n: &'a Node) -> Option<StmtKind> {
        let cond = self.check(n.node(f::IF_COND)?, self.cx.types.bool());
        let then = self.block(n.node(f::IF_THEN)?);
        let other = match n.node(f::IF_ELSE) {
            Some(e) if e.kind == K::If => {
                let kind = self.if_stmt(e)?;
                Some(Block { stmts: vec![Stmt { kind, span: e.span }], span: e.span })
            }
            Some(e) => Some(self.block(e)),
            None => None,
        };
        Some(StmtKind::If(cond, then, other))
    }

    fn looped(&mut self, label: Option<&'a str>, body: &'a Node) -> (LoopId, Block, bool) {
        let fr = self.frame();
        let id = fr.next_loop;
        fr.next_loop += 1;
        fr.loops.push(Loop { label, id, breaks: false });
        let body = self.block(body);
        let l = self.frame().loops.pop().expect("just pushed");
        (id, body, l.breaks)
    }

    /// Whether a type is one of the iterators.
    fn iterates(&self, t: Ty) -> Option<()> {
        let r = TraitRef { def: self.cx.lang("Iterator")?, args: vec![Arg::Ty(t)] };
        self.cx.prove(&r, &self.env).map(|_| ())
    }

    fn for_(&mut self, n: &'a Node) -> Option<StmtKind> {
        let source = n.node(f::FOR_ITER)?;
        let iter = self.expr(source, None);
        let iter = self.taken_apart(iter, source);
        let iter = if self.is_place(&iter) && !self.is_copy(iter.ty) { iter } else { self.forever(iter) };
        // Two iterators in one, of which only one gives something `static`, give together what borrows.
        let (own, looser) = (self.plain(iter.ty), self.cx.looser(iter.ty));
        let iter = if own != looser && matches!(&*self.kind(own), TyKind::Adt(..)) && self.iterates(own).is_none() && says_more(self.cx, own, looser) && self.iterates(looser).is_some() {
            self.mk(ExprKind::Coerce(Coercion::Same, iter), looser, source)
        } else {
            iter
        };
        // What a loop goes over that borrows for ever gives what does.
        let lasts = matches!(&*self.kind(iter.ty), TyKind::Static(_));
        let t = self.plain(iter.ty);
        // A view is lent to the loop, as to a function.
        let iter = if matches!(&*self.kind(t), TyKind::SpanMut(_)) { self.lent_to(iter, Some(t), source) } else { iter };
        let (over, item) = match &*self.kind(t) {
            TyKind::Error => (Over::Range(Int::Usize), t),
            TyKind::Adt(d, args) if self.cx.is_lang(*d, "Range") => match args[0].ty().map(|t| (self.kind(t), t)) {
                Some((k, t)) if matches!(*k, TyKind::Int(_)) => {
                    let TyKind::Int(i) = *k else { unreachable!() };
                    (Over::Range(i), t)
                }
                _ => {
                    self.report("TYP-51", source, "a range in a `for` loop is of integers", None);
                    (Over::Range(Int::Usize), self.cx.types.error())
                }
            },
            TyKind::Span(e) => {
                let item = self.cx.types.mk(TyKind::Ref(*e));
                (Over::Span(*e), if lasts { self.cx.types.mk(TyKind::Static(item)) } else { item })
            }
            TyKind::SpanMut(e) => (Over::SpanMut(*e), self.cx.types.mk(TyKind::RefMut(*e))),
            other => {
                let (me, borrowed) = if let TyKind::RefMut(x) = other { (*x, true) } else { (if lasts { iter.ty } else { t }, false) };
                match self.next_of(me, source) {
                    Some((next, item)) => (Over::Iterator { next, item, borrowed }, item),
                    None => {
                        let text = short(unborrowed(source));
                        let viewed = self.derefs(t).iter().any(|x| self.find_method(x.0, "span").is_some());
                        let hint = match other {
                            _ if viewed => format!("`{text}.span()` goes over the elements, and `{text}.span_mut()` lets the loop change them"),
                            TyKind::Str => format!("`{text}.chars()` goes over its characters, and `{text}.bytes()` over its bytes"),
                            TyKind::Int(_) => format!("`0..{text}` goes over the numbers below it"),
                            _ => "a loop goes over a range, a `Span`, a `SpanMut`, an `Iterator` or an `IntoIterator`".into(),
                        };
                        self.report("TYP-51", source, format!("a `for` loop cannot go over a `{}`", self.show(iter.ty)), Some(hint));
                        (Over::Range(Int::Usize), self.cx.types.error())
                    }
                }
            }
        };
        let iter = if self.cx.types.has_error(item) { self.error(source) } else { iter };
        let pattern = n.node(f::FOR_PATTERN)?;
        self.frame().scopes.push(Vec::new());
        let pat = self.pattern(pattern, item, Mode::Value);
        self.irrefutable(&pat, pattern);
        for (name, first) in counters(pattern, source) {
            if first.kind == K::LitInt && self.soft(first)
                && let Some(variable) = self.lookup(name) {
                    self.frame().counters.push(Counter { variable, name, first, over: n });
                }
        }
        let (id, body, _) = self.looped(n.text(f::FOR_LABEL), n.node(f::FOR_BODY)?);
        self.frame().scopes.pop();
        Some(StmtKind::For(Box::new(For { id, over, pat, iter, body })))
    }

    /// What a loop goes over that takes a value apart: the iterator that the value becomes. Others stay as they are.
    fn taken_apart(&mut self, e: Expr, at: &Node) -> Expr {
        let t = self.plain(e.ty);
        // The elements of a list or an array are at hand behind a borrow of it.
        if let TyKind::Ref(x) | TyKind::RefMut(x) = *self.kind(t) {
            let list = |t: Ty| match &*self.kind(t) {
                TyKind::Array(x, _) => Some(*x),
                TyKind::Adt(d, a) if self.cx.is_lang(*d, "Vec") => a[0].ty(),
                _ => None,
            };
            if let Some(element) = list(self.plain(x)) {
                let exclusive = matches!(*self.kind(t), TyKind::RefMut(_));
                let name = if exclusive { "span_mut" } else { "span" };
                let ty = self.cx.types.mk(if exclusive { TyKind::SpanMut(element) } else { TyKind::Span(element) });
                return self.viewed(e, name, ty, at);
            }
        }
        if self.cx.lang("Iterator").is_some_and(|def| self.cx.prove(&TraitRef { def, args: vec![Arg::Ty(t)] }, &self.env).is_some()) {
            return e;
        }
        let def = if matches!(&*self.kind(t), TyKind::Adt(..) | TyKind::Param(..) | TyKind::Array(..) | TyKind::Ref(_) | TyKind::RefMut(_)) { self.cx.lang("IntoIterator") } else { None };
        let Some(r) = def.map(|def| TraitRef { def, args: vec![Arg::Ty(t)] }).filter(|r| self.cx.prove(r, &self.env).is_some()) else { return e };
        let Some(&method) = self.cx.def(r.def).members.iter().find(|m| self.cx.def(**m).name == "into_iter") else { return e };
        let ret = self.cx.norm(self.cx.types.mk(TyKind::Proj(r.clone(), "Iter".into())), &self.env);
        let (callee, effects) = self.implementation(r, method, Vec::new());
        self.effect(&effects, at, "calling `into_iter` of this value");
        self.mk(ExprKind::Call(callee, vec![e], None), ret, at)
    }

    /// `next` of an iterator, and what it gives.
    fn next_of(&mut self, t: Ty, at: &Node) -> Option<(Callee, Ty)> {
        let def = self.cx.lang("Iterator")?;
        let r = TraitRef { def, args: vec![Arg::Ty(t)] };
        self.cx.prove(&r, &self.env)?;
        let &next = self.cx.def(def).members.iter().find(|m| self.cx.def(**m).name == "next")?;
        let item = self.cx.norm(self.cx.types.mk(TyKind::Proj(r.clone(), "Item".into())), &self.env);
        let (callee, effects) = self.implementation(r, next, Vec::new());
        self.effect(&effects, at, "calling `next` of this iterator");
        Some((callee, item))
    }

    /// A statement or a right side that leaves where it is.
    pub fn jump(&mut self, n: &'a Node) -> Option<StmtKind> {
        Some(match n.kind {
            K::Return | K::CtlReturn => {
                let ret = self.here().ret;
                match n.node(if n.kind == K::Return { f::RETURN_VALUE } else { f::CTL_RETURN_VALUE }) {
                    Some(v) => {
                        let e = self.init(v, Some(ret));
                        let e = self.coerce(e, ret, v);
                        // What is behind a borrow cannot be moved, so it is lent for as long as the result lives.
                        let e = if self.is_behind(&e) { self.lent_to(e, Some(ret), v) } else { e };
                        StmtKind::Return(Some(e))
                    }
                    None => {
                        if ret != self.cx.types.unit() && !self.cx.types.has_error(ret) {
                            self.report("SYN-15", n, format!("this function returns `{}`, and this `return` has no value", self.show(ret)), None);
                        }
                        StmtKind::Return(None)
                    }
                }
            }
            K::Fail | K::CtlFail => {
                let v = n.node(if n.kind == K::Fail { f::FAIL_VALUE } else { f::CTL_FAIL_VALUE })?;
                match self.here().fails {
                    Some(t) => StmtKind::Fail(self.check(v, t)),
                    None => {
                        let e = self.expr(v, None);
                        if !self.is_error(&e) {
                            let hint = format!("declare `fails {}` after the parameters", self.show(e.ty));
                            self.report("SYN-22", n, "`fail` needs a function with a `fails` clause", Some(hint));
                        }
                        StmtKind::Fail(e)
                    }
                }
            }
            K::Break | K::CtlBreak | K::Continue | K::CtlContinue => {
                let leaves = matches!(n.kind, K::Break | K::CtlBreak);
                let label = n.text(match n.kind {
                    K::Break => f::BREAK_LABEL,
                    K::CtlBreak => f::CTL_BREAK_LABEL,
                    K::Continue => f::CONTINUE_LABEL,
                    _ => f::CTL_CONTINUE_LABEL,
                });
                let found = self.frame().loops.iter_mut().rev().find(|l| label.is_none() || l.label == label)?;
                found.breaks |= leaves;
                if leaves { StmtKind::Break(found.id) } else { StmtKind::Continue(found.id) }
            }
            _ => return None,
        })
    }

    /// A `match`, with the type of its value if it is to give one.
    fn match_(&mut self, n: &'a Node, want: Option<Ty>, gives: bool) -> (Match, Ty) {
        let empty = Match { scrutinee: self.error(n), arms: Vec::new() };
        let Some(node) = n.node(f::MATCH_SCRUTINEE) else { return (empty, self.cx.types.error()) };
        let scrutinee = self.expr(node, None);
        let scrutinee = self.addressed(scrutinee, node);
        let scrutinee = if self.is_place(&scrutinee) { scrutinee } else { self.forever(scrutinee) };
        let mut result = want.filter(|t| !self.cx.types.has_error(*t));
        let mut arms = Vec::new();
        for a in n.list(f::MATCH_ARMS) {
            let (Some(p), Some(b)) = (a.node(f::ARM_PATTERN), a.node(f::ARM_BODY)) else { continue };
            self.frame().scopes.push(Vec::new());
            self.choosing = true;
            let pat = self.pattern(p, scrutinee.ty, Mode::Value);
            self.choosing = false;
            let guard = a.node(f::ARM_GUARD).map(|g| self.check(g, self.cx.types.bool()));
            let body = if b.kind == K::Block {
                let body = self.block(b);
                if gives && completes(&body) {
                    let hint = "give the value with an expression arm, `pattern => value,`, or leave with `return` or `fail`";
                    self.report("SYN-20", b, "this block can end without a value, and the `match` needs one", Some(hint.into()));
                }
                ArmBody::Block(body)
            } else {
                let e = if gives { self.init(b, result) } else { self.expr(b, None) };
                if !gives {
                    self.discarded(&e, b, true);
                }
                let e = match result {
                    Some(t) if gives => self.coerce(e, t, b),
                    _ => e,
                };
                if gives && result.is_none() && !e.never {
                    result = Some(e.ty);
                }
                ArmBody::Expr(e)
            };
            self.frame().scopes.pop();
            arms.push(Arm { pat, guard, body, span: a.span });
        }
        let ty = result.unwrap_or(if gives { self.cx.types.never() } else { self.cx.types.unit() });
        self.exhaustive(scrutinee.ty, &arms, n);
        (Match { scrutinee, arms }, ty)
    }

    /// `value is pattern`, which is a `match` with two arms (SYN-47).
    pub fn is(&mut self, n: &'a Node) -> Expr {
        let (Some(node), Some(p)) = (n.node(f::IS_VALUE), n.node(f::IS_PATTERN)) else { return self.error(n) };
        let scrutinee = self.expr(node, None);
        let scrutinee = self.addressed(scrutinee, node);
        // A pattern takes a linear value apart. This one only looks.
        let peeks = self.is_place(&scrutinee) && self.cx.is_linear(scrutinee.ty, &self.sc.generics);
        let scrutinee = if peeks { self.borrow(false, scrutinee, node) } else { scrutinee };
        self.frame().scopes.push(Vec::new());
        self.choosing = true;
        let pat = self.pattern(p, scrutinee.ty, Mode::Value);
        self.choosing = false;
        self.frame().scopes.pop();
        self.chooses(&pat, p);
        let (never, bool) = (scrutinee.never, self.cx.types.bool());
        let rest = Pat { kind: PatKind::Wild, ty: scrutinee.ty, span: p.span };
        let arms = [(pat, 1), (rest, 0)].into_iter().map(|(pat, v)| Arm { pat, guard: None, body: ArmBody::Expr(self.mk(ExprKind::Int(v), bool, n)), span: n.span }).collect();
        Expr { never, ..self.mk(ExprKind::Match(Box::new(Match { scrutinee, arms })), bool, n) }
    }

    // ---- bodies ----

    /// Checks a function and gives its body, or its contracts alone when it has none.
    pub fn function(&mut self) -> Body {
        let n = self.cx.def(self.owner).node;
        let sig = self.cx.sig(self.owner);
        self.frames.push(Frame::new(sig.ty.ret, sig.ty.fails, Some(sig.ty.effects.clone())));
        for (i, p) in n.params(f::FN_PARAMS).enumerate() {
            let name = if p.kind == K::ParamSelf { "self" } else { p.text(f::PARAM_NAME).unwrap_or("") };
            self.declare(name, sig.ty.params[i], false, p.span);
        }
        let params = sig.ty.params.len();
        self.frame().params = params;
        let before = self.cx.problems.borrow().len();
        let (requires, ensures, result) = self.contracts(n);
        let old = std::mem::take(&mut self.frame().old);
        let block = match n.node(f::FN_BODY) {
            Some(b) => {
                let block = self.block(b);
                self.must_return(&block, b, sig.ty.ret);
                block
            }
            None => Block::default(),
        };
        let fr = self.frames.pop().expect("pushed above");
        if !fr.reported.is_empty() {
            // Each place knew what the function had done up to there. The clause has to list all of it.
            // What somebody has declared stays declared.
            let mut all = if n.node(f::FN_EFFECTS).is_some() { sig.ty.effects.clone() } else { Effects::default() };
            all.add(&fr.used);
            let fix = self.with_effects(&all);
            for p in self.cx.problems.borrow_mut()[before..].iter_mut().filter(|p| p.diagnostic.code == "EFF-6" && !p.diagnostic.fixes.is_empty()) {
                p.diagnostic.hint = Some(format!("declare `effects {all}`"));
                p.diagnostic.fixes = fix.iter().cloned().collect();
            }
        }
        Body { locals: fr.locals, params, captures: 0, ret: fr.ret, fails: fr.fails, used: fr.used, requires, ensures, old, result, block }
    }

    pub fn must_return(&self, block: &Block, at: &Node, ret: Ty) {
        if ret == self.cx.types.unit() || self.cx.types.has_error(ret) || !completes(block) {
            return;
        }
        if *self.kind(ret) == TyKind::Never {
            self.report("SYN-13", at, "a function of type `never` does not return, and this body can end", None);
        } else {
            let message = format!("this body can end without a `return`, and the function returns `{}`", self.show(ret));
            self.report("SYN-15", at, message, None);
        }
    }

    #[allow(clippy::type_complexity)]
    fn contracts(&mut self, n: &'a Node) -> (Vec<(Expr, String)>, Vec<(Expr, String)>, Option<LocalId>) {
        let (mut requires, mut ensures, mut result) = (Vec::new(), Vec::new(), None);
        let clauses = n.list(f::FN_CONTRACTS);
        if let Some(c) = clauses.first() {
            self.traps(c, "a contract is checked when the program runs, which");
        }
        let ret = self.here().ret;
        for c in clauses {
            let Some(e) = c.node(f::CONTRACT_EXPR) else { continue };
            let clause = c.word(f::CONTRACT_CLAUSE).unwrap_or("requires");
            let fr = self.frame();
            fr.clause = Some(clause);
            let (allowed, used) = (fr.allowed.replace(Effects::of(TRAP)), std::mem::take(&mut fr.used));
            fr.scopes.push(Vec::new());
            if clause == "ensures" && ret != self.cx.types.unit() {
                let id = *result.get_or_insert_with(|| {
                    let fr = self.frame();
                    fr.locals.push(Local { name: "result".into(), ty: ret, mutable: false, span: n.span, changed: Default::default() });
                    fr.locals.len() as LocalId - 1
                });
                self.frame().scopes.last_mut().expect("just pushed").push(("result", id));
            }
            let checked = self.check(e, self.cx.types.bool());
            let fr = self.frame();
            fr.scopes.pop();
            fr.clause = None;
            fr.allowed = allowed;
            fr.used = used;
            if clause == "requires" { requires.push((checked, print_flat(e))) } else { ensures.push((checked, print_flat(e))) }
        }
        (requires, ensures, result)
    }

    /// A parameter that `ensures` names outside `old(..)`: the body may have moved it (CTR-3).
    pub fn check_ensures_use(&self, l: LocalId, at: &Node) {
        let fr = self.here();
        let local = &fr.locals[l as usize];
        if fr.clause == Some("ensures") && (l as usize) < fr.params && !self.is_copy(local.ty) && !matches!(&*self.kind(local.ty), TyKind::RefMut(_)) {
            let hint = format!("write `old({})` for a value that it had on entry", short(at));
            self.report("CTR-3", at, format!("the body may have moved `{}`, so `ensures` cannot use it", local.name), Some(hint));
        }
    }

    /// Checks the value of a constant or a static.
    pub fn value(&mut self, n: &'a Node, ty: Ty) -> Body {
        self.frames.push(Frame::new(ty, None, Some(Effects::of(TRAP))));
        let e = self.check(n, ty);
        let fr = self.frames.pop().expect("pushed above");
        let block = Block { stmts: vec![Stmt { kind: StmtKind::Return(Some(e)), span: n.span }], span: n.span };
        Body { locals: fr.locals, params: 0, captures: 0, ret: ty, fails: None, used: fr.used, requires: Vec::new(), ensures: Vec::new(), old: Vec::new(), result: None, block }
    }
}

/// Whether a function with one signature can stand where the other is expected.
/// Whether a type is another one with more of it `static`, where such a value can stand for the other: not behind an
/// exclusive borrow, and not in what somebody else has declared.
pub fn says_more(cx: &Cx, a: Ty, b: Ty) -> bool {
    use TyKind as T;
    a == b
        || match (&*cx.types.kind(a), &*cx.types.kind(b)) {
            (T::Static(a), T::Static(b)) => says_more(cx, *a, *b),
            (T::Static(a), _) => says_more(cx, *a, b),
            (T::Ref(a), T::Ref(b)) | (T::Span(a), T::Span(b)) => says_more(cx, *a, *b),
            (T::Array(a, n), T::Array(b, m)) => n == m && says_more(cx, *a, *b),
            (T::Adt(d, a), T::Adt(o, b)) => {
                d == o
                    && a.iter().zip(b).enumerate().all(|(i, (a, b))| {
                        a == b || matches!((a, b), (Arg::Ty(a), Arg::Ty(b)) if cx.covariant(*d, i) && says_more(cx, *a, *b))
                    })
            }
            (T::Tuple(a), T::Tuple(b)) => a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| says_more(cx, *a, *b)),
            _ => false,
        }
}

pub fn fits(a: &FnTy, b: &FnTy) -> bool {
    a.params == b.params && a.ret == b.ret && a.fails == b.fails && a.c == b.c && a.effects.beyond(&b.effects).is_empty()
}

/// Whether this is a literal with braces, or a choice that can give one.
fn has_braces(n: &Node) -> bool {
    match n.kind {
        K::LitStr => n.text(f::LIT_STR_VALUE).is_some_and(|t| t.contains(['{', '}'])),
        K::Cond => [f::COND_THEN, f::COND_ELSE].into_iter().filter_map(|x| n.node(x)).any(has_braces),
        _ => false,
    }
}
