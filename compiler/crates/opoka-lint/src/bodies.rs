//! What typed bodies show: variables that nothing reads or changes, effects that nothing needs, code that nothing
//! leads to, and a few expressions that say something else than they look like.

use crate::Found;
use opoka_diag::{Fix, Grade, Replacement};
use opoka_tree::{field as f, Kind, Span};
use opoka_types::cx::{DefKind, Proof};
use opoka_types::hir::*;
use opoka_types::ty::{Arg, DefId, TraitRef, Ty, TyKind};
use opoka_types::Program;

pub fn check(p: &Program, found: &Found, chosen: &[bool]) {
    let cx = &p.cx;
    for d in cx.all().filter(|d| chosen[cx.def(*d).module] && !cx.def(*d).derived) {
        let def = cx.def(d);
        let Some(body) = p.body(d) else { continue };
        let of_trait = def.parent.is_some_and(|x| cx.def(x).kind == DefKind::Trait || cx.def(x).node.node(f::IMPL_TRAIT).filter(|_| cx.def(x).kind == DefKind::Impl).is_some());
        let c = Body_ { found, module: def.module, env: cx.preds(d) };
        if def.kind == DefKind::Fn {
            c.effects(d, &body, of_trait);
        }
        // The assembly of a naked function finds the parameters in registers, and never names them.
        let naked = def.kind == DefKind::Fn && def.node.list(f::FN_ATTRS).iter().any(|a| a.text(f::ATTR_NAME) == Some("naked"));
        c.variables(&body, !naked && def.kind == DefKind::Fn && !of_trait && def.node.node(f::FN_BODY).is_some_and(|b| !b.list(f::BLOCK_STMTS).is_empty()));
        c.block(&body.block);
        walk(&body, &mut |e| c.expr(e, d));
    }
    // Closures have bodies of their own.
    let count = cx.closures.borrow().len();
    for i in 0..count {
        let closure = cx.closures.borrow()[i].clone();
        if !chosen[closure.module] || cx.def(closure.owner).derived {
            continue;
        }
        if let Some(body) = &closure.body {
            let c = Body_ { found, module: closure.module, env: cx.preds(closure.owner) };
            c.variables(body, false);
            c.block(&body.block);
            walk(body, &mut |e| c.expr(e, closure.owner));
        }
    }
}

struct Body_<'f, 'p, 'a> {
    found: &'f Found<'p, 'a>,
    module: usize,
    env: std::rc::Rc<Vec<opoka_types::cx::Pred>>,
}

/// The local that a place is a part of, without going through a borrow.
fn root(e: &Expr) -> Option<LocalId> {
    match &*e.kind {
        ExprKind::Local(l) => Some(*l),
        ExprKind::Field(b, _) | ExprKind::Index(b, _) => root(b),
        _ => None,
    }
}

impl Body_<'_, '_, '_> {
    fn kind(&self, t: Ty) -> std::rc::Rc<TyKind> {
        self.found.cx.types.kind(self.found.cx.types.plain(t))
    }
    /// Whether a place is part of a variable, and not of something that the variable only leads to.
    fn own(&self, e: &Expr) -> bool {
        match &*e.kind {
            ExprKind::Local(_) => true,
            ExprKind::Field(b, _) => self.own(b),
            ExprKind::Index(b, _) => matches!(&*self.kind(b.ty), TyKind::Array(..)) && self.own(b),
            _ => false,
        }
    }
    fn say(&self, code: &'static str, at: Span, message: String, hint: Option<&str>, fix: Option<Fix>) {
        self.found.say(code, self.module, at, message, hint, fix);
    }

    /// Effects that a clause lists and the body does not have (EFF-6 asks only for the opposite).
    fn effects(&self, d: DefId, body: &Body, of_trait: bool) {
        let cx = self.found.cx;
        let n = cx.def(d).node;
        let Some(clause) = n.node(f::FN_EFFECTS).filter(|_| !of_trait && n.node(f::FN_BODY).is_some()) else { return };
        let has = |names: &[&str]| n.list(f::FN_ATTRS).iter().any(|a| names.contains(&a.text(f::ATTR_NAME).unwrap_or("")));
        // Holes stand for code that can do anything, and foreign code decides what an exported function may do.
        let mut open = has(&["export", "entry", "interrupt", "trap_handler", "naked"]);
        walk(body, &mut |e| open |= matches!(*e.kind, ExprKind::Todo(_)));
        if open {
            return;
        }
        let declared = &cx.sig(d).ty.effects;
        let over = declared.beyond(&body.used);
        let mut names: Vec<String> = over.names().into_iter().filter(|x| opoka_syntax::tree::EFFECTS.contains(&x.as_str())).collect();
        // Assembly can wait for a device, and nobody but its author knows.
        let mut assembly = false;
        opoka_tree::path::walk(n, &mut |_, x| assembly |= x.kind == Kind::Asm);
        if assembly {
            names.retain(|x| x != "block");
        }
        if names.is_empty() {
            return;
        }
        let left: Vec<&str> = clause.texts(f::EFFECTS_NAMES).iter().map(String::as_str).filter(|x| !names.iter().any(|n| n == x)).collect();
        // A library may keep the right to do more later.
        let public = n.word(f::FN_VIS) == Some("pub");
        let fix = Fix {
            title: format!("write `effects [{}]`", left.join(", ")),
            grade: if public { Grade::Review } else { Grade::Auto },
            replace: vec![Replacement { start: clause.span.start as usize, end: clause.span.end as usize, text: format!("effects [{}]", left.join(", ")) }],
        };
        let shown = names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(" and ");
        let s = if names.len() == 1 { "" } else { "s" };
        self.say("LNT-5", clause.span, format!("`{}` declares the effect{s} {shown}, and nothing in it has {}", cx.def(d).name, if s.is_empty() { "it" } else { "them" }), Some("whoever calls it has to declare it too"), Some(fix));
    }

    /// Variables that nothing reads, and those that could be `let`.
    fn variables(&self, body: &Body, parameters: bool) {
        let cx = self.found.cx;
        let mut read = vec![false; body.locals.len()];
        let mut inner = vec![false; body.locals.len()];
        let mut late = vec![false; body.locals.len()];
        let mut written: Vec<Span> = Vec::new();
        for_each_stmt(body, &mut |s| match &s.kind {
            StmtKind::Declare(l, _) => late[*l as usize] = true,
            // Giving something a value is no use of it.
            StmtKind::Assign(to, _) | StmtKind::AssignOp(_, to, _) => {
                if let Some(at) = self.own(to).then(|| base(to)) {
                    written.push(at);
                }
            }
            _ => {}
        });
        walk(body, &mut |e| match &*e.kind {
            ExprKind::Local(l) if !written.contains(&e.span) => read[*l as usize] = true,
            ExprKind::Closure(id, _, captured) => {
                let closures = cx.closures.borrow();
                if let Some(b) = &closures[*id as usize].body {
                    for (_, x) in captured.iter().enumerate().filter(|(i, _)| b.locals.get(*i).is_some_and(|l| l.changed.get())) {
                        if let Some(l) = root(x) {
                            inner[l as usize] = true;
                        }
                    }
                }
            }
            _ => {}
        });
        for (i, l) in body.locals.iter().enumerate().skip(body.captures) {
            let is_param = i < body.params;
            let name = l.name.as_str();
            if name.is_empty() || name == "self" || name == "result" || name.starts_with('_') || is_param && !parameters || l.span.end <= l.span.start {
                continue;
            }
            let at = self.name_in(l.span, name);
            if !read[i] {
                if self.has_an_end(l.ty) {
                    continue;
                }
                let what = if is_param { "the parameter" } else if l.changed.get() { "the variable, which gets a value," } else { "the variable" };
                let before = self.found.text(self.module, Span { start: at.start.saturating_sub(6), end: at.start });
                let bound = !is_param && !matches!(self.found.text(self.module, l.span).split(' ').next(), Some("let" | "var"));
                let replace = vec![Replacement { start: at.start as usize, end: at.end as usize, text: "_".into() }];
                let fix = (before.ends_with("for ") || before.ends_with("catch ")).then(|| Fix { title: "write `_`".into(), grade: Grade::Auto, replace });
                let hint = if bound { "write `_` in its place" } else if is_param { "remove it, or let its name begin with `_` if something needs this signature" } else { "remove it, or write `let _ = ..` if only what happens on the way matters" };
                self.say("LNT-2", at, format!("nothing reads {what} `{name}`"), Some(hint), fix);
            } else if l.mutable && !l.changed.get() && !inner[i] && !late[i] && !is_param {
                let text = self.found.text(self.module, l.span);
                let start = l.span.start as usize + text.find("var").unwrap_or(0);
                let fix = text.trim_start().starts_with("var").then(|| Fix { title: "write `let`".into(), grade: Grade::Auto, replace: vec![Replacement { start, end: start + 3, text: "let".into() }] });
                self.say("LNT-3", at, format!("`{name}` never changes"), Some("a `let` says so to everybody who reads it"), fix);
            }
        }
    }

    /// Where a name is in the text of its declaration.
    fn name_in(&self, at: Span, name: &str) -> Span {
        let text = self.found.text(self.module, at);
        let edge = |c: Option<char>| !c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let found = text.match_indices(name).map(|x| x.0).find(|i| edge(text[..*i].chars().next_back()) && edge(text[i + name.len()..].chars().next()));
        found.map_or(at, |i| Span { start: at.start + i as u32, end: at.start + (i + name.len()) as u32 })
    }

    /// Whether something happens when a value ends, other than giving back memory: a lock is let go, a file closed.
    fn has_an_end(&self, t: Ty) -> bool {
        let cx = self.found.cx;
        match &*self.kind(t) {
            TyKind::Adt(d, args) => {
                let library = cx.modules[cx.def(*d).module].library;
                let memory = library && matches!(cx.def(*d).name, "Vec" | "String" | "Box" | "Rc" | "Arc" | "HashMap" | "HashSet" | "BTreeMap" | "BTreeSet" | "VecDeque" | "BinaryHeap" | "Option" | "Result");
                let ends = !memory && cx.lang("Drop").is_some_and(|def| matches!(cx.prove(&TraitRef { def, args: vec![Arg::Ty(cx.types.plain(t))] }, &self.env), Some(Proof::Impl(..))));
                ends || memory && args.iter().filter_map(Arg::ty).any(|x| self.has_an_end(x))
            }
            TyKind::Tuple(e) => e.iter().any(|x| self.has_an_end(*x)),
            TyKind::Array(e, _) => self.has_an_end(*e),
            TyKind::Param(..) | TyKind::Proj(..) => true,
            _ => false,
        }
    }

    /// Statements behind one that never ends.
    fn block(&self, b: &Block) {
        for (i, s) in b.stmts.iter().enumerate() {
            let one = Block { stmts: vec![s.clone()], span: s.span };
            if !completes(&one)
                && let Some(next) = b.stmts.get(i + 1)
            {
                let end = b.stmts.last().map_or(next.span.end, |l| l.span.end);
                self.say("LNT-6", Span { start: next.span.start, end }, "nothing leads here: what stands before it never goes on".into(), None, None);
                break;
            }
        }
        for s in &b.stmts {
            blocks_of(s, &mut |b| self.block(b));
        }
    }

    fn expr(&self, e: &Expr, d: DefId) {
        let cx = self.found.cx;
        match &*e.kind {
            ExprKind::Call(callee, args, _) => {
                let target = match callee {
                    Callee::Fn(d, _) | Callee::Method(_, d, _) => *d,
                    _ => return,
                };
                let def = cx.def(target);
                if target != d {
                    self.deprecated(target, e.span);
                }
                let clones = def.name == "clone" && def.parent.is_some_and(|x| cx.is_lang(x, "Clone") || cx.def(x).kind == DefKind::Impl && cx.header(x).trait_ref.as_ref().is_some_and(|t| cx.is_lang(t.def, "Clone")));
                if clones && args.len() == 1 && cx.is_copy(e.ty, &self.env) && !matches!(&*self.kind(e.ty), TyKind::Param(..)) {
                    let text = self.found.text(self.module, e.span);
                    // `(*x).clone()` and `x.clone()`
                    let fix = text.strip_suffix(".clone()").map(|value| {
                        let inner = value.strip_prefix('(').and_then(|v| v.strip_suffix(')')).filter(|v| v.starts_with('*') && v[1..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).unwrap_or(value);
                        let through = matches!(&*args[0].kind, ExprKind::Local(_)) && !inner.starts_with('*');
                        let new = if through { format!("*{inner}") } else { inner.to_string() };
                        Fix { title: format!("write `{new}`"), grade: Grade::Review, replace: vec![Replacement { start: e.span.start as usize, end: e.span.end as usize, text: new }] }
                    });
                    self.say("LNT-7", e.span, format!("a `{}` is copied wherever it is used, so a clone does nothing more", cx.show(e.ty)), None, fix);
                }
            }
            ExprKind::Const(d, _) | ExprKind::Static(d) | ExprKind::Fn(d, _) => self.deprecated(*d, e.span),
            ExprKind::New(d, ..) => self.deprecated(*d, e.span),
            ExprKind::Binary(op, a, b) => {
                if matches!(op, BinOp::Eq | BinOp::Ne) && matches!(&*self.kind(a.ty), TyKind::Float(_)) {
                    let exact = |e: &Expr| matches!(&*e.kind, ExprKind::Float(x) if *x == 0.0);
                    if !exact(a) && !exact(b) {
                        self.say("LNT-18", e.span, "two ways to calculate a number rarely give the same float".into(), Some("compare with a tolerance, as in `(a - b).abs() < 1.0e-9`"), None);
                    }
                }
                let odd = matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Sub | BinOp::Div | BinOp::Rem | BinOp::And | BinOp::Or | BinOp::Xor);
                // `x != x` asks whether a float is a number.
                let asks = matches!(op, BinOp::Eq | BinOp::Ne) && matches!(&*self.kind(a.ty), TyKind::Float(_));
                if odd && !asks && same(a, b) {
                    self.say("LNT-11", e.span, "both sides of this operator are the same".into(), Some("one of them was most likely meant to be something else"), None);
                }
            }
            ExprKind::Logic(_, a, b) if same(a, b) => {
                self.say("LNT-11", e.span, "both sides of this operator are the same".into(), Some("one of them was most likely meant to be something else"), None);
            }
            _ => {}
        }
    }

    fn deprecated(&self, d: DefId, at: Span) {
        let cx = self.found.cx;
        let n = cx.def(d).node;
        let first = n.kind.info().fields.first().is_some_and(|x| x.name == "attrs");
        let note = first.then(|| n.list(0).iter().find(|a| a.text(f::ATTR_NAME) == Some("deprecated"))).flatten();
        if let Some(a) = note {
            let why = a.list(f::ATTR_ARGS).first().and_then(|x| x.text(f::ATTR_STR_VALUE)).unwrap_or("").trim_matches('"').to_string();
            self.say("LNT-17", at, format!("`{}` is deprecated: {why}", cx.def(d).name), None, None);
        }
    }
}

/// The span of the variable that a place starts at.
fn base(e: &Expr) -> Span {
    match &*e.kind {
        ExprKind::Field(b, _) | ExprKind::Index(b, _) => base(b),
        _ => e.span,
    }
}

/// Whether two expressions without calls are the same, apart from where they stand.
fn same(a: &Expr, b: &Expr) -> bool {
    match (&*a.kind, &*b.kind) {
        (ExprKind::Local(x), ExprKind::Local(y)) => x == y,
        (ExprKind::Static(x), ExprKind::Static(y)) => x == y,
        (ExprKind::Field(x, i), ExprKind::Field(y, j)) => i == j && same(x, y),
        (ExprKind::Index(x, i), ExprKind::Index(y, j)) => same(x, y) && (same(i, j) || matches!((&*i.kind, &*j.kind), (ExprKind::Int(p), ExprKind::Int(q)) if p == q)),
        (ExprKind::Deref(x), ExprKind::Deref(y)) | (ExprKind::Not(x), ExprKind::Not(y)) => same(x, y),
        (ExprKind::Ref(p, x), ExprKind::Ref(q, y)) => p == q && same(x, y),
        (ExprKind::Binary(p, x, z), ExprKind::Binary(q, y, w)) => p == q && (same(x, y) && matches(z, w) || matches(x, y) && same(z, w)),
        _ => false,
    }
}
/// The same, or the same number.
fn matches(a: &Expr, b: &Expr) -> bool {
    same(a, b) || matches!((&*a.kind, &*b.kind), (ExprKind::Int(p), ExprKind::Int(q)) if p == q)
}

/// Calls `f` for the blocks right inside of a statement.
fn blocks_of(s: &Stmt, f: &mut dyn FnMut(&Block)) {
    match &s.kind {
        StmtKind::If(_, a, b) => {
            f(a);
            b.iter().for_each(f);
        }
        StmtKind::Match(m) => m.arms.iter().for_each(|a| if let ArmBody::Block(b) = &a.body { f(b) }),
        StmtKind::While(_, _, b) | StmtKind::Loop(_, b, _) | StmtKind::Defer(b) | StmtKind::Block(b) => f(b),
        StmtKind::For(x) => f(&x.body),
        _ => {}
    }
}

/// Calls `f` for each statement of a body, also for those in handlers and in arms of value matches.
fn for_each_stmt(body: &Body, f: &mut dyn FnMut(&Stmt)) {
    fn block(b: &Block, f: &mut dyn FnMut(&Stmt)) {
        for s in &b.stmts {
            f(s);
            blocks_of(s, &mut |b| block(b, f));
        }
    }
    block(&body.block, f);
    let mut inside: Vec<Block> = Vec::new();
    walk(body, &mut |e| match &*e.kind {
        ExprKind::Catch(_, _, Handler::Block(b)) | ExprKind::OrElse(_, Handler::Block(b)) => inside.push(b.clone()),
        ExprKind::Match(m) => inside.extend(m.arms.iter().filter_map(|a| if let ArmBody::Block(b) = &a.body { Some(b.clone()) } else { None })),
        _ => {}
    });
    inside.iter().for_each(|b| block(b, f));
}
