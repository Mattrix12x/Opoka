//! The rules about declarations: what their types may be and what an implementation must provide.
//! Checking a program starts here; bodies are checked when something asks for them.

use crate::check::Fcx;
use crate::cx::*;
use crate::hir::Body;
use crate::ty::*;
use opoka_diag::{Fix, Grade, Replacement};
use opoka_target::Build;
use opoka_tree::{field as f, Kind as K, Node};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::rc::Rc;

/// What is said about an expression with an error that no check has explained.
pub const LOST: &str = "the compiler could not check this, and has not said why; please report it";

/// A program whose declarations and bodies are checked on demand.
pub struct Program<'a> {
    pub cx: Rc<Cx<'a>>,
}

impl<'a> Program<'a> {
    pub fn new(modules: Vec<Source<'a>>, build: Build) -> Program<'a> {
        let cx = Rc::new(Cx::new(modules, build));
        cx.me.set(Rc::downgrade(&cx)).unwrap_or_else(|_| unreachable!("it is new"));
        cx.find_endless();
        Program { cx }
    }

    /// Checks everything in the modules that `which` chooses.
    pub fn check(&self, which: impl Fn(&Source) -> bool) {
        let cx = &self.cx;
        let chosen: Vec<bool> = cx.modules.iter().map(which).collect();
        cx.check_imports(&|m| chosen[m]);
        cx.check_promises(&|m| chosen[m]);
        let defs: Vec<DefId> = cx.all().filter(|d| chosen[cx.def(*d).module]).collect();
        self.check_names(&chosen);
        for &d in &defs {
            self.check_declaration(d);
        }
        self.check_overlap(&defs);
        cx.check_written(&|m| chosen[m]);
        let failed = cx.problems.borrow().iter().any(|p| p.diagnostic.code == "TYP-39");
        for d in defs {
            // What a derived method would get wrong has been said about the field.
            let derived = cx.def(d).derived;
            if derived && (failed || self.is_for_a_double(d)) {
                continue;
            }
            let before = cx.problems.borrow().len();
            self.sound(d);
            if derived {
                // Nobody has written this code, so there is no place to change.
                cx.problems.borrow_mut()[before..].iter_mut().for_each(|p| p.diagnostic.fixes.clear());
            }
        }
        cx.check_written(&|m| chosen[m]);
    }

    /// Whether a derived method belongs to a type whose name is declared twice (MOD-7). It would be held against the
    /// fields of the other one.
    fn is_for_a_double(&self, d: DefId) -> bool {
        let cx = &self.cx;
        let of = cx.def(d).parent.unwrap_or(d);
        if cx.def(of).kind != DefKind::Impl {
            return false;
        }
        let TyKind::Adt(t, _) = *cx.types.kind(cx.header(of).self_ty) else { return false };
        let t = cx.def(t);
        cx.all().filter(|x| cx.def(*x).module == t.module && cx.def(*x).parent.is_none() && cx.def(*x).name == t.name).nth(1).is_some()
    }

    /// Checks a body. An error that nothing has said anything about is a fault of the compiler, and
    /// must not pass for a program without errors.
    fn sound(&self, d: DefId) {
        let before = self.cx.problems.borrow().len();
        let Some(body) = self.body(d) else { return };
        // What did not parse in another module is said there.
        if before > 0 || self.cx.problems.borrow().len() > before || self.cx.is_broken() {
            return;
        }
        let mut lost = None;
        let mut look = |e: &crate::hir::Expr| {
            if lost.is_none() && (matches!(*e.kind, crate::hir::ExprKind::Error) || self.cx.types.has_error(e.ty)) {
                lost = Some(e.span);
            }
        };
        crate::hir::walk(&body, &mut look);
        let closures: Vec<_> = self.cx.closures.borrow().iter().filter(|c| c.owner == d).filter_map(|c| c.body.clone()).collect();
        closures.iter().for_each(|b| crate::hir::walk(b, &mut look));
        if let Some(span) = lost {
            let mut at = Node::new(K::Name);
            at.span = span;
            self.report(d, UNSUPPORTED, &at, LOST, None);
        }
    }

    /// Whether the body of a declaration has been checked, and so belongs to what is checked further.
    pub fn is_checked(&self, d: DefId) -> bool {
        self.cx.bodies.borrow().contains_key(&d)
    }

    /// The checked body of a function, or the value of a constant or static.
    pub fn body(&self, d: DefId) -> Option<Rc<Body>> {
        if let Some(b) = self.cx.bodies.borrow().get(&d) {
            return b.clone();
        }
        let n = self.cx.def(d).node;
        let mut fcx = Fcx::new(&self.cx, d);
        let body = match n.kind {
            K::Fn if n.node(f::FN_BODY).is_some() || !n.list(f::FN_CONTRACTS).is_empty() => Some(Rc::new(fcx.function())),
            K::Const => n.node(f::CONST_VALUE).map(|v| Rc::new(fcx.value(v, self.cx.const_type(d)))),
            K::Static => n.node(f::STATIC_VALUE).map(|v| Rc::new(fcx.value(v, self.cx.const_type(d)))),
            _ => None,
        };
        self.cx.holes.borrow_mut().append(&mut fcx.holes);
        self.cx.bodies.borrow_mut().insert(d, body.clone());
        body
    }

    pub(crate) fn report(&self, d: DefId, code: &'static str, at: &Node, message: impl Into<String>, hint: Option<String>) {
        self.cx.report(self.cx.def(d).module, code, at, message, hint);
    }

    /// Two items of a module, or two members of a type, with one name (MOD-7).
    fn check_names(&self, chosen: &[bool]) {
        let cx = &self.cx;
        let mut seen: HashSet<(usize, Option<DefId>, &str)> = HashSet::default();
        for d in cx.all().filter(|d| chosen[cx.def(*d).module]) {
            let def = cx.def(d);
            // Members of `extern` blocks are items of the module.
            let parent = def.parent.filter(|p| cx.def(*p).kind != DefKind::Extern);
            if !def.name.is_empty() && !seen.insert((def.module, parent, def.name)) {
                self.report(d, "MOD-7", def.node, format!("`{}` is declared twice", def.name), None);
            }
        }
    }

    /// Two type parameters, two fields or two variants with one name (MOD-7).
    fn check_parts(&self, d: DefId) {
        let cx = &self.cx;
        let def = cx.def(d);
        let twice = |names: Vec<(&str, &Node)>, what: &str| {
            for (i, (name, at)) in names.iter().enumerate() {
                if names[..i].iter().any(|x| x.0 == *name) {
                    self.report(d, "MOD-7", at, format!("two {what} are named `{name}`"), None);
                }
            }
        };
        let g = cx.generics(d);
        twice(g.params.iter().filter(|p| p.node.is_some()).map(|p| (&*p.name, p.node.unwrap_or(def.node))).collect(), "parameters in brackets");
        if !matches!(def.kind, DefKind::Struct | DefKind::Enum | DefKind::Union) {
            return;
        }
        let variants = cx.variants(d);
        let nodes = field_nodes(def.node);
        let mut k = 0;
        for v in variants.iter() {
            let mut fields = Vec::new();
            for x in &v.fields {
                fields.push((&*x.name, nodes.get(k).copied().unwrap_or(def.node)));
                k += 1;
            }
            // `_` keeps bits free, as often as it is needed.
            fields.retain(|x| x.0 != "_");
            twice(fields, "fields");
        }
        if def.kind == DefKind::Enum {
            let nodes = def.node.list(f::ENUM_VARIANTS);
            twice(variants.iter().enumerate().map(|(i, v)| (&*v.name, nodes.get(i).unwrap_or(def.node))).collect(), "variants");
        }
    }

    fn check_declaration(&self, d: DefId) {
        let cx = &self.cx;
        let def = cx.def(d);
        cx.preds(d);
        self.check_parts(d);
        // What the compiler does itself has no rules of its own that would keep a program safe. The library asks for it, and gives it a safe form.
        if def.kind == DefKind::Extern && def.node.text(f::EXTERN_BLOCK_ABI) == Some("\"intrinsic\"") && !cx.modules[def.module].library {
            self.report(d, "FFI-1", def.node, "only the library can declare what the compiler does itself", Some("foreign code has the form of C: `extern \"c\"`".into()));
        }
        self.check_attributes(d);
        self.check_bounds(d);
        match def.kind {
            DefKind::Fn => self.check_signature(d),
            DefKind::Struct | DefKind::Enum | DefKind::Union => self.check_type(d),
            DefKind::Impl => self.check_impl(d),
            DefKind::Trait => {
                let (mut open, mut seen) = (vec![d], HashSet::default());
                while let Some(t) = open.pop() {
                    let me = TraitRef { def: t, args: cx.generics(t).identity(&cx.types) };
                    let above: Vec<DefId> = cx.supertraits(&me).iter().map(|s| s.def).collect();
                    if above.contains(&d) {
                        self.report(d, "TYP-33", def.node, format!("`{}` is a supertrait of itself", def.name), Some("remove one of the bounds behind `:`".into()));
                        break;
                    }
                    open.extend(above.into_iter().filter(|t| seen.insert(*t)));
                }
            }
            DefKind::Alias => {
                let g = cx.generics(d);
                if let Some(v) = def.node.node(f::TYPE_ALIAS_VALUE) {
                    cx.lower_any(v, &cx.scope(d));
                }
                drop(g);
            }
            DefKind::AssocType if def.node.kind == K::TypeAlias => {
                cx.assoc_value(d);
            }
            DefKind::Const | DefKind::Static => {
                let t = cx.const_type(d);
                let ty = def.node.node(if def.node.kind == K::Static { f::STATIC_TYPE } else { f::CONST_TYPE });
                let Some(ty) = ty else { return };
                if cx.is_ref(t, &cx.generics(d)) {
                    let before = cx.problems.borrow().len();
                    self.report(d, "MEM-22", ty, "a constant holds no borrow or view, unless it is of static data", None);
                    let mut places = Vec::new();
                    borrows_in(ty, &mut places);
                    if let Some(p) = cx.problems.borrow_mut().get_mut(before).filter(|_| !places.is_empty()) {
                        let replace = places.iter().map(|at| Replacement { start: *at as usize, end: *at as usize, text: "static ".into() }).collect();
                        p.diagnostic.fixes = vec![Fix { title: "say that the data is static".into(), grade: Grade::Auto, replace }];
                    }
                }
                let mutable = def.node.kind == K::Static && def.node.flag(f::STATIC_MUTABLE);
                if def.kind == DefKind::Static && !mutable && def.parent.is_none()
                    && let Some(sync) = cx.lang("Sync")
                        && cx.prove(&TraitRef { def: sync, args: vec![Arg::Ty(t)] }, &[]).is_none() {
                            self.report(d, "MEM-30", ty, format!("a static is shared by every thread, and `{}` is not `Sync`", cx.show(t)), Some(why_shared(cx, d, t)));
                        }
                let foreign = def.parent.is_some_and(|p| cx.def(p).kind == DefKind::Extern) || cx.attribute(d, "export").is_some();
                if foreign && !cx.foreign_part(t) {
                    self.report(d, "FFI-2", ty, format!("C has no type like `{}`", cx.show(t)), cx.foreign_hint(t));
                }
                self.check_exposed(d, d, t, ty);
            }
            _ => {}
        }
    }

    // ---- types ----

    fn check_type(&self, d: DefId) {
        let cx = &self.cx;
        let def = cx.def(d);
        let g = cx.generics(d);
        let env = cx.preds(d);
        let nodes = field_nodes(def.node);
        // A field whose type is a parameter makes the type a ref type only when the argument is one.
        let closed = Generics { params: Vec::new(), own: 0 };
        let copies = cx.lang("Copy").is_some_and(|c| cx.derives(d, c));
        let drops = cx.lang("Drop").and_then(|t| cx.impls_of(t).into_iter().find(|i| matches!(&*cx.types.kind(cx.header(*i).self_ty), TyKind::Adt(x, _) if *x == d)));
        if let Some(i) = drops {
            let (code, what) = match () {
                _ if cx.is_linear_type(d) => ("TYP-31", "a linear type is consumed by hand, so it cannot implement `Drop`"),
                _ if copies => ("TYP-27", "a `Copy` type cannot implement `Drop`"),
                _ => ("", ""),
            };
            if !code.is_empty() {
                self.report(i, code, cx.def(i).node, what, None);
            }
        }
        if copies && cx.is_linear_type(d) {
            self.report(d, "TYP-27", def.node, "a linear type cannot be `Copy`", None);
        }
        if def.kind == DefKind::Enum && cx.lang("Default").is_some_and(|t| cx.derives(d, t)) {
            self.report(d, "TYP-39", def.node, "an enum cannot derive `Default`, because nothing says which variant it is", None);
        }
        if def.kind == DefKind::Union {
            self.check_union(d);
        }
        let mut k = 0;
        for v in cx.variants(d).iter() {
            for x in &v.fields {
                let at = nodes.get(k).copied().unwrap_or(def.node);
                k += 1;
                if !cx.is_ref_type(d) && cx.is_ref(x.ty, &closed) {
                    let hint = if def.kind == DefKind::Union { None } else { Some("declare it `ref`, own the data, or use a `static` type".into()) };
                    // At the name, where the check of the form says the same about what it can see: it is told once.
                    let place = opoka_syntax::decl::name_span(cx.modules[def.module].text, at);
                    cx.report_at(def.module, "TYP-28", place, format!("`{}` is a borrow or a view, and only a `ref` type may hold one", cx.show(x.ty)), hint);
                }
                if def.kind != DefKind::Union && !cx.is_linear_type(d) && cx.is_linear(x.ty, &closed) {
                    let word = if cx.is_ref_type(d) { "ref linear" } else { "linear" };
                    self.report(d, "TYP-31", at, format!("`{}` is linear, and only a `linear` type may hold one", cx.show(x.ty)), Some(format!("declare the type `{word}`, so that it cannot be lost either")));
                }
                if def.kind == DefKind::Union && !cx.types.has_error(x.ty) && !cx.is_copy(x.ty, &env) {
                    self.report(d, "TYP-17", at, format!("a field of a union must be `Copy`, and `{}` is not", cx.show(x.ty)), None);
                }
                if def.kind != DefKind::Union {
                    self.check_derives(d, x.ty, at, &g);
                }
                if x.public || def.kind == DefKind::Enum {
                    self.check_exposed(d, d, x.ty, at);
                }
            }
        }
        if cx.is_endless(d) {
            let hint = "put the inner value in a `Box`, which has a fixed size";
            self.report(d, "TYP-1", def.node, format!("`{}` contains itself, so it has no finite size", def.name), Some(hint.into()));
        }
        self.check_layout(d);
    }

    /// The bytes of a union can be copied, but nothing says which of its fields has a value (TYP-39).
    fn check_union(&self, d: DefId) {
        let cx = &self.cx;
        let derives = |name: &str| cx.lang(name).is_some_and(|t| cx.derives(d, t));
        for name in ["PartialEq", "Eq", "PartialOrd", "Ord", "Hash", "Format"] {
            if derives(name) {
                self.report(d, "TYP-39", cx.def(d).node, format!("a union cannot derive `{name}`, because nothing says which of its fields has a value"), Some("write the implementation, and choose the field there".into()));
            }
        }
        for (name, why) in [("Clone", "a clone of it is a copy"), ("Default", "only the bytes of such a union can be set to 0")] {
            if derives(name) && !derives("Copy") {
                self.report(d, "TYP-39", cx.def(d).node, format!("a union that derives `{name}` derives `Copy` too, because {why}"), Some("write `@derive(Copy, Clone)`".into()));
            }
        }
    }

    /// A derived trait needs every field to implement it (TYP-39).
    fn check_derives(&self, d: DefId, field: Ty, at: &Node, g: &Generics) {
        let cx = &self.cx;
        if cx.types.has_error(field) {
            return;
        }
        // A derived implementation of a generic type holds when it holds for the arguments.
        let mut env = cx.preds(d).to_vec();
        for name in ["PartialEq", "Eq", "PartialOrd", "Ord", "Hash", "Clone", "Copy", "Format", "Default", "Encode", "Decode"] {
            let Some(t) = cx.lang(name).filter(|t| cx.derives(d, *t)) else { continue };
            for a in g.identity(&cx.types) {
                if let Arg::Ty(p) = a {
                    env.push(Pred::Trait(TraitRef { def: t, args: vec![Arg::Ty(p)] }));
                }
            }
            if cx.prove(&TraitRef { def: t, args: vec![Arg::Ty(field)] }, &env).is_none() {
                self.report(d, "TYP-39", at, format!("`{}` does not implement `{name}`, so `{}` cannot derive it", cx.show(field), cx.def(d).name), None);
            }
        }
    }

    fn check_layout(&self, d: DefId) {
        let cx = &self.cx;
        let node = cx.def(d).node;
        let bits = |t: Ty| match &*cx.types.kind(t) {
            TyKind::Bool => Some(1),
            TyKind::Int(i) => Some(i.bits()),
            TyKind::Adt(e, _) => match cx.layout(*e) {
                Some(Layout::Tag(i)) if cx.variants(*e).iter().all(|v| v.fields.is_empty()) => Some(i.bits()),
                _ => None,
            },
            _ => None,
        };
        match cx.layout(d) {
            Some(Layout::Bits(i)) if node.kind == K::Struct => {
                let mut total = 0;
                for (x, n) in cx.variants(d)[0].fields.iter().zip(node.list(f::STRUCT_FIELDS)) {
                    match bits(x.ty) {
                        Some(b) => total += b,
                        None if cx.types.has_error(x.ty) => return,
                        None => {
                            let message = format!("a bit layout holds integers, `bool`s and enums with an integer tag, not `{}`", cx.show(x.ty));
                            return self.report(d, "MEM-36", n, message, None);
                        }
                    }
                }
                if total != i.bits() {
                    self.report(d, "MEM-36", node, format!("the fields have {total} bits, and `{i}` has {}", i.bits()), Some("fields named `_` reserve bits".into()));
                }
            }
            Some(Layout::Tag(i)) if node.kind == K::Enum => {
                let tags = self.cx.tags(d);
                for (k, v) in node.list(f::ENUM_VARIANTS).iter().enumerate() {
                    if tags[k] > i.max() {
                        self.report(d, "MEM-34", v, format!("the tag {} does not fit `{i}`", tags[k]), None);
                    } else if tags[..k].contains(&tags[k]) {
                        self.report(d, "MEM-34", v, format!("the tag {} is used twice", tags[k]), None);
                    }
                }
            }
            _ => {}
        }
    }

    // ---- signatures ----

    fn check_signature(&self, d: DefId) {
        let cx = &self.cx;
        let (sig, g, n) = (cx.sig(d), cx.generics(d), cx.def(d).node);
        let params = n.params(f::FN_PARAMS);
        if let (Some(e), Some(at)) = (sig.ty.fails, n.node(f::FN_FAILS)) {
            if cx.is_ref(e, &g) {
                self.report(d, "ERR-1", at, format!("an error outlives the call, and `{}` is a borrow or a view", cx.show(e)), None);
            }
            self.check_exposed(d, d, e, at);
        }
        if let Some(at) = n.node(f::FN_RET) {
            let named = n.node(f::FN_RET_DEPS).is_some();
            let borrows = cx.is_ref(sig.ty.ret, &g);
            let shown = cx.show(sig.ty.ret);
            // A result of a parameter's type has nothing to borrow from when no parameter borrows, and
            // then the body may only return what depends on nothing (MEM-21).
            let closed = Generics { params: Vec::new(), own: 0 };
            let free = !cx.is_ref(sig.ty.ret, &closed) && !sig.ty.params.iter().any(|t| cx.is_ref(*t, &g));
            if borrows && !named && !free && !cx.is_intrinsic(d) {
                let names: Vec<&str> = sig.names.iter().zip(&sig.ty.params).filter(|(_, t)| cx.is_ref(**t, &g)).map(|x| x.0.as_str()).collect();
                let hint = match names[..] {
                    [] => format!("nothing that it is given can be borrowed from; return a value that owns its data, or `static {shown}`"),
                    [one] => format!("write `-> {shown} in {one}`"),
                    _ => format!("name what it may borrow from: `-> {shown} in {}`, or several in brackets", names[0]),
                };
                let before = cx.problems.borrow().len();
                self.report(d, "MEM-20", at, format!("`{shown}` borrows from something, and the signature does not say from what"), Some(hint));
                // Among several, `self` is what most methods lend from.
                let from = if names.len() == 1 || names.first() == Some(&"self") { names.first() } else { None };
                if let (Some(from), Some(p)) = (from, cx.problems.borrow_mut().get_mut(before)) {
                    let end = at.span.end as usize;
                    let replace = vec![Replacement { start: end, end, text: format!(" in {from}") }];
                    let grade = if names.len() == 1 { Grade::Auto } else { Grade::Review };
                    p.diagnostic.fixes.push(Fix { title: format!("say that it borrows from `{from}`"), grade, replace });
                }
            } else if named && !borrows && !cx.types.has_error(sig.ty.ret) {
                self.report(d, "MEM-20", at, format!("`{shown}` borrows nothing, so it has no dependence"), Some("remove the `in` clause".into()));
            }
            self.check_exposed(d, d, sig.ty.ret, at);
        }
        for (p, t) in params.clone().zip(&sig.ty.params).filter(|x| x.0.kind == K::Param) {
            self.check_exposed(d, d, *t, p);
        }
        // An effect parameter is learned from a parameter's type or from a bound (EFF-8).
        for (i, p) in g.params.iter().enumerate().skip(g.own).filter(|x| x.1.kind == GKind::Effect) {
            let uses = |e: &Effects| e.params.iter().any(|x| x.0 == i as u32);
            let in_types = sig.ty.params.iter().any(|t| {
                cx.types.any(*t, &mut |k| match k {
                    TyKind::Fn(s) | TyKind::Callable(s) => uses(&s.effects),
                    TyKind::Adt(_, a) | TyKind::Dyn(TraitRef { args: a, .. }) => a.iter().any(|a| matches!(a, Arg::Effects(e) if uses(e))),
                    _ => false,
                })
            });
            let in_bounds = cx.preds(d).iter().any(|p| match p {
                Pred::Call(t, _, s) => uses(&s.effects) && sig.ty.params.iter().any(|x| cx.types.any(*x, &mut |k| k == &*cx.types.kind(*t))),
                _ => false,
            });
            if !in_types && !in_bounds {
                self.report(d, "EFF-8", p.node.unwrap_or(n), format!("no parameter's type mentions `{}`, so no call can say what it is", p.name), None);
            }
        }
        if sig.ty.c && !cx.is_intrinsic(d) {
            for (p, t) in params.zip(&sig.ty.params) {
                self.check_foreign(d, *t, p.node(f::PARAM_TYPE).unwrap_or(p));
            }
            if let (Some(at), false) = (n.node(f::FN_RET), sig.ty.ret == cx.types.unit()) {
                self.check_foreign(d, sig.ty.ret, at);
            }
            if let Some(at) = n.node(f::FN_FAILS) {
                self.report(d, "FFI-5", at, "a function with the C calling convention cannot fail", Some("return a status value".into()));
            }
        }
        let is_main = cx.def(d).name == "main" && cx.def(d).parent.is_none();
        let outside = is_main || sig.ty.c || ["test", "bench", "entry", "trap_handler", "interrupt"].iter().any(|r| cx.attribute(d, r).is_some());
        if outside && sig.ty.effects.known & SUSPEND != 0 && !cx.is_intrinsic(d) {
            let hint = "what can pause is run by an executor, such as `task.run(..)` of `std.task`";
            self.report(d, "CON-10", n, format!("`{}` cannot have the effect `suspend`, because nothing that calls it waits", cx.def(d).name), Some(hint.into()));
        }
        self.check_test(d);
    }

    fn check_test(&self, d: DefId) {
        let n = self.cx.def(d).node;
        let is_main = self.cx.def(d).name == "main" && self.cx.def(d).parent.is_none();
        // Without a system, a program starts elsewhere.
        if !is_main || !self.cx.build.target.hosted() {
            return;
        }
        let sig = self.cx.sig(d);
        if !sig.ty.params.is_empty() || !self.cx.generics(d).params.is_empty() {
            self.report(d, "MOD-17", n, "`main` takes no parameters", None);
        }
        if sig.ty.ret != self.cx.types.unit() {
            self.report(d, "MOD-17", n, "`main` returns nothing; it ends the program with status 0, or fails with status 1", None);
        }
        if let (Some(e), Some(format)) = (sig.ty.fails, self.cx.lang("Format"))
            && self.cx.prove(&TraitRef { def: format, args: vec![Arg::Ty(e)] }, &[]).is_none() {
                let message = format!("`main` writes its error, so `{}` must implement `Format`", self.cx.show(e));
                self.report(d, "ERR-14", n, message, Some("add `@derive(Format)` to it".into()));
            }
    }

    fn check_foreign(&self, d: DefId, t: Ty, at: &Node) {
        if !self.cx.foreign_safe(t) {
            self.report(d, "FFI-2", at, format!("C has no type like `{}`", self.cx.show(t)), self.cx.foreign_hint(t));
        }
    }
    // ---- visibility ----

    /// How far an item can be seen: 0 in its module, 1 in its package, 2 everywhere.
    fn reach(&self, d: DefId) -> u8 {
        let def = self.cx.def(d);
        let own = match def.node.kind.info().fields.iter().position(|x| x.name == "vis").and_then(|i| def.node.word(i)) {
            Some("pub") => 2,
            Some("internal") => 1,
            _ => 0,
        };
        match def.parent.map(|p| (p, self.cx.def(p).kind)) {
            Some((p, DefKind::Trait)) => self.reach(p),
            Some((p, DefKind::Impl)) => {
                let h = self.cx.header(p);
                let member = h.trait_ref.as_ref().map_or(own, |t| self.reach(t.def));
                match &*self.cx.types.kind(h.self_ty) {
                    TyKind::Adt(a, _) => member.min(self.reach(*a)),
                    _ => member,
                }
            }
            _ => own,
        }
    }

    /// A visible signature mentions only what is as visible as itself (MOD-13).
    fn check_exposed(&self, d: DefId, item: DefId, t: Ty, at: &Node) {
        let cx = &self.cx;
        let reach = self.reach(item);
        let mut hidden = None;
        cx.types.any(t, &mut |k| {
            let inner = match k {
                TyKind::Adt(a, _) => Some(*a),
                TyKind::Dyn(r) | TyKind::Proj(r, _) => Some(r.def),
                _ => None,
            };
            if let Some(a) = inner.filter(|a| self.reach(*a) < reach) {
                hidden = Some(a);
            }
            hidden.is_some()
        });
        if let Some(a) = hidden {
            self.hidden(d, item, a, at);
        }
    }

    /// The bounds of a visible declaration, and what a visible trait builds on (MOD-13).
    fn check_bounds(&self, d: DefId) {
        let cx = &self.cx;
        let reach = self.reach(d);
        if reach == 0 {
            return;
        }
        let g = cx.generics(d);
        let of_trait = cx.def(d).kind == DefKind::Trait;
        for p in cx.preds(d).iter() {
            let (bounded, named) = match p {
                Pred::Trait(r) | Pred::Equal(r, ..) => (r.self_ty(), Some(r.def)),
                Pred::Call(t, ..) => (*t, None),
                Pred::Ref(_) => continue,
            };
            let TyKind::Param(i, _) = &*cx.types.kind(bounded) else { continue };
            let i = *i as usize;
            let own = g.params.get(i).filter(|_| i >= g.own).and_then(|p| p.node);
            let Some(at) = (if of_trait && i == 0 { Some(cx.def(d).node) } else { own }) else { continue };
            if let Some(a) = named.filter(|a| self.reach(*a) < reach) {
                self.hidden(d, d, a, at);
            }
            match p {
                Pred::Equal(_, _, t) => self.check_exposed(d, d, *t, at),
                Pred::Call(_, _, sig) => sig.params.iter().chain([&sig.ret]).chain(sig.fails.iter()).for_each(|t| self.check_exposed(d, d, *t, at)),
                _ => {}
            }
        }
    }

    fn hidden(&self, d: DefId, item: DefId, a: DefId, at: &Node) {
        let (name, item) = (self.cx.def(a).name, self.cx.def(item).name);
        let word = ["private to its module", "`internal`"][self.reach(a) as usize];
        let message = format!("`{item}` is visible further than `{name}`, which is {word}");
        self.report(d, "MOD-13", at, message, Some(format!("make `{name}` as visible, or `{item}` less")));
    }

    // ---- implementations ----

    fn check_impl(&self, d: DefId) {
        let cx = &self.cx;
        let def = cx.def(d);
        let n = def.node;
        let h = cx.header(d);
        let target = n.node(f::IMPL_TARGET).unwrap_or(n);
        if cx.types.has_error(h.self_ty) {
            return;
        }
        // Whoever uses the impl has a type and a trait, and all else has to follow from them.
        let g = cx.generics(d);
        let env = cx.preds(d);
        let mut found = vec![None; g.params.len()];
        cx.unify(h.self_ty, h.self_ty, &mut found);
        h.trait_ref.iter().flat_map(|r| &r.args).for_each(|a| _ = cx.unify_arg(a, a, &mut found));
        for _ in 0..g.params.len() {
            cx.learn_equal(d, &mut found, &env);
            for p in env.iter() {
                if let Pred::Call(t, _, sig) = p
                    && matches!(&*cx.types.kind(*t), TyKind::Param(i, _) if found[*i as usize].is_some())
                {
                    cx.unify_fn(sig, sig, &mut found);
                }
            }
        }
        if let Some(p) = g.params.iter().zip(&found).find(|x| x.1.is_none()).map(|x| x.0) {
            let of = if h.trait_ref.is_some() { "neither the type nor the trait of this impl mentions" } else { "the type of this impl does not mention" };
            let hint = "a parameter that only a method needs belongs to the method";
            self.report(d, "TYP-34", p.node.unwrap_or(n), format!("{of} `{}`, so nothing says what it is", p.name), Some(hint.into()));
        }
        let library = cx.modules[def.module].library;
        let home = |x: DefId| cx.package_of(cx.def(x).module) == cx.package_of(def.module);
        // A borrow of a type belongs to its package.
        let borrowed = if let TyKind::Ref(x) | TyKind::RefMut(x) = *cx.types.kind(h.self_ty) { x } else { h.self_ty };
        let local_type = match &*cx.types.kind(if h.trait_ref.is_some() { borrowed } else { h.self_ty }) {
            TyKind::Adt(a, _) => home(*a),
            TyKind::Dyn(r) => home(r.def),
            TyKind::Param(..) => false,
            _ => library,
        };
        let Some(r) = &h.trait_ref else {
            if n.node(f::IMPL_TRAIT).is_none() && !local_type {
                let hint = "declare a trait with the methods, and implement it for the type";
                self.report(d, "TYP-35", target, format!("only the package of `{}` can give it methods", cx.show(h.self_ty)), Some(hint.into()));
            }
            return;
        };
        let t = cx.def(r.def);
        if !local_type && !home(r.def) {
            let message = format!("neither `{}` nor `{}` belongs to this package", t.name, cx.show(h.self_ty));
            self.report(d, "TYP-35", n, message, Some("wrap the type in a struct of your own".into()));
        }
        let marker = ["Copy", "Fn", "FnMut", "FnOnce", "ForeignFn"].iter().any(|x| cx.is_lang(r.def, x));
        let sendable = cx.is_lang(r.def, "Send") || cx.is_lang(r.def, "Sync");
        if marker || sendable && n.text(f::IMPL_UNSAFE_REASON).is_none() {
            let hint = match () {
                _ if cx.is_lang(r.def, "Copy") => Some("write `@derive(Copy)`"),
                _ if sendable => Some("write `unsafe(\"why this is sound\") impl ..`"),
                _ => None,
            };
            self.report(d, "TYP-37", n, format!("the compiler decides which types are `{}`", t.name), hint.map(String::from));
            return;
        }
        let needs = t.node.flag(f::TRAIT_UNSAFE);
        match (needs || sendable, n.text(f::IMPL_UNSAFE_REASON).is_some()) {
            (true, false) => self.report(d, "UNS-3", n, format!("`{}` is an unsafe trait, so its implementation says why it is sound: `unsafe(\"..\") impl`", t.name), None),
            (false, true) => self.report(d, "UNS-2", n, format!("`{}` is not an unsafe trait", t.name), None),
            _ => {}
        }
        // Copy types cannot have a destructor, which is checked with the type; here, that there is a
        // type to destroy.
        if cx.is_lang(r.def, "Drop") && !matches!(&*cx.types.kind(h.self_ty), TyKind::Adt(..)) {
            self.report(d, "TYP-37", n, "`Drop` is implemented for a struct or an enum", None);
        }
        let env = cx.preds(d);
        for s in cx.supertraits(r) {
            if cx.prove(&s, &env).is_none() {
                let needed = cx.def(s.def).name;
                // A derived trait can have the one that it needs derived too.
                let list = n.span.start as usize + "@derive(".len();
                let derived = cx.modules[def.module].text[n.span.start as usize..].starts_with("@derive(") && matches!(needed, "Clone" | "PartialEq" | "PartialOrd" | "Eq");
                let fix = derived.then(|| Fix { title: format!("derive `{needed}` too"), grade: Grade::Auto, replace: vec![Replacement { start: list, end: list, text: format!("{needed}, ") }] });
                let message = format!("`{}` needs `{needed}`, which `{}` does not implement", t.name, cx.show(h.self_ty));
                let before = cx.problems.borrow().len();
                self.report(d, "TYP-33", n, message, None);
                if let (Some(fix), Some(p)) = (fix, cx.problems.borrow_mut().get_mut(before)) {
                    p.diagnostic.fixes.push(fix);
                }
            }
        }
        for &m in &def.members {
            let member = cx.def(m);
            match t.members.iter().find(|x| cx.def(**x).name == member.name) {
                None => self.report(d, "TYP-34", member.node, format!("the trait `{}` has no member `{}`", t.name, member.name), None),
                Some(&want) => self.check_member(m, want, r, &env),
            }
        }
        let missing: Vec<&str> = t.members.iter().map(|m| cx.def(*m)).filter(|m| !def.members.iter().any(|x| cx.def(*x).name == m.name)).filter(|m| !has_default(m.node)).map(|m| m.name).collect();
        if !missing.is_empty() {
            let names: Vec<String> = missing.iter().map(|m| format!("`{m}`")).collect();
            self.report(d, "TYP-34", n, format!("this implementation of `{}` lacks {}", t.name, names.join(", ")), None);
        }
    }

    /// Holds a member of an implementation against the trait's.
    fn check_member(&self, m: DefId, want: DefId, r: &TraitRef, env: &[Pred]) {
        let cx = &self.cx;
        let (node, wanted) = (cx.def(m).node, cx.def(want).node);
        match (cx.def(m).kind, cx.def(want).kind) {
            (DefKind::Fn, DefKind::Fn) => {
                let (a, b) = (cx.sig(m), cx.sig(want));
                let (ga, gb) = (cx.generics(m), cx.generics(want));
                let own = |g: &Generics| g.params[g.own..].iter().map(|p| (p.kind, p.reference, p.linear)).collect::<Vec<_>>();
                if own(&ga) != own(&gb) {
                    return self.report(m, "TYP-34", node, format!("the generic parameters of `{}` are not those of the trait", cx.def(m).name), None);
                }
                // The trait's signature for this type, with this method's own parameters.
                let args: Vec<Arg> = r.args.iter().cloned().chain((ga.own..ga.params.len()).map(|i| param_arg(&cx.types, i, &ga.params[i]))).collect();
                let b_ty = cx.types.subst_fn(&b.ty, &args);
                let norm = |t: Ty| cx.norm(t, env);
                let same = a.receiver == b.receiver
                    && a.ty.params.len() == b_ty.params.len()
                    && a.ty.params.iter().zip(&b_ty.params).all(|(x, y)| norm(*x) == norm(*y) || cx.types.has_error(*x))
                    && (norm(a.ty.ret) == norm(b_ty.ret) || cx.types.has_error(a.ty.ret))
                    && a.ty.fails.map(norm) == b_ty.fails.map(norm);
                if !same {
                    let expected = FnTy { effects: Effects::of(TRAP), params: b_ty.params.iter().map(|t| norm(*t)).collect(), ret: norm(b_ty.ret), ..b_ty.clone() };
                    let found = FnTy { effects: Effects::of(TRAP), ..a.ty.clone() };
                    let message = format!("the trait declares `{0}{1}`, and this is `{0}{2}`", cx.def(m).name, cx.show_sig(&expected), cx.show_sig(&found));
                    return self.report(m, "TYP-34", node, message, None);
                }
                let mut over = a.ty.effects.beyond(&b_ty.effects);
                // `effects [Self]` lets each implementation say what it does (EFF-21).
                if b.ty.effects.of.iter().any(|t| *cx.types.kind(t.0) == TyKind::Param(0, "Self".into())) {
                    over = Effects::of(over.known & SUSPEND);
                }
                // What a destructor has to say, the rules of form have said (EFF-12).
                if !over.is_empty() && !cx.is_lang(r.def, "Drop") {
                    let names: Vec<String> = over.names().iter().map(|n| format!("`{n}`")).collect();
                    let hint = "whoever calls it through the trait relies on the effects that the trait declares";
                    let before = cx.problems.borrow().len();
                    self.report(m, "EFF-11", node, format!("this has the effect {}, which the trait's method does not declare", names.join(" and ")), Some(hint.into()));
                    // Without a clause of its own, it is the trait's that is missing.
                    let bare = node.node(f::FN_EFFECTS).is_none() && b_ty.effects.params.is_empty() && !cx.def(m).derived;
                    if let Some(at) = clause_place(cx.modules[cx.def(m).module].text, node).filter(|_| bare)
                        && let Some(p) = cx.problems.borrow_mut().get_mut(before) {
                            let clause = format!("effects {}", b_ty.effects);
                            let replace = vec![Replacement { start: at, end: at, text: format!(" {clause}") }];
                            p.diagnostic.fixes.push(Fix { title: format!("declare `{clause}`, as the trait does"), grade: Grade::Auto, replace });
                        }
                    // With one, it is meant, so the trait has to say it too.
                    if !bare
                        && let Some(edit) = cx.def(m).parent.and_then(|p| crate::repair::in_the_trait(cx, p, cx.def(m).name, &a.ty.effects))
                        && let Some(p) = cx.problems.borrow_mut().get_mut(before) {
                            p.diagnostic.fixes.push(Fix { title: format!("declare `effects {}` in the trait as well", a.ty.effects), grade: Grade::Auto, replace: vec![edit] });
                        }
                }
                if a.is_unsafe && !b.is_unsafe {
                    self.report(m, "UNS-1", node, "the trait's method is safe, so its implementation is too", None);
                }
                // Callers know the trait's clauses only.
                let (mine, theirs) = (cx.clauses(m), cx.clauses(want));
                let beyond = |mine: &Clause, theirs: &Clause| mine.iter().find(|(i, behind)| !theirs.iter().any(|(j, all)| i == j && (!all || *behind))).copied();
                let named = |(i, behind): (u32, bool)| format!("`{}{}`", if behind { "*" } else { "" }, a.names[i as usize]);
                if let Some(x) = beyond(&mine.ret.unwrap_or_default(), &theirs.ret.unwrap_or_default()) {
                    self.report(m, "TYP-34", node, format!("the result may borrow from {}, which the trait's method does not say", named(x)), None);
                }
                for (i, (x, y)) in mine.params.iter().zip(&theirs.params).enumerate() {
                    if let Some(x) = beyond(x, y) {
                        self.report(m, "TYP-34", node, format!("this may store {} in `{}`, which the trait's method does not say", named(x), a.names[i]), None);
                    }
                }
            }
            (DefKind::AssocType, DefKind::AssocType) => {
                let t = cx.assoc_value(m);
                let g = cx.generics(m);
                if !wanted.flag(f::ASSOC_TYPE_REF) && cx.is_ref(t, &g) {
                    self.report(m, "TYP-33", node, format!("the trait declares `type {}` without `ref`, and `{}` is a borrow or a view", cx.def(m).name, cx.show(t)), None);
                }
                if !wanted.flag(f::ASSOC_TYPE_LINEAR) && cx.is_linear(t, &g) {
                    self.report(m, "TYP-33", node, format!("the trait declares `type {}` without `linear`, and `{}` is linear", cx.def(m).name, cx.show(t)), None);
                }
                for b in cx.assoc_bounds(r, cx.def(m).name, t) {
                    if cx.prove(&b, env).is_none() {
                        self.report(m, "TYP-33", node, format!("`{}` does not implement `{}`, which the trait asks of `{}`", cx.show(t), cx.def(b.def).name, cx.def(m).name), None);
                    }
                }
            }
            (DefKind::Const, DefKind::Const) => {
                let (a, b) = (cx.norm(cx.const_type(m), env), cx.norm(cx.types.subst(cx.const_type(want), &r.args), env));
                if a != b && !cx.types.has_error(a) {
                    self.report(m, "TYP-34", node, format!("the trait declares this constant as `{}`", cx.show(b)), None);
                }
            }
            _ => self.report(m, "TYP-34", node, format!("`{}` is another kind of member in the trait", cx.def(m).name), None),
        }
    }

    /// No two implementations of a trait may apply to one type (TYP-35).
    fn check_overlap(&self, defs: &[DefId]) {
        let cx = &self.cx;
        for &d in defs.iter().filter(|d| cx.def(**d).kind == DefKind::Impl) {
            let h = cx.header(d);
            let Some(r) = &h.trait_ref else { continue };
            if cx.types.has_error(h.self_ty) {
                continue;
            }
            if let TyKind::Adt(a, _) = &*cx.types.kind(h.self_ty) {
                if !cx.def(d).derived && cx.derives(*a, r.def) {
                    self.report(d, "TYP-35", cx.def(d).node, format!("`{}` derives `{}` already", cx.show(h.self_ty), cx.def(r.def).name), None);
                }
                if cx.def(d).derived {
                    continue;
                }
            }
            for &o in cx.impls_of(r.def).iter().filter(|o| **o < d) {
                let other = cx.header(o);
                let x = other.trait_ref.as_ref().expect("an impl of a trait");
                let mut known = HashMap::default();
                let meets = r.args.iter().zip(&x.args).all(|(a, b)| match (a, b) {
                    (Arg::Ty(a), Arg::Ty(b)) => self.may_meet((*a, false), (*b, true), &mut known),
                    _ => true,
                });
                let apart = [(d, false), (o, true)].iter().any(|x| self.never_holds(*x, &known));
                if meets && !apart {
                    let message = format!("another implementation of `{}` applies to the same type: the one for `{}`", cx.def(r.def).name, cx.show(other.self_ty));
                    self.report(d, "TYP-35", cx.def(d).node, message, None);
                    break;
                }
            }
        }
    }

    /// Whether arguments for the parameters of two implementations can make these types the same. Each type comes with
    /// the implementation that it is from, whose parameters are its own, and `known` has what was found out about them.
    fn may_meet(&self, a: Side, b: Side, known: &mut HashMap<(u32, bool), Side>) -> bool {
        use TyKind as T;
        let t = &self.cx.types;
        let (mut a, mut b) = (a, b);
        for x in [&mut a, &mut b] {
            while let T::Param(i, _) = &*t.kind(x.0)
                && let Some(y) = known.get(&(*i, x.1)) {
                    *x = *y;
                }
        }
        let mut all = |x: &[Arg], y: &[Arg]| {
            x.iter().zip(y).all(|(x, y)| match (x, y) {
                (Arg::Ty(x), Arg::Ty(y)) => self.may_meet((*x, a.1), (*y, b.1), known),
                (Arg::Const(Const::Value(x)), Arg::Const(Const::Value(y))) => x == y,
                _ => true,
            })
        };
        match (&*t.kind(a.0), &*t.kind(b.0)) {
            (T::Proj(..) | T::Error, _) | (_, T::Proj(..) | T::Error) => true,
            (T::Param(i, _), T::Param(j, _)) if (i, a.1) == (j, b.1) => true,
            (T::Param(i, _), _) => self.is_then((*i, a.1), b, known),
            (_, T::Param(i, _)) => self.is_then((*i, b.1), a, known),
            (T::Tuple(x), T::Tuple(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| self.may_meet((*x, a.1), (*y, b.1), known)),
            (T::Array(x, _), T::Array(y, _)) => self.may_meet((*x, a.1), (*y, b.1), known),
            (T::Span(x), T::Span(y)) | (T::SpanMut(x), T::SpanMut(y)) | (T::Ref(x), T::Ref(y)) | (T::RefMut(x), T::RefMut(y)) => self.may_meet((*x, a.1), (*y, b.1), known),
            (T::Ptr(x), T::Ptr(y)) | (T::PtrMut(x), T::PtrMut(y)) | (T::Static(x), T::Static(y)) => self.may_meet((*x, a.1), (*y, b.1), known),
            (T::Adt(d, x), T::Adt(e, y)) => d == e && all(x, y),
            (T::Dyn(x), T::Dyn(y)) => x.def == y.def && all(&x.args[1..], &y.args[1..]),
            _ => a.0 == b.0,
        }
    }

    /// Whether a bound of an implementation is one that the type in the place of its parameter cannot meet. Every
    /// implementation there can be is known here, because it is in the package of the trait or of the type.
    fn never_holds(&self, (d, side): (DefId, bool), known: &HashMap<(u32, bool), Side>) -> bool {
        self.cx.preds(d).iter().any(|p| {
            let mut t = match p {
                Pred::Trait(r) => (r.self_ty(), side),
                Pred::Call(x, ..) => (*x, side),
                _ => return false,
            };
            while let TyKind::Param(i, _) = &*self.cx.types.kind(t.0)
                && let Some(y) = known.get(&(*i, t.1)) {
                    t = *y;
                }
            let Pred::Trait(r) = p else {
                // A borrow of something that can be called can be called too.
                while let TyKind::Ref(x) | TyKind::RefMut(x) = *self.cx.types.kind(t.0) {
                    t.0 = x;
                }
                return !matches!(&*self.cx.types.kind(t.0), TyKind::Param(..) | TyKind::Proj(..) | TyKind::Error | TyKind::Fn(_) | TyKind::Callable(_) | TyKind::Closure(..));
            };
            if matches!(&*self.cx.types.kind(t.0), TyKind::Param(..) | TyKind::Proj(..) | TyKind::Error | TyKind::Dyn(_)) || self.cx.decides(r.def, t.0) {
                return false;
            }
            // The parameters of the third implementation are its own.
            let fresh = |h: &Header| {
                let mut found = HashMap::default();
                h.trait_ref.as_ref().is_some_and(|x| self.may_meet((x.self_ty(), !t.1), (t.0, t.1), &mut found))
            };
            !self.cx.impls_of(r.def).iter().any(|i| fresh(&self.cx.header(*i)))
        })
    }

    /// Notes what a parameter would have to be. Nothing is a part of itself.
    fn is_then(&self, param: (u32, bool), t: Side, known: &mut HashMap<(u32, bool), Side>) -> bool {
        let mut inside = vec![t];
        let mut found = false;
        while let Some(x) = inside.pop() {
            self.cx.types.any(x.0, &mut |k| {
                if let TyKind::Param(i, _) = k {
                    found |= (*i, x.1) == param;
                    inside.extend(known.get(&(*i, x.1)));
                }
                false
            });
        }
        if !found {
            known.insert(param, t);
        }
        !found
    }
}

/// A type in one of two implementations that are compared.
type Side = (Ty, bool);

/// How a static can hold a value of a type that is not `Sync`: its author says why that is sound.
fn why_shared(cx: &Cx, d: DefId, t: Ty) -> String {
    let mut t = cx.types.plain(t);
    while let TyKind::Array(e, _) = &*cx.types.kind(t) {
        t = cx.types.plain(*e);
    }
    let home = |x: DefId| cx.package_of(cx.def(x).module);
    match &*cx.types.kind(t) {
        TyKind::Adt(x, _) if home(*x) == home(d) => format!("if sharing it is sound, write `unsafe(\"why\") impl Sync for {} {{}}`", cx.show(t)),
        _ => "a struct of your own around it can say why sharing it is sound, with `unsafe(\"why\") impl Sync`".into(),
    }
}

fn has_default(n: &Node) -> bool {
    match n.kind {
        K::Fn => n.node(f::FN_BODY).is_some(),
        K::Const => n.node(f::CONST_VALUE).is_some(),
        _ => false,
    }
}

/// The nodes that declare the fields of a type, in the order of [`Cx::variants`].
fn field_nodes(n: &Node) -> Vec<&Node> {
    match n.kind {
        K::Struct => n.list(f::STRUCT_FIELDS).iter().collect(),
        K::Union => n.list(f::UNION_FIELDS).iter().collect(),
        _ => {
            let payloads = n.list(f::ENUM_VARIANTS).iter().filter_map(|v| v.node(f::VARIANT_PAYLOAD));
            payloads.flat_map(|p| if p.kind == K::PayloadNamed { p.list(f::PAYLOAD_NAMED_FIELDS) } else { p.list(f::PAYLOAD_POSITIONAL_TYPES) }).collect()
        }
    }
}

/// Where the `effects` clause of a method belongs: behind its parameters and what it fails with.
fn clause_place(text: &str, n: &Node) -> Option<usize> {
    if let Some(e) = n.node(f::FN_FAILS) {
        return Some(e.span.end as usize);
    }
    let from = n.list(f::FN_PARAMS).last()?.span.end as usize;
    let close = text[from..].find(')')?;
    // Between the last parameter and the parenthesis there is at most a comma.
    text[from..from + close].chars().all(|c| c.is_whitespace() || c == ',').then_some(from + close + 1)
}

/// Where the borrows and views in a type are written that nothing around them says to be static.
fn borrows_in(n: &Node, out: &mut Vec<u32>) {
    let view = |n: &Node| matches!(n.list(f::TYPE_PATH_SEGMENTS), [s] if matches!(s.text(f::SEGMENT_NAME), Some("str" | "Span" | "SpanMut")));
    match n.kind {
        K::TypeStatic => {}
        K::TypeRef => out.push(n.span.start),
        K::TypePath if view(n) => out.push(n.span.start),
        _ => n.children().for_each(|c| borrows_in(c, out)),
    }
}
