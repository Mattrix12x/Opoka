//! How a closure's body uses what it captured, which decides how it can be called (TYP-40).

use crate::cx::CallKind;
use crate::hir::*;
use crate::ty::Ty;

/// What happens to a place.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    /// It is read: copied, or moved if its type is not `Copy`.
    Value,
    /// It is borrowed shared, or only looked at.
    Look,
    /// It is assigned or borrowed exclusively.
    Change,
}

struct Usage<'t> {
    captures: LocalId,
    is_copy: &'t dyn Fn(Ty) -> bool,
    kind: CallKind,
}

pub fn kind(body: &Body, is_copy: &dyn Fn(Ty) -> bool) -> CallKind {
    let mut u = Usage { captures: body.captures as LocalId, is_copy, kind: CallKind::Fn };
    u.block(&body.block);
    u.kind
}

impl Usage<'_> {
    fn block(&mut self, b: &Block) {
        b.stmts.iter().for_each(|s| self.stmt(s));
    }
    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Let(Pat { kind: PatKind::Wild, .. }, e) => self.expr(e, Use::Value),
            StmtKind::Let(p, e) => self.matched(e, &[p]),
            StmtKind::Expr(e) | StmtKind::Fail(e) | StmtKind::Return(Some(e)) => self.expr(e, Use::Value),
            StmtKind::Assign(p, e) | StmtKind::AssignOp(_, p, e) => {
                self.expr(e, Use::Value);
                self.expr(p, Use::Change);
            }
            StmtKind::If(c, a, b) => {
                self.expr(c, Use::Value);
                self.block(a);
                b.iter().for_each(|b| self.block(b));
            }
            StmtKind::Match(m) => self.match_(m),
            StmtKind::While(_, c, b) => {
                self.expr(c, Use::Value);
                self.block(b);
            }
            StmtKind::For(x) => {
                self.expr(&x.iter, Use::Value);
                self.block(&x.body);
            }
            StmtKind::Loop(_, b, _) | StmtKind::Defer(b) | StmtKind::Block(b) => self.block(b),
            StmtKind::Declare(..) | StmtKind::Return(None) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
            // The address of a static is no use of its value.
            StmtKind::Asm(a) => a.operands.iter().filter(|o| o.register != Register::Symbol).for_each(|o| match &o.flow {
                AsmFlow::In(e) => self.expr(e, Use::Value),
                AsmFlow::Out(e, _) => e.iter().for_each(|e| self.expr(e, Use::Change)),
                AsmFlow::InOut(e) => self.expr(e, Use::Change),
            }),
        }
    }
    fn match_(&mut self, m: &Match) {
        self.matched(&m.scrutinee, &m.arms.iter().map(|a| &a.pat).collect::<Vec<_>>());
        for a in &m.arms {
            a.guard.iter().for_each(|g| self.expr(g, Use::Value));
            match &a.body {
                ArmBody::Expr(e) => self.expr(e, Use::Value),
                ArmBody::Block(b) => self.block(b),
            }
        }
    }
    /// A value that patterns take apart.
    fn matched(&mut self, e: &Expr, pats: &[&Pat]) {
        let mut how = Use::Look;
        for p in pats {
            bindings(p, &mut |mode, ty| match mode {
                Mode::Value if !(self.is_copy)(ty) => how = Use::Value,
                Mode::RefMut if how == Use::Look => how = Use::Change,
                _ => {}
            });
        }
        self.expr(e, how);
    }
    fn handler(&mut self, h: &Handler) {
        match h {
            Handler::Expr(e) => self.expr(e, Use::Value),
            Handler::Block(b) => self.block(b),
        }
    }
    fn place(&mut self, e: &Expr, how: Use, ty: Ty) {
        match &*e.kind {
            ExprKind::Local(l) if *l < self.captures => {
                let kind = match how {
                    Use::Value if !(self.is_copy)(ty) => CallKind::FnOnce,
                    Use::Change => CallKind::FnMut,
                    _ => CallKind::Fn,
                };
                self.kind = self.kind.max(kind);
            }
            ExprKind::Field(b, _) => self.place(b, how, ty),
            // Moving out from behind a borrow is an error of its own; here it only reads.
            ExprKind::Deref(b) => self.place(b, if how == Use::Value { Use::Look } else { how }, b.ty),
            ExprKind::Index(b, i) => {
                self.place(b, if how == Use::Value { Use::Look } else { how }, b.ty);
                self.expr(i, Use::Value);
            }
            ExprKind::Local(_) => {}
            _ => self.expr(e, Use::Value),
        }
    }
    fn expr(&mut self, e: &Expr, how: Use) {
        match &*e.kind {
            ExprKind::Local(_) | ExprKind::Field(..) | ExprKind::Deref(_) | ExprKind::Index(..) => self.place(e, how, e.ty),
            ExprKind::Coerce(Coercion::Reborrow, x) | ExprKind::Receiver(x) => self.expr(x, Use::Change),
            ExprKind::Ref(exclusive, x) => self.expr(x, if *exclusive { Use::Change } else { Use::Look }),
            ExprKind::Error | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bytes(_) | ExprKind::ConstParam(_) => {}
            ExprKind::Const(..) | ExprKind::Static(_) | ExprKind::Fn(..) | ExprKind::Todo(_) => {}
            ExprKind::Neg(x) | ExprKind::Not(x) | ExprKind::Try(x) | ExprKind::Repeat(x, _) | ExprKind::Coerce(_, x) => self.expr(x, Use::Value),
            ExprKind::Binary(_, a, b) | ExprKind::Logic(_, a, b) | ExprKind::Slice(a, b) => {
                self.expr(a, Use::Value);
                self.expr(b, Use::Value);
            }
            ExprKind::Range { lo, hi, .. } => {
                self.expr(lo, Use::Value);
                self.expr(hi, Use::Value);
            }
            ExprKind::Cond(a, b, c) => [a, b, c].into_iter().for_each(|x| self.expr(x, Use::Value)),
            ExprKind::Call(callee, args, _) => {
                if let Callee::Value(_, x, _) = callee {
                    self.expr(x, Use::Value);
                }
                args.iter().for_each(|x| self.expr(x, Use::Value));
            }
            ExprKind::Catch(x, _, h) | ExprKind::OrElse(x, h) => {
                self.expr(x, Use::Value);
                self.handler(h);
            }
            ExprKind::Tuple(x) | ExprKind::Array(x) | ExprKind::Closure(_, _, x) => x.iter().for_each(|x| self.expr(x, Use::Value)),
            ExprKind::New(_, _, _, x) => x.iter().for_each(|x| self.expr(&x.1, Use::Value)),
            ExprKind::Format(p) => p.iter().for_each(|p| {
                if let Piece::Value(x, ..) = p {
                    self.expr(x, Use::Value);
                }
            }),
            ExprKind::Match(m) => self.match_(m),
            ExprKind::Jump(s) => self.stmt(s),
        }
    }
}

/// Calls `f` with the mode and the type of each binding.
pub fn bindings(p: &Pat, f: &mut dyn FnMut(Mode, Ty)) {
    match &p.kind {
        PatKind::Bind(_, mode) => f(*mode, p.ty),
        PatKind::Deref(p) => bindings(p, f),
        PatKind::Variant(_, _, fields) => fields.iter().for_each(|x| bindings(&x.1, f)),
        PatKind::Tuple(e) => e.iter().for_each(|p| bindings(p, f)),
        PatKind::Or(alts) => alts.iter().take(1).for_each(|p| bindings(p, f)),
        PatKind::Error | PatKind::Wild | PatKind::Int(_) | PatKind::Str(_) | PatKind::Range(..) => {}
    }
}
