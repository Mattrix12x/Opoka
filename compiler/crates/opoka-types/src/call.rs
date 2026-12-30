//! Paths and calls: what a dotted name refers to, which method a call means, and the generic
//! arguments that a call leaves out (TYP-47, TYP-48).

use crate::builtin;
use crate::check::{fits, plural, says_more, short, Fcx};
use crate::cx::*;
use crate::hir::*;
use crate::ty::*;
use opoka_diag::{Fix, Grade, Replacement};
use opoka_syntax::tree::takes_callables;
use opoka_tree::path::walk;
use opoka_tree::{field as f, Kind as K, Node, Value};

/// What the front of an expression refers to.
#[derive(Clone, Debug)]
pub(crate) enum Head {
    /// An expression with a value.
    Value,
    /// A name that leads nowhere, which has been reported.
    Error,
    /// A module, by its path or the start of one.
    Module(Vec<String>),
    /// An item. Generic arguments that are written with it are elsewhere.
    Def(DefId),
    Type(Ty),
    /// With the arguments of the enum, if they are written or known.
    Variant(DefId, u32, Option<Vec<Arg>>),
    /// An associated function or constant of an inherent impl, with what is known about the impl's
    /// parameters.
    Member(DefId, Vec<Option<Arg>>),
    /// An associated function or constant of a trait.
    Trait(TraitRef, DefId),
    /// A method that is named through its trait: `Trait.m(x)`.
    TraitOnly(DefId, DefId),
    /// A conversion or a constant of a number.
    Number(Ty, String),
    ConstParam(u32),
    Trap,
    Assert,
}

/// A method found on a type.
pub(crate) enum Found {
    Inherent(DefId, Vec<Arg>),
    Trait(TraitRef, DefId),
    Builtin(builtin::Method),
    Ambiguous(DefId, DefId),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Step {
    Start,
    Builtin,
    /// Through `core.ops.Deref`.
    Target,
}

/// The generic parameters of a callee, as far as they are known.
pub(crate) struct Infer {
    of: DefId,
    found: Vec<Option<Arg>>,
    /// Something that would have told them has an error itself, which has been reported.
    lost: bool,
    /// The type of the callee's result and the one that is expected, if they are of different kinds.
    wanted: Option<(Ty, Ty)>,
}

impl<'c, 'a> Fcx<'c, 'a> {
    // ---- dereferencing ----

    /// The types that a value leads to by dereferencing, itself first.
    pub fn derefs(&self, t: Ty) -> Vec<(Ty, Step)> {
        let mut out = vec![(self.plain(t), Step::Start)];
        while out.len() < 32 {
            let last = out[out.len() - 1].0;
            let next = match &*self.kind(last) {
                TyKind::Ref(e) | TyKind::RefMut(e) => (self.plain(*e), Step::Builtin),
                TyKind::Adt(..) => match self.is_box(last) {
                    Some(e) => (self.plain(e), Step::Builtin),
                    None => match self.target(last) {
                        Some(e) => (e, Step::Target),
                        None => break,
                    },
                },
                TyKind::Param(..) => match self.target(last) {
                    Some(e) => (e, Step::Target),
                    None => break,
                },
                _ => break,
            };
            out.push(next);
        }
        out
    }
    /// `Deref.Target` of a type.
    fn target(&self, t: Ty) -> Option<Ty> {
        let def = self.cx.lang("Deref")?;
        let r = TraitRef { def, args: vec![Arg::Ty(t)] };
        self.cx.prove(&r, &self.env)?;
        Some(self.plain(self.cx.types.mk(TyKind::Proj(r, "Target".into()))))
    }

    /// Dereferences an expression along the steps after the first.
    pub fn apply(&mut self, mut e: Expr, steps: &[(Ty, Step)], n: &Node) -> Expr {
        for (t, how) in steps.iter().skip(1) {
            if *how == Step::Target {
                let def = self.cx.lang("Deref").expect("the step came from it");
                let r = TraitRef { def, args: vec![Arg::Ty(self.plain(e.ty))] };
                let &m = self.cx.def(def).members.iter().find(|m| self.cx.def(**m).kind == DefKind::Fn).expect("`Deref` has a method");
                let (callee, effects) = self.implementation(r, m, Vec::new());
                self.effect(&effects, n, "this access");
                let b = self.borrow(false, e, n);
                let ret = self.cx.types.mk(TyKind::Ref(*t));
                e = self.mk(ExprKind::Call(callee, vec![b], None), ret, n);
            }
            // What is behind the borrow may say that it is `static`.
            let ty = match &*self.kind(self.plain(e.ty)) {
                TyKind::Ref(x) | TyKind::RefMut(x) if self.plain(*x) == *t => *x,
                _ => *t,
            };
            e = self.mk(ExprKind::Deref(e), ty, n);
        }
        e
    }

    // ---- traits ----

    /// A method of a trait for a type: the function of the implementation, if it is known here, with
    /// its effects (EFF-11).
    pub fn implementation(&self, r: TraitRef, m: DefId, own: Vec<Arg>) -> (Callee, Effects) {
        if let Some(Proof::Impl(i, args)) = self.cx.prove(&r, &self.env) {
            let name = self.cx.def(m).name;
            if let Some(&found) = self.cx.def(i).members.iter().find(|x| self.cx.def(**x).name == name) {
                let effects = self.provided(&r, m, &own, &mut Vec::new());
                return (Callee::Fn(found, args.into_iter().chain(own).collect()), effects);
            }
        }
        let effects = self.provided(&r, m, &own, &mut Vec::new());
        (Callee::Method(r, m, own), effects)
    }

    /// The effects of a trait's method for a type. A method that the compiler provides or that
    /// `@derive` wrote has those of the parts that it calls. For a parameter or a trait object, they
    /// are what the trait declares.
    fn provided(&self, r: &TraitRef, m: DefId, own: &[Arg], within: &mut Vec<Ty>) -> Effects {
        let t = self.plain(r.self_ty());
        let args: Vec<Arg> = r.args.iter().chain(own).cloned().collect();
        let declared = || self.cx.types.subst_effects(&self.cx.sig(m).ty.effects, &args);
        let parts: Vec<Ty> = match (self.cx.prove(r, &self.env), &*self.kind(t)) {
            (Some(Proof::Impl(i, _)), TyKind::Adt(d, args)) if self.cx.def(i).derived && self.cx.def(m).node.node(f::FN_BODY).is_none() => {
                (0..self.cx.variants(*d).len() as u32).flat_map(|v| self.cx.fields(*d, v, args)).map(|x| x.ty).collect()
            }
            (Some(Proof::Impl(i, args)), _) => {
                let name = self.cx.def(m).name;
                return match self.cx.def(i).members.iter().find(|x| self.cx.def(**x).name == name) {
                    Some(&found) => self.cx.types.subst_effects(&self.cx.sig(found).ty.effects, &args.into_iter().chain(own.iter().cloned()).collect::<Vec<_>>()),
                    None => declared(),
                };
            }
            // The digits of a float are calculated with checked arithmetic.
            (_, TyKind::Float(_)) if self.cx.def(m).name == "format" => return Effects::of(TRAP),
            (_, TyKind::Int(_) | TyKind::Float(_) | TyKind::Bool | TyKind::Char | TyKind::Str) => return Effects::default(),
            (_, _) if self.cx.def(m).node.node(f::FN_BODY).is_some() => return declared(),
            (_, TyKind::Ref(e) | TyKind::RefMut(e)) if self.cx.def(r.def).name != "Clone" => vec![*e],
            (_, TyKind::Ref(_) | TyKind::Fn(_) | TyKind::Callable(_) | TyKind::Ptr(_) | TyKind::PtrMut(_)) => return Effects::default(),
            (_, TyKind::Tuple(e)) => e.clone(),
            (_, TyKind::Array(e, _) | TyKind::Span(e)) => vec![*e],
            _ => return declared(),
        };
        let mut out = Effects::default();
        if within.contains(&t) {
            return out; // a type that contains itself behind a pointer
        }
        within.push(t);
        for p in parts {
            out.add(&self.provided(&TraitRef { def: r.def, args: vec![Arg::Ty(p)] }, m, own, within));
        }
        within.pop();
        out
    }

    /// The traits that provide a member with a name for a type, and may be used here.
    fn trait_members(&self, t: Ty, name: &str) -> Vec<(TraitRef, DefId)> {
        let mut out: Vec<(TraitRef, DefId)> = Vec::new();
        let named = |r: &TraitRef| self.cx.def(r.def).members.iter().copied().find(|m| self.cx.def(*m).name == name);
        let mut known: Vec<TraitRef> = self.env.iter().filter_map(|p| if let Pred::Trait(r) = p { Some(r.clone()) } else { None }).filter(|r| r.self_ty() == t).collect();
        match &*self.kind(t) {
            TyKind::Proj(r, item) => known.extend(self.cx.assoc_bounds(r, item, t)),
            TyKind::Dyn(r) => {
                let r = TraitRef { def: r.def, args: std::iter::once(Arg::Ty(t)).chain(r.args[1..].iter().cloned()).collect() };
                known.extend(self.cx.supertraits(&r));
                known.push(r);
            }
            _ => {}
        }
        for r in known {
            if let Some(m) = named(&r)
                && !out.iter().any(|x| x.1 == m) {
                    out.push((r, m));
                }
        }
        for (def, m) in self.cx.trait_members_named(name) {
            if out.iter().any(|x| x.1 == m) || !self.cx.in_scope(def, self.module()) {
                continue;
            }
            if self.cx.generics(def).params.len() == 1 {
                let r = TraitRef { def, args: vec![Arg::Ty(t)] };
                if self.cx.prove(&r, &self.env).is_some() {
                    out.push((r, m));
                }
                continue;
            }
            // The other arguments of the trait are those of the implementation for this type.
            for i in self.cx.impls_of(def) {
                if let Some(r) = self.cx.applied(i, t, &self.env) {
                    out.push((r, m));
                }
            }
        }
        out
    }

    pub fn find_method(&self, t: Ty, name: &str) -> Option<Found> {
        if let Some((m, args)) = self.cx.inherent(t, name) {
            return Some(Found::Inherent(m, args));
        }
        if let Some(b) = builtin::method(self.cx, t, name) {
            return Some(Found::Builtin(b));
        }
        let mut found = self.trait_members(t, name).into_iter();
        let (r, m) = found.next()?;
        match found.next() {
            Some((other, _)) if other.def != r.def => Some(Found::Ambiguous(r.def, other.def)),
            None => Some(Found::Trait(r, m)),
            Some((other, _)) => {
                // The trait is implemented more than once for this type. The arguments of the call say which one is meant.
                let mut all = vec![r, other];
                all.extend(found.map(|f| f.0));
                let g = self.cx.generics(all[0].def);
                let args = (0..all[0].args.len()).map(|i| if all.iter().all(|r| r.args[i] == all[0].args[i]) { all[0].args[i].clone() } else { param_arg(&self.cx.types, OPEN as usize, &g.params[i]) });
                Some(Found::Trait(TraitRef { def: all[0].def, args: args.collect() }, m))
            }
        }
    }
    /// The arguments of a trait as far as they are known.
    fn said(&self, r: &TraitRef) -> Vec<Option<Arg>> {
        r.args.iter().map(|a| Some(a.clone()).filter(|a| !self.cx.is_open(a))).collect()
    }

    // ---- paths ----

    /// What the front of an expression refers to. With `quiet`, a path that leads nowhere is not
    /// reported, because the caller asks again.
    pub fn head(&mut self, n: &'a Node, quiet: bool) -> Head {
        match n.kind {
            K::Name => {
                let name = n.text(f::NAME_NAME).unwrap_or("");
                if self.lookup(name).is_some() {
                    return Head::Value;
                }
                if name == "Self" {
                    return self.sc.self_ty.map_or(Head::Error, Head::Type);
                }
                if self.outside(name) {
                    if !quiet {
                        let hint = format!("add `{name}`, `&{name}` or `&mut {name}` to its capture list: `fn [{name}] (..) {{ .. }}`");
                        self.report("SYN-37", n, format!("`{name}` belongs to the function around this closure, which does not capture it"), Some(hint));
                    }
                    return Head::Error;
                }
                if let Some(i) = self.sc.generics.params.iter().position(|p| *p.name == *name) {
                    return match self.sc.generics.params[i].kind {
                        GKind::Type => Head::Type(self.cx.types.mk(TyKind::Param(i as u32, name.into()))),
                        GKind::Const => Head::ConstParam(i as u32),
                        GKind::Effect => Head::Error,
                    };
                }
                match self.cx.resolve(self.module(), &[name]) {
                    Some((res, 1)) => self.resolved(res),
                    // The start of a path into a package.
                    _ if self.cx.modules.iter().any(|m| m.path.split('.').next() == Some(name)) => Head::Module(vec![name.into()]),
                    _ => Head::Error, // the check for undefined names has reported it
                }
            }
            K::Index => {
                let base = n.node(f::INDEX_BASE).expect("an index has a base");
                match self.head(base, quiet) {
                    Head::Def(d) if self.is_type(d) => match as_type(n) {
                        Some(t) => Head::Type(self.lower(&t)),
                        None => {
                            if !quiet {
                                self.report("SYN-36", n, "these are not type arguments", None);
                            }
                            Head::Error
                        }
                    },
                    h if self.has_value(&h) => Head::Value,
                    other => other, // a function with arguments, which the call reads
                }
            }
            K::Dot => {
                let base = n.node(f::DOT_BASE).expect("a dot has a base");
                let name = n.text(f::DOT_MEMBER).unwrap_or("");
                match self.head(base, quiet) {
                    Head::Module(mut path) => {
                        path.push(name.into());
                        let parts: Vec<&str> = path.iter().map(String::as_str).collect();
                        match self.cx.follow(&parts, self.module()) {
                            Some((res, used)) if used == parts.len() => {
                                self.cx.link(self.module(), &res);
                                if let Res::Def(d) = res
                                    && !quiet && !self.cx.visible(d, self.module()) {
                                        self.report("MOD-11", n, format!("`{}` is private to its module", parts.join(".")), None);
                                    }
                                self.resolved(res)
                            }
                            _ if self.cx.modules.iter().any(|m| m.path.starts_with(&format!("{}.", parts.join(".")))) => Head::Module(path),
                            _ => {
                                if !quiet && !self.cx.may_exist(name) {
                                    let message = format!("the module `{}` has no item `{name}`", parts[..parts.len() - 1].join("."));
                                    let hint = self.cx.missing_item(&parts, self.module());
                                    self.report("MOD-8", n, message, hint);
                                }
                                Head::Error
                            }
                        }
                    }
                    Head::Def(d) if self.cx.def(d).kind == DefKind::Trait => {
                        match self.cx.def(d).members.iter().find(|m| self.cx.def(**m).name == name) {
                            Some(&m) => Head::TraitOnly(d, m),
                            None => {
                                if !quiet {
                                    self.report("TYP-48", n, format!("the trait `{}` has no member `{name}`", self.cx.def(d).name), None);
                                }
                                Head::Error
                            }
                        }
                    }
                    Head::Def(d) if self.is_type(d) => self.associated(None, d, name, n, quiet),
                    h if self.has_value(&h) => Head::Value,
                    Head::Type(t) => {
                        let d = if let TyKind::Adt(d, _) = &*self.kind(t) { *d } else { DefId(u32::MAX) };
                        self.associated(Some(t), d, name, n, quiet)
                    }
                    Head::Error => {
                        // The check for undefined names leaves paths alone, because their first name can be a package.
                        if !quiet && base.kind == K::Name {
                            let first = base.text(f::NAME_NAME).unwrap_or("");
                            let known = first == "Self" || self.outside(first) || self.sc.generics.params.iter().any(|p| *p.name == *first) || self.cx.may_exist(first) || self.cx.resolve(self.module(), &[first]).is_some();
                            if !known && first.starts_with(|c: char| c.is_ascii_lowercase()) {
                                self.cx.nothing_named(self.module(), base.span.start, &[first, name]);
                            }
                        }
                        Head::Error
                    }
                    _ => {
                        if !quiet {
                            self.report("TYP-48", n, format!("`{}` has no member `{name}`", short(base)), None);
                        }
                        Head::Error
                    }
                }
            }
            _ => Head::Value,
        }
    }

    /// Whether a head is a value, whose fields and elements are values: an expression or a constant.
    pub(crate) fn has_value(&self, h: &Head) -> bool {
        match h {
            Head::Value | Head::ConstParam(_) | Head::Number(..) => true,
            Head::Def(d) | Head::Member(d, _) | Head::Trait(_, d) => matches!(self.cx.def(*d).kind, DefKind::Const | DefKind::Static),
            _ => false,
        }
    }

    fn is_type(&self, d: DefId) -> bool {
        matches!(self.cx.def(d).kind, DefKind::Struct | DefKind::Enum | DefKind::Union | DefKind::Alias)
    }

    fn resolved(&self, res: Res) -> Head {
        match res {
            Res::Def(d) if self.is_type(d) && self.cx.generics(d).params.is_empty() => {
                let args = Vec::new();
                if self.cx.def(d).kind == DefKind::Alias {
                    let value = self.cx.def(d).node.node(f::TYPE_ALIAS_VALUE).expect("an alias has a type");
                    return Head::Type(self.cx.lower(value, &self.cx.scope(d)));
                }
                Head::Type(self.cx.adt(d, args))
            }
            Res::Def(d) => Head::Def(d),
            Res::Module(m) => Head::Module(self.cx.modules[m].path.split('.').map(String::from).collect()),
            Res::Prim(t) => Head::Type(t),
            Res::Trap => Head::Trap,
            Res::Assert => Head::Assert,
        }
    }

    /// `T.name`: a variant, a constant or an associated function. Without `t`, the arguments of the
    /// generic type `d` are not known yet.
    fn associated(&mut self, t: Option<Ty>, d: DefId, name: &str, n: &Node, quiet: bool) -> Head {
        if t.is_some_and(|t| self.cx.types.has_error(t)) {
            return Head::Error;
        }
        if d.0 != u32::MAX && self.cx.def(d).kind == DefKind::Enum
            && let Some(i) = self.cx.variants(d).iter().position(|v| v.name == name) {
                let args = t.and_then(|t| if let TyKind::Adt(_, args) = &*self.kind(t) { Some(args.clone()) } else { None });
                return Head::Variant(d, i as u32, args);
            }
        match t {
            Some(t) => {
                let k = self.kind(t);
                let numeric = matches!(*k, TyKind::Int(_) | TyKind::Float(_) | TyKind::Char);
                if numeric && (builtin::CONVERSIONS.contains(&name) || builtin::constant(self.cx, t, name).is_some()) {
                    return Head::Number(t, name.into());
                }
                match self.find_method(t, name) {
                    Some(Found::Inherent(m, args)) => return Head::Member(m, args.into_iter().map(Some).collect()),
                    Some(Found::Trait(r, m)) => return Head::Trait(r, m),
                    Some(Found::Builtin(_)) | Some(Found::Ambiguous(..)) | None => {}
                }
            }
            None => {
                if let Some((i, m)) = self.member_of(d, name) {
                    return Head::Member(m, vec![None; self.cx.generics(i).params.len()]);
                }
                if let Some(of) = self.cx.trait_for(d, name) {
                    if !quiet {
                        let shown = format!("{}[u8].{name}(..)", self.cx.def(d).name);
                        let message = format!("`{name}` is a function of the trait `{}`, and which one it is depends on the arguments of `{}`", self.cx.def(of).name, self.cx.def(d).name);
                        self.report("TYP-47", n, message, Some(format!("write them, as in `{shown}`")));
                    }
                    return Head::Error;
                }
            }
        }
        if let Some(t) = t.filter(|t| !quiet && !self.cx.types.has_error(*t)) {
            let one = self.cx.trait_members_named(name).into_iter().map(|x| x.0).find(|def| {
                let r = TraitRef { def: *def, args: vec![Arg::Ty(t)] };
                self.cx.generics(*def).params.len() == 1 && !self.cx.in_scope(*def, self.module()) && self.cx.prove(&r, &self.env).is_some()
            });
            if let Some(def) = one {
                let path = self.cx.path(def);
                self.report_fixed("MOD-10", n, format!("`{name}` is a function of the trait `{path}`, which is not in scope"), Some(format!("import it: `use {path};`")), self.importing(&path));
                return Head::Error;
            }
        }
        if !quiet && !self.cx.may_exist(name) {
            let shown = t.map_or(if d.0 == u32::MAX { String::new() } else { self.cx.def(d).name.to_string() }, |t| self.show(t));
            let variants = d.0 != u32::MAX && self.cx.def(d).kind == DefKind::Enum;
            let (code, hint) = if variants {
                let names: Vec<String> = self.cx.variants(d).iter().map(|v| v.name.clone()).collect();
                ("TYP-16", Some(format!("its variants are {}", names.join(", "))))
            } else {
                ("TYP-48", None)
            };
            let fix = self.near_associated(t, d, name, n);
            let message = format!("`{shown}` has no {} `{name}`", if variants { "variant or associated function" } else { "associated function or constant" });
            self.report_fixed(code, n, message, hint, fix.into_iter().collect());
        }
        Head::Error
    }

    /// A member of an inherent impl of a generic type whose arguments are not known, after its impl.
    pub(crate) fn member_of(&self, d: DefId, name: &str) -> Option<(DefId, DefId)> {
        self.cx.members_named(name).into_iter().find(|(i, _)| {
            let of = match &*self.kind(self.cx.header(*i).self_ty) {
                TyKind::Adt(x, _) => Some(*x),
                TyKind::Span(_) => self.cx.lang("Span"),
                TyKind::SpanMut(_) => self.cx.lang("SpanMut"),
                TyKind::Ptr(_) => self.cx.lang("Ptr"),
                TyKind::PtrMut(_) => self.cx.lang("PtrMut"),
                _ => None,
            };
            of == Some(d)
        })
    }

    /// A name or a dotted name that is not called.
    pub fn path_or_field(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let none = Vec::new();
        match self.head(n, false) {
            Head::Value => {}
            Head::Error => return self.error(n),
            Head::Def(d) => match self.cx.def(d).kind {
                DefKind::Const => {
                    let ty = self.cx.const_type(d);
                    return self.mk(ExprKind::Const(d, none), ty, n);
                }
                DefKind::Static => {
                    let foreign = self.cx.def(d).parent.is_some();
                    if (foreign || self.cx.def(d).node.flag(f::STATIC_MUTABLE)) && self.here().unsafe_depth == 0 {
                        let (code, what) = if foreign { ("FFI-3", "a foreign static") } else { ("MEM-31", "a `static var`") };
                        self.report(code, n, format!("{what} can change at any time, so using it is unsafe"), Some("use it inside `unsafe(\"why this is sound\") { .. }`".into()));
                    }
                    let ty = self.cx.const_type(d);
                    return self.mk(ExprKind::Static(d), ty, n);
                }
                DefKind::Fn => return self.function_value(d, vec![None; self.cx.generics(d).params.len()], n, want),
                _ => return self.not_a_value(n),
            },
            Head::Member(m, pre) => match self.cx.def(m).kind {
                DefKind::Const => {
                    let inf = Infer { of: self.cx.def(m).parent.expect("a member"), found: pre, lost: false, wanted: None };
                    let Some(args) = self.finish(inf, n) else { return self.error(n) };
                    let ty = self.cx.types.subst(self.cx.const_type(m), &args);
                    return self.mk(ExprKind::Const(m, args), ty, n);
                }
                _ => {
                    let own = self.cx.generics(m).params.len();
                    let mut pre = pre;
                    pre.resize(own, None);
                    return self.function_value(m, pre, n, want);
                }
            },
            Head::Trait(r, m) if self.cx.def(m).kind == DefKind::Const => {
                if let Some(i) = r.args.iter().position(|a| self.cx.is_open(a)) {
                    let (of, name) = (self.cx.def(r.def).name, self.cx.generics(r.def).params[i].name.clone());
                    self.report("TYP-47", n, format!("nothing says what `{name}` of the trait `{of}` is here"), None);
                    return self.error(n);
                }
                let ty = self.cx.types.subst(self.cx.const_type(m), &r.args);
                return self.mk(ExprKind::Const(m, r.args), ty, n);
            }
            Head::Variant(d, i, args) => {
                let v = &self.cx.variants(d)[i as usize];
                if !v.fields.is_empty() {
                    let hint = format!("write `{}({})`", short(n), v.fields.iter().map(|x| if v.positional { "..".into() } else { format!("{}: ..", x.name) }).collect::<Vec<_>>().join(", "));
                    self.report("TYP-16", n, format!("the variant `{}` has a payload", v.name), Some(hint));
                    return self.error(n);
                }
                return self.construct(n, d, i, args, &[], want);
            }
            Head::Number(t, name) => {
                if let Some((kind, ty)) = builtin::constant(self.cx, t, &name) {
                    return self.mk(kind, ty, n);
                }
                return self.not_a_value(n);
            }
            Head::ConstParam(i) => {
                let p = &self.sc.generics.params[i as usize];
                let ty = p.node.and_then(|g| g.node(f::GENERIC_CONST_TYPE)).map_or(self.cx.types.usize(), |t| self.lower(t));
                return self.mk(ExprKind::ConstParam(Const::Param(i, p.name.clone())), ty, n);
            }
            _ => return self.not_a_value(n),
        }
        if n.kind == K::Name {
            let l = self.lookup(n.text(f::NAME_NAME).unwrap_or("")).expect("the head is a local");
            self.check_ensures_use(l, n);
            let ty = self.here().locals[l as usize].ty;
            return self.mk(ExprKind::Local(l), ty, n);
        }
        let base = n.node(f::DOT_BASE).expect("a dot has a base");
        // A field of a parameter that `ensures` names is read from what it had on entry.
        let b = self.expr(base, None);
        self.field(b, n, false)
    }

    fn not_a_value(&mut self, n: &Node) -> Expr {
        self.report("TYP-2", n, format!("`{}` is not a value", short(n)), None);
        self.error(n)
    }

    /// Notes the arguments that are written in brackets after the name of a function. Returns whether they are right.
    fn written_args(&mut self, inf: &mut Infer, nodes: &'a [Node], n: &Node) -> bool {
        let d = inf.of;
        let g = self.cx.generics(d);
        let name = self.cx.def(d).name;
        let own: Vec<usize> = (g.own..g.params.len()).filter(|i| g.params[*i].kind != GKind::Effect).collect();
        if nodes.len() > own.len() {
            let message = format!("`{name}` takes {} generic argument{}, and this gives {}", own.len(), plural(own.len()), nodes.len());
            let fix = if own.is_empty() && g.own == nodes.len() { self.arguments_of_type(n) } else { None };
            let hint = fix.as_ref().map(|_| format!("they belong to the type: `{}`", self.owner_example(d)));
            self.report_fixed("TYP-47", n, message, hint, fix.into_iter().collect());
            return false;
        }
        for (i, a) in own.iter().zip(nodes) {
            let Some(t) = a.node(f::ARG_VALUE).and_then(as_type) else {
                self.report("SYN-36", a, "this is not a type argument", None);
                return false;
            };
            inf.found[*i] = Some(self.cx.arg(&t, g.params[*i].kind, &self.sc));
        }
        true
    }

    fn function_value(&mut self, d: DefId, pre: Vec<Option<Arg>>, n: &'a Node, want: Option<Ty>) -> Expr {
        let sig = self.cx.sig(d);
        let mut inf = Infer { of: d, found: pre, lost: false, wanted: None };
        // `run[u8]` says it, whatever is expected.
        if n.kind == K::Index
            && !self.written_args(&mut inf, n.list(f::INDEX_ARGS), n)
        {
            return self.error(n);
        }
        if let Some(TyKind::Fn(w) | TyKind::Callable(w)) = want.map(|t| (*self.kind(self.plain(t))).clone()) {
            self.cx.unify_fn(&sig.ty, &w, &mut inf.found);
        }
        let Some(args) = self.finish(inf, n) else { return self.error(n) };
        if sig.variadic && !self.naming {
            self.report("FFI-7", n, format!("`{}` takes any number of arguments, and no type of functions says that", self.cx.def(d).name), Some("wrap the call in a function with the arguments that are needed".into()));
        }
        // Whoever calls through a pointer of C promises the same (FFI-4).
        if sig.is_unsafe && !sig.ty.c && !self.naming {
            self.report("UNS-3", n, "an unsafe function can be called, and not used as a value", Some("wrap the call in a closure or a safe function".into()));
        }
        self.not_for_programs(d, n);
        if let Some(lacks) = self.lacking(d).filter(|_| !self.naming && !sig.is_unsafe) {
            self.report("UNS-7", n, format!("`{}` needs a processor with {lacks}, and whoever gets this value does not know that", self.cx.def(d).name), Some("wrap the call in a closure or a function that says why the processor has it".into()));
        }
        let ty = self.cx.types.subst_fn(&sig.ty, &args);
        let ty = self.cx.norm(self.cx.types.mk(TyKind::Fn(Box::new(ty))), &self.env);
        self.mk(ExprKind::Fn(d, args), ty, n)
    }

    // ---- inference ----

    /// A type of the callee with what is known put in; what is not known becomes an error type.
    fn partly(&self, inf: &Infer, t: Ty) -> Ty {
        let g = self.cx.generics(inf.of);
        let unknown = |i: usize, kind: GKind| match kind {
            GKind::Type => Arg::Ty(self.cx.types.error()),
            GKind::Const => Arg::Const(Const::Error),
            GKind::Effect => Arg::Effects(Effects { params: vec![(u32::MAX, g.params[i].name.clone())], ..Effects::default() }),
        };
        let args: Vec<Arg> = inf.found.iter().enumerate().map(|(i, a)| a.clone().unwrap_or_else(|| unknown(i, g.params[i].kind))).collect();
        self.cx.norm(self.cx.types.subst(t, &args), &self.env)
    }

    /// Whether everything in a type of the callee is known.
    fn known(&self, inf: &Infer, t: Ty) -> bool {
        let open_const = |c: &Const| matches!(c, Const::Param(i, _) if inf.found[*i as usize].is_none());
        let open_effects = |e: &Effects| e.params.iter().any(|p| inf.found[p.0 as usize].is_none());
        let open_arg = |a: &Arg| match a {
            Arg::Ty(_) => false,
            Arg::Const(c) => open_const(c),
            Arg::Effects(e) => open_effects(e),
        };
        !self.cx.types.any(t, &mut |k| match k {
            TyKind::Param(i, _) => inf.found[*i as usize].is_none(),
            TyKind::Array(_, c) => open_const(c),
            TyKind::Fn(s) | TyKind::Callable(s) => open_effects(&s.effects),
            TyKind::Adt(_, a) | TyKind::Closure(_, a) => a.iter().any(open_arg),
            TyKind::Dyn(r) | TyKind::Proj(r, _) => r.args.iter().any(open_arg),
            _ => false,
        })
    }

    /// Takes what an expected type says about the parameters. It is only advice: what does not fit
    /// is found when the result is compared with it.
    fn advise(&self, inf: &mut Infer, pattern: Ty, want: Option<Ty>) {
        let Some(want) = want else { return };
        let mut found = inf.found.clone();
        let want = if matches!(&*self.kind(pattern), TyKind::Param(..)) { want } else { self.plain(want) };
        inf.lost |= self.cx.types.has_error(want);
        if *self.kind(want) == TyKind::Never {
            return;
        }
        if !self.cx.unify(pattern, want, &mut found) {
            inf.wanted = Some((pattern, want));
            return;
        }
        for (old, new) in inf.found.iter_mut().zip(found) {
            // A trait object is what a value may become, not what it is made as.
            let useful = |a: &Arg| match a {
                Arg::Ty(t) => !self.cx.types.has_error(*t) && !matches!(&*self.kind(*t), TyKind::Dyn(_)),
                Arg::Const(c) => *c != Const::Error,
                Arg::Effects(_) => false,
            };
            if old.is_none() {
                *old = new.filter(useful);
            }
        }
    }

    /// Learns parameters from the type of an argument.
    fn learn(&self, inf: &mut Infer, pattern: Ty, actual: Ty) -> bool {
        let bare = matches!(&*self.kind(pattern), TyKind::Param(..));
        let actual = if bare { self.cx.norm(actual, &self.env) } else { self.plain(actual) };
        inf.lost |= self.cx.types.has_error(actual);
        if *self.kind(actual) == TyKind::Never {
            return true;
        }
        if let (TyKind::Ref(p), TyKind::RefMut(a)) = (&*self.kind(pattern), &*self.kind(actual)) {
            return self.cx.unify(*p, *a, &mut inf.found);
        }
        if let (TyKind::Param(i, _), Some(Some(Arg::Ty(old)))) = (&*self.kind(pattern), inf.found.get(match &*self.kind(pattern) { TyKind::Param(i, _) => *i as usize, _ => 0 })) {
            // One argument is static data and another is not: neither is static in the callee.
            if *old != actual && self.cx.types.plain(*old) == self.cx.types.plain(actual) {
                inf.found[*i as usize] = Some(Arg::Ty(self.cx.types.plain(actual)));
                return true;
            }
        }
        let mut found = inf.found.clone();
        let fits = self.cx.unify(pattern, actual, &mut found);
        if fits {
            inf.found = found;
        } else if let TyKind::Static(t) = *self.kind(pattern) {
            // What borrows is no `static T`. That is said when the argument is held against its type.
            return self.learn(inf, t, actual);
        }
        fits
    }

    /// The borrow that a bound such as `Q: KeyOf[u32]` is mostly there for, by `impl[K] KeyOf[K] for &K`, or the array by
    /// `impl[T, const N: usize] Elements[T] for [T; N]`. It is only a hint for literals.
    fn usual(&self, inf: &Infer, pattern: Ty, value: &Node) -> Option<Ty> {
        let shape = |t: Ty| match &*self.kind(t) {
            TyKind::Array(..) => matches!(value.kind, K::Array | K::ArrayRepeat),
            TyKind::Ref(_) => value.kind == K::Unary && value.word(f::UNARY_OP) == Some("ref"),
            TyKind::Param(..) => true,
            _ => false,
        };
        let TyKind::Param(i, _) = *self.kind(pattern) else { return None };
        if inf.found[i as usize].is_some() {
            return None;
        }
        self.cx.preds(inf.of).iter().find_map(|p| {
            let Pred::Trait(r) = p else { return None };
            if r.self_ty() != pattern || r.args.len() < 2 || !r.args[1..].iter().all(|a| a.ty().is_some_and(|t| self.known(inf, t))) {
                return None;
            }
            // If none has the form of the value, one for a borrow says what is meant.
            let borrow = |t: Ty| matches!(&*self.kind(t), TyKind::Ref(_));
            let all = self.cx.impls_of(r.def);
            [true, false].iter().find_map(|by_shape| all.iter().find_map(|&d| {
                let header = self.cx.header(d);
                let own = header.trait_ref.as_ref()?;
                let mut found = vec![None; self.cx.generics(d).params.len()];
                if let TyKind::Array(_, Const::Param(i, _)) = *self.kind(header.self_ty) {
                    found[i as usize] = Some(Arg::Const(Const::Error));
                }
                let fits = own.args[1..].iter().zip(&r.args[1..]).all(|(a, b)| a.ty().zip(b.ty()).is_some_and(|(a, b)| self.cx.unify(a, self.partly(inf, b), &mut found)));
                let full: Option<Vec<Arg>> = found.into_iter().collect();
                let t = self.cx.types.subst(header.self_ty, &full.filter(|_| fits && if *by_shape { shape(header.self_ty) } else { borrow(header.self_ty) })?);
                Some(t)
            }))
        })
    }

    /// If a type implements the trait of a bound for only one choice of what is still unknown, that is meant: a
    /// `Vec[u32]` is `Elements[u32]` and of nothing else.
    fn learn_from_impls(&self, inf: &mut Infer) {
        if inf.found.iter().all(Option::is_some) {
            return;
        }
        for p in self.cx.preds(inf.of).iter() {
            let Pred::Trait(r) = p else { continue };
            if !self.known(inf, r.self_ty()) || r.args[1..].iter().all(|a| a.ty().is_none_or(|t| self.known(inf, t))) {
                continue;
            }
            let me = self.partly(inf, r.self_ty());
            let mut all: Vec<TraitRef> = self.env.iter().filter_map(|p| match p {
                Pred::Trait(t) if t.def == r.def && t.self_ty() == me => Some(t.clone()),
                _ => None,
            }).collect();
            all.extend(self.cx.impls_of(r.def).iter().filter_map(|&i| self.cx.applied(i, me, &self.env)));
            all.dedup();
            if let [one] = &all[..] {
                for (a, b) in r.args[1..].iter().zip(&one.args[1..]) {
                    if let (Arg::Ty(a), Arg::Ty(t)) = (a, b)
                        && !self.cx.is_open(b)
                    {
                        self.cx.unify(*a, *t, &mut inf.found);
                    }
                }
            }
        }
    }

    /// What the bounds with call signatures say about parameters, once the callable is known.
    fn learn_from_bounds(&self, inf: &mut Infer) {
        for p in self.cx.preds(inf.of).iter() {
            if let Pred::Equal(r, name, t) = p {
                if !self.known(inf, *t) && self.known(inf, r.self_ty()) {
                    let is = self.partly(inf, self.cx.types.mk(TyKind::Proj(r.clone(), name.clone())));
                    self.cx.unify(*t, is, &mut inf.found);
                }
                continue;
            }
            let Pred::Call(t, _, sig) = p else { continue };
            if self.known(inf, *t)
                && let Some((_, mut actual)) = self.callable(self.partly(inf, *t)) {
                    // What takes any borrow takes a `static` one.
                    for (x, takes) in sig.params.iter().zip(actual.params.iter_mut()) {
                        let gets = self.partly(inf, *x);
                        if self.known(inf, *x) && says_more(self.cx, gets, *takes) {
                            *takes = gets;
                        }
                    }
                    self.cx.unify_fn(sig, &actual, &mut inf.found);
                }
        }
    }

    /// The arguments, once everything has been learned: defaults fill what is left, and each is held
    /// against its parameter.
    fn finish(&mut self, inf: Infer, n: &Node) -> Option<Vec<Arg>> {
        let g = self.cx.generics(inf.of);
        let mut out: Vec<Arg> = Vec::new();
        // Any type can implement a trait. Only a default method that owns its receiver would lose a
        // linear one.
        let of = self.cx.def(inf.of);
        let lends = of.node.kind == K::Fn && (of.node.node(f::FN_BODY).is_none() || self.cx.sig(inf.of).receiver != Some(Receiver::Value));
        for (i, p) in g.params.iter().enumerate() {
            let default = || p.node.filter(|n| n.kind == K::GenericType).and_then(|n| n.node(f::GENERIC_TYPE_DEFAULT));
            let arg = match (&inf.found[i], p.kind) {
                (Some(a), _) => a.clone(),
                (None, GKind::Effect) => Arg::Effects(Effects::default()),
                (None, _) => match default() {
                    Some(d) => Arg::Ty(self.cx.lower(d, &self.cx.scope(inf.of))),
                    None if inf.lost => return None,
                    // This is not what is wrong here.
                    None if let Some((pattern, want)) = inf.wanted => {
                        self.mismatch(self.partly(&inf, pattern), want, n);
                        return None;
                    }
                    None => {
                        let def = self.cx.def(inf.of);
                        let name = if def.name.is_empty() { self.show(self.cx.header(inf.of).self_ty) } else { def.name.to_string() };
                        let (after, shown) = if def.kind == DefKind::Fn && i < g.own { ("type", self.owner_example(inf.of)) } else { ("name", example(def.kind, &name, n)) };
                        let hint = format!("write it in brackets after the {after}, as in `{shown}`, or say what type the result has");
                        self.report("TYP-47", n, format!("nothing says what `{}` is in this use of `{name}`", p.name), Some(hint));
                        return None;
                    }
                },
            };
            // What is wrong with the type of a receiver has been said where the receiver got it.
            let received = i < g.own && self.cx.def(inf.of).kind == DefKind::Fn && self.cx.sig(inf.of).receiver.is_some() && {
                // An `impl` can be for fewer types than its receiver allows.
                let block = self.cx.def(inf.of).parent.expect("it is a method");
                self.cx.def(block).kind != DefKind::Impl || p.reference || !self.cx.takes_borrows(self.cx.header(block).self_ty, i as u32)
            };
            if (p.node.is_some() || !lends) && !received && !self.check_arg(&arg, p, n, inf.of) {
                return None;
            }
            // What a `Box` or a pointer leads to can be a trait object. Anything else that has a type
            // parameter may hold a value of it.
            if let Arg::Ty(t) = arg
                && matches!(&*self.kind(t), TyKind::Dyn(_))
                && p.node.is_some()
                && !(i < g.own && self.points(inf.of))
            {
                self.cx.no_size(self.module(), n, t, &format!("`{}` of `{}` would be", p.name, of.name));
                return None;
            }
            out.push(arg);
        }
        for p in self.cx.preds(inf.of).iter() {
            if self.wants_a_borrow(p, &out, inf.of, n) || !self.holds(p, &out, inf.of, n) {
                return None;
            }
        }
        // `Atomic.new(1.5)` names no type that could have been looked at.
        if let (Some(of), Some(t)) = (self.cx.def(inf.of).parent.filter(|p| self.cx.def(*p).kind == DefKind::Impl), out.first().and_then(Arg::ty))
            && let TyKind::Adt(d, _) = &*self.kind(self.cx.header(of).self_ty)
            && let Some((code, why)) = self.cx.unfit(self.module(), *d, t) {
                self.report(code, n, why, None);
                return None;
            }
        Some(out)
    }

    /// Whether a function belongs to a type that holds its parameter behind a pointer.
    fn points(&self, d: DefId) -> bool {
        let def = self.cx.def(d);
        let of = if def.kind == DefKind::Impl { Some(d) } else { def.parent.filter(|p| self.cx.def(*p).kind == DefKind::Impl) };
        self.cx.points(d) || of.is_some_and(|i| match &*self.kind(self.cx.header(i).self_ty) {
            TyKind::Ptr(_) | TyKind::PtrMut(_) => true,
            TyKind::Adt(d, _) => self.cx.points(*d),
            _ => false,
        })
    }

    /// A type parameter takes ref types and linear types only if it says so (TYP-30). Returns whether this one fits.
    fn check_arg(&self, a: &Arg, p: &GParam, n: &Node, of: DefId) -> bool {
        let Arg::Ty(t) = a else { return true };
        let name = self.cx.def(of).name;
        if !p.reference && self.cx.is_ref(*t, &self.sc.generics) {
            let hint = match &*self.kind(*t) {
                TyKind::Str => "a `String` owns its text",
                TyKind::Span(_) | TyKind::SpanMut(_) => "a `Vec` owns its elements",
                _ => "use a type that owns its value, or static data",
            };
            // A parameter of this function for a callable, which is not only called.
            if let TyKind::Param(i, f) = &*self.kind(*t)
                && self.sc.generics.params.get(*i as usize).and_then(|p| p.node).is_some_and(takes_callables)
            {
                let message = format!("`{}` of `{name}` takes no borrows, and a callable of type `{f}` may hold some", p.name);
                let hint = format!("a callable that is kept must not borrow: let the parameter have the type `static {f}`");
                let fixes = self.as_static(f).into_iter().chain(self.as_reference(of, p)).collect();
                self.report_fixed("TYP-30", n, message, Some(hint), fixes);
                return false;
            }
            let closure = matches!(&*self.kind(*t), TyKind::Closure(..));
            let message = if closure {
                format!("`{}` of `{name}` takes no borrows, and this closure holds some", p.name)
            } else {
                format!("`{}` of `{name}` takes no borrows or views, and `{}` is one", p.name, self.show(*t))
            };
            let library = self.cx.modules[self.cx.def(of).module].library;
            let hint = if library { hint.into() } else { format!("a type parameter that also takes borrows is declared as `ref {}`", p.name) };
            self.report_fixed("TYP-30", n, message, Some(hint), self.as_reference(of, p).into_iter().collect());
            false
        } else if !p.linear && self.cx.is_linear(*t, &self.sc.generics) {
            self.report("TYP-30", n, format!("`{}` of `{name}` takes no linear types, and `{}` is one", p.name, self.show(*t)), None);
            false
        } else {
            true
        }
    }

    /// Reports a value that cannot go to another thread, or cannot be used by several (CON-5).
    fn stays_here(&self, r: &TraitRef, n: &Node) {
        let bad = self.cx.unsent(r, &self.env);
        let (t, part) = (self.plain(r.self_ty()), bad.self_ty());
        let whole = if matches!(&*self.kind(t), TyKind::Closure(..)) { "this closure".into() } else { format!("a `{}`", self.show(t)) };
        let can = |r: &TraitRef| if self.cx.is_lang(r.def, "Send") { "go to another thread" } else { "be used by several threads at once" };
        let name = self.cx.def(bad.def).name;
        let message = if part == t && bad.def == r.def {
            format!("{whole} cannot {}: it is not `{name}`", can(r))
        } else {
            format!("{whole} cannot {}: it holds a `{}`, which is not `{name}`", can(r), self.show(part))
        };
        let of = if let TyKind::Adt(d, _) = &*self.kind(part) { self.cx.path(*d) } else { String::new() };
        let hint = match (&*self.kind(part), of.as_str()) {
            (_, "alloc.rc.Rc") => Some("an `Arc` counts its owners so that they can be on several threads".into()),
            (_, "core.cell.Cell" | "core.cell.Interior") => Some("an `Atomic` or a `Mutex` can be changed by several threads".into()),
            (TyKind::Param(_, p), _) => Some(format!("add the bound: `{p}: {name}`")),
            (TyKind::Dyn(_), _) => Some(format!("say that it only holds what is: `{} + {name}`", self.show(part))),
            (TyKind::Ptr(_) | TyKind::PtrMut(_), _) => Some(format!("a type that keeps the accesses of several threads apart can say so with `unsafe(\"..\") impl {name} for`")),
            _ => None,
        };
        self.report("CON-5", n, message, hint);
    }

    /// Reports an argument of a type for which a bound does not hold, if it holds for a borrow of it.
    fn wants_a_borrow(&self, p: &Pred, args: &[Arg], of: DefId, n: &Node) -> bool {
        let Pred::Trait(r) = p else { return false };
        let generic = r.self_ty();
        if !matches!(&*self.kind(generic), TyKind::Param(..)) || self.cx.def(of).kind != DefKind::Fn || r.args.len() < 2 {
            return false;
        }
        let own = self.cx.types.subst_trait(r, args);
        let mut lent = own.clone();
        lent.args[0] = Arg::Ty(self.cx.types.mk(TyKind::Ref(own.self_ty())));
        if self.cx.prove(&own, &self.env).is_some() || self.cx.prove(&lent, &self.env).is_none() {
            return false;
        }
        let sig = self.cx.sig(of);
        let given = if n.kind == K::Call { n.list(f::CALL_ARGS) } else { &[] };
        let Some(j) = sig.ty.params.iter().position(|t| *t == generic) else { return false };
        let Some(at) = (j + given.len()).checked_sub(sig.ty.params.len()).and_then(|j| given.get(j)?.node(f::ARG_VALUE)) else { return false };
        let start = at.span.start as usize;
        let fix = Fix { title: "lend it".into(), grade: Grade::Auto, replace: vec![Replacement { start, end: start, text: "&".into() }] };
        self.report_fixed("TYP-36", at, format!("a borrow is expected here: `{}`", self.show(lent.self_ty())), None, vec![fix]);
        true
    }

    /// Checks a bound of the callee.
    fn holds(&self, p: &Pred, args: &[Arg], of: DefId, n: &Node) -> bool {
        match p {
            Pred::Ref(_) => true,
            Pred::Equal(r, name, want) => {
                let bound = p;
                let r = self.cx.types.subst_trait(r, args);
                let t = r.self_ty();
                let is = self.cx.norm(self.cx.types.mk(TyKind::Proj(r, name.clone())), &self.env);
                let want = self.cx.norm(self.cx.types.subst(*want, args), &self.env);
                if is == want || self.cx.types.has_error(is) || self.cx.types.has_error(want) || says_more(self.cx, is, want) && self.cx.only_taken(of, bound) {
                    return true;
                }
                self.report("TYP-53", n, format!("the `{name}` of `{}` is `{}`, and `{}` is needed here", self.show(t), self.show(is), self.show(want)), None);
                false
            }
            Pred::Trait(r) => {
                let r = self.cx.types.subst_trait(r, args);
                if self.cx.prove(&r, &self.env).is_some() {
                    return true;
                }
                let (t, name) = (r.self_ty(), self.cx.def(r.def).name);
                if self.cx.is_lang(r.def, "Send") || self.cx.is_lang(r.def, "Sync") {
                    self.stays_here(&r, n);
                    return false;
                }
                let fix = self.implementing(t, name).filter(|_| r.args.len() == 1);
                let hint = match &*self.kind(t) {
                    _ if fix.is_some() => None,
                    TyKind::Param(_, p) => Some(format!("add the bound: `{p}: {name}`")),
                    TyKind::Adt(d, _) if self.cx.def(*d).module == self.module() => Some(format!("implement `{name}` for `{}`", self.show(t))),
                    // Other closures do.
                    _ => self.callable(t).and_then(|_| {
                        self.cx.impls_of(r.def).iter().find_map(|i| {
                            self.cx.preds(*i).iter().find_map(|p| match p {
                                Pred::Call(_, kind, sig) => Some(format!("what implements it by being called is `{kind}{}`", self.cx.show_sig(sig))),
                                _ => None,
                            })
                        })
                    }),
                };
                let of: Vec<String> = r.args[1..].iter().filter_map(|a| Some(self.show(a.ty()?))).collect();
                let of = if of.is_empty() { String::new() } else { format!("[{}]", of.join(", ")) };
                self.report_fixed("TYP-36", n, format!("`{}` does not implement `{name}{of}`, which this needs", self.show(t)), hint, fix.into_iter().collect());
                false
            }
            Pred::Call(t, kind, sig) => {
                let (t, want) = (self.cx.types.subst(*t, args), self.cx.types.subst_fn(sig, args));
                let want = self.norm_fn(&want);
                let Some((have, actual)) = self.callable(t) else {
                    self.report("TYP-40", n, format!("`{}` cannot be called, and this needs `fn{}`", self.show(t), self.cx.show_sig(&want)), None);
                    return false;
                };
                let actual = self.norm_fn(&actual);
                if have > *kind {
                    let why = if have == CallKind::FnOnce { "moves a captured value out, so it can be called only once" } else { "changes what it captured" };
                    self.report("TYP-40", n, format!("this closure {why}, and `{kind}` is needed here"), None);
                    return false;
                }
                if !fits(&self.cx.as_wanted(t, actual.clone(), &want), &want) {
                    let over = actual.effects.beyond(&want.effects);
                    let message = if !over.is_empty() && actual.params == want.params && actual.ret == want.ret {
                        format!("this closure has the effects {}, and only {} are allowed here", actual.effects, want.effects)
                    } else {
                        format!("this is `fn{}`, and `fn{}` is needed here", self.cx.show_sig(&actual), self.cx.show_sig(&want))
                    };
                    let ordering = matches!(&*self.kind(want.ret), TyKind::Adt(d, _) if self.cx.path(*d) == "core.cmp.Ordering");
                    let hint = ordering.then(|| "`a.x.cmp(&b.x)` gives an `Ordering`, and `a.x.cmp(&b.x).then(a.y.cmp(&b.y))` compares `y` where `x` is equal; there are also `Ordering.less`, `equal` and `greater`".to_string());
                    let fixes = if over.is_empty() { Vec::new() } else { self.allowing(p, &over, of).into_iter().collect() };
                    self.report_fixed(if over.is_empty() { "TYP-40" } else { "EFF-10" }, n, message, hint.filter(|_| actual.ret != want.ret), fixes);
                    return false;
                }
                true
            }
        }
    }
    fn norm_fn(&self, x: &FnTy) -> FnTy {
        self.cx.norm_fn(x, &self.env)
    }

    // ---- calls ----

    pub fn call(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let callee = n.node(f::CALL_CALLEE).expect("a call has a callee");
        let args = n.list(f::CALL_ARGS);
        let (path, explicit): (&'a Node, Option<&'a [Node]>) = match callee.kind {
            K::Index => {
                let inner = callee.node(f::INDEX_BASE).expect("an index has a base");
                match self.head(inner, true) {
                    Head::Value if inner.kind == K::Dot && self.names_method(inner) => (inner, Some(callee.list(f::INDEX_ARGS))),
                    Head::Def(d) if self.cx.def(d).kind == DefKind::Fn => (inner, Some(callee.list(f::INDEX_ARGS))),
                    Head::Member(..) | Head::Trait(..) => (inner, Some(callee.list(f::INDEX_ARGS))),
                    _ => (callee, None),
                }
            }
            _ => (callee, None),
        };
        match self.head(path, false) {
            Head::Value => {
                if self.here().clause == Some("ensures") && path.kind == K::Name && path.text(f::NAME_NAME) == Some("old") {
                    return self.old(n, args);
                }
                if path.kind == K::Dot {
                    return self.method(n, path, explicit, args, want);
                }
                let e = self.expr(path, None);
                self.call_value(n, e, args)
            }
            Head::Error => {
                // The arguments may have problems of their own.
                if path.kind == K::Name && path.text(f::NAME_NAME) == Some("old") && self.here().clause == Some("ensures") {
                    return self.old(n, args);
                }
                for a in args {
                    a.node(f::ARG_VALUE).map(|v| self.expr(v, None));
                }
                self.error(n)
            }
            Head::Def(d) => match self.cx.def(d).kind {
                DefKind::Fn => {
                    let pre = vec![None; self.cx.generics(d).params.len()];
                    self.call_fn(n, d, pre, explicit, None, args, want, None)
                }
                DefKind::Struct | DefKind::Union => self.construct(n, d, 0, None, args, want),
                _ => {
                    self.report("TYP-2", callee, format!("`{}` cannot be called", short(callee)), None);
                    self.error(n)
                }
            },
            Head::Type(t) => match &*self.kind(t) {
                TyKind::Adt(d, targs) if self.cx.def(*d).kind != DefKind::Enum => self.construct(n, *d, 0, Some(targs.clone()), args, want),
                TyKind::Error => self.error(n),
                _ => {
                    let hint = match &*self.kind(t) {
                        TyKind::Int(_) | TyKind::Float(_) => Some(format!("there are no casts: `{}.from(x)` converts a number", self.show(t))),
                        TyKind::Adt(..) => Some("name one of its variants".into()),
                        _ => None,
                    };
                    self.report("TYP-43", callee, format!("`{}` is a type, and calling it makes no value", self.show(t)), hint);
                    self.error(n)
                }
            },
            Head::Variant(d, i, targs) => self.construct(n, d, i, targs, args, want),
            Head::Member(m, mut pre) => {
                if self.cx.def(m).kind != DefKind::Fn {
                    let e = self.expr(path, None);
                    return self.call_value(n, e, args);
                }
                pre.resize(self.cx.generics(m).params.len(), None);
                self.call_fn(n, m, pre, explicit, None, args, want, None)
            }
            Head::Trait(_, m) | Head::TraitOnly(_, m) if self.cx.def(m).kind != DefKind::Fn => {
                let e = self.expr(path, None);
                self.call_value(n, e, args)
            }
            Head::Trait(r, m) => {
                let mut pre = self.said(&r);
                pre.resize(self.cx.generics(m).params.len(), None);
                self.call_fn(n, m, pre, explicit, None, args, want, Some(r.def))
            }
            Head::TraitOnly(d, m) => {
                let pre = vec![None; self.cx.generics(m).params.len()];
                self.call_fn(n, m, pre, explicit, None, args, want, Some(d))
            }
            Head::Number(t, name) => self.convert(n, t, &name, args),
            Head::Trap | Head::Assert => {
                let is_trap = matches!(self.head(path, true), Head::Trap);
                let str_ = self.cx.types.mk(TyKind::Static(self.cx.types.mk(TyKind::Str)));
                let ty = if is_trap { str_ } else { self.cx.types.bool() };
                let [a] = args else {
                    self.report("ERR-11", n, format!("`{}` takes one argument", short(path)), None);
                    return self.error(n);
                };
                let v = a.node(f::ARG_VALUE).expect("an argument has a value");
                let e = self.check(v, ty);
                self.traps(n, &format!("`{}`", short(path)));
                let ret = if is_trap { self.cx.types.never() } else { self.cx.types.unit() };
                self.mk(ExprKind::Call(if is_trap { Callee::Trap } else { Callee::Assert }, vec![e], None), ret, n)
            }
            Head::Module(_) | Head::ConstParam(_) => self.not_a_value(callee),
        }
    }

    /// Whether `x.m[..]` can only be a method with type arguments: `x` has no field of that name.
    fn names_method(&mut self, n: &'a Node) -> bool {
        let mark = self.mark();
        let base = n.node(f::DOT_BASE).expect("a dot has a base");
        let e = self.expr(base, None);
        let name = n.text(f::DOT_MEMBER).unwrap_or("");
        let is = self.derefs(e.ty).iter().any(|(t, _)| self.find_method(*t, name).is_some());
        if is {
            // The call needs it at once. To check it again would take twice as long for each call inside of another.
            self.ready = Some((base, e));
        } else {
            self.back(mark);
        }
        is
    }

    /// `old(e)`: the value of `e` on entry (CTR-4).
    fn old(&mut self, n: &'a Node, args: &'a [Node]) -> Expr {
        let Some(v) = args.first().and_then(|a| a.node(f::ARG_VALUE)) else { return self.error(n) };
        self.frame().clause = Some("old");
        let e = self.expr(v, None);
        self.frame().clause = Some("ensures");
        if !self.is_error(&e) && !self.is_copy(e.ty) {
            self.report("CTR-4", v, format!("`old` keeps a copy, and `{}` is not `Copy`", self.show(e.ty)), None);
            return self.error(n);
        }
        let ty = e.ty;
        let fr = self.frame();
        let id = fr.locals.len() as LocalId;
        fr.locals.push(Local { name: String::new(), ty, mutable: false, span: n.span, changed: Default::default() });
        fr.old.push((id, e));
        self.mk(ExprKind::Local(id), ty, n)
    }

    fn convert(&mut self, n: &'a Node, to: Ty, name: &str, args: &'a [Node]) -> Expr {
        let [a] = args else {
            self.report("TYP-43", n, format!("`{}.{name}` takes one argument", self.show(to)), None);
            return self.error(n);
        };
        let v = a.node(f::ARG_VALUE).expect("an argument has a value");
        // `u32.from(7)` converts nothing: the literal is of the target type at once.
        let want = match (name, &*self.kind(self.plain(to))) {
            ("from", _) if self.soft(v) => Some(to),
            ("from_bits", TyKind::Float(bits)) => Some(self.cx.types.int(Int::U(*bits))),
            _ => None,
        };
        let e = self.expr(v, want);
        let from = self.plain(e.ty);
        if self.is_error(&e) || e.never {
            return self.error(n);
        }
        match builtin::conversion(self.cx, name, from, to) {
            Some(m) => {
                let Callee::Op(..) = Callee::Op(m.op, vec![from, to]) else { unreachable!() };
                self.mk(ExprKind::Call(Callee::Op(m.op, vec![from, to]), vec![e], None), m.ret, n)
            }
            None => {
                let hint = match &*self.kind(from) {
                    TyKind::Ref(_) | TyKind::RefMut(_) => Some(format!("`*{}` is the value behind the borrow", short(v))),
                    _ => builtin::conversion_hint(self.cx, from, to, &short(v)),
                };
                let code = if name == "from" { "TYP-44" } else { "TYP-43" };
                let message = format!("`{}.{name}` is not defined for `{}`", self.show(to), self.show(from));
                self.report_fixed(code, n, message, hint, self.other_conversions(from, to, v, n));
                self.error(n)
            }
        }
    }

    /// If all names are right and only their order is not (SYN-34): the arguments as they should stand, and the fix.
    fn in_order(&self, args: &'a [Node], names: &[&str]) -> Option<(Vec<&'a Node>, Fix)> {
        let places: Vec<usize> = args.iter().map(|a| names.iter().position(|n| a.text(f::ARG_NAME) == Some(*n))).collect::<Option<_>>()?;
        let mut each = places.clone();
        each.sort_unstable();
        if args.len() != names.len() || each != (0..names.len()).collect::<Vec<_>>() || places == each {
            return None;
        }
        let mut sorted: Vec<&'a Node> = args.iter().collect();
        sorted.sort_by_key(|a| names.iter().position(|n| a.text(f::ARG_NAME) == Some(*n)));
        let text = self.cx.modules[self.module()].text;
        let of = |a: &Node| text.get(a.span.start as usize..a.span.end as usize).unwrap_or("").to_string();
        let replace = args.iter().zip(&sorted).map(|(a, b)| Replacement { start: a.span.start as usize, end: a.span.end as usize, text: of(b) }).collect();
        // The values are calculated in the new order. Nobody can tell if at most one of them does something.
        let mut acts = 0;
        for a in args {
            let mut does = false;
            walk(a, &mut |_, n| does |= n.kind == K::Call || n.kind == K::Unary && n.word(f::UNARY_OP) == Some("ref_mut"));
            acts += does as usize;
        }
        Some((sorted, Fix { title: "put them in order".into(), grade: if acts < 2 { Grade::Auto } else { Grade::Review }, replace }))
    }

    /// Reads the arguments of a call in order, checking names against the parameters (SYN-34).
    fn arguments(&mut self, n: &Node, args: &'a [Node], names: &[String], what: &str) -> Option<Vec<&'a Node>> {
        let values: Vec<&'a Node> = args.iter().filter_map(|a| a.node(f::ARG_VALUE)).collect();
        if args.len() != names.len() {
            let list = names.join(", ");
            let message = format!("{what} takes {} argument{}, and this gives {}", names.len(), plural(names.len()), args.len());
            let hint = if names.is_empty() { None } else { Some(format!("its parameters are: {list}")) };
            self.report("SYN-12", n, message, hint);
            for v in values {
                self.expr(v, None);
            }
            return None;
        }
        let known: Vec<&str> = names.iter().map(String::as_str).collect();
        if let Some((sorted, fix)) = self.in_order(args, &known) {
            let message = "the arguments are named in the order of the parameters".to_string();
            self.report_fixed("SYN-34", n, message, Some(format!("that is {}", known.join(", "))), vec![fix]);
            return Some(sorted.into_iter().filter_map(|a| a.node(f::ARG_VALUE)).collect());
        }
        for (a, name) in args.iter().zip(names) {
            match a.text(f::ARG_NAME) {
                Some(given) if given != name => {
                    let hint = format!("the arguments are named in this order: {}", names.join(", "));
                    self.report("SYN-34", a, format!("`{name}` comes here, not `{given}`"), Some(hint));
                    for v in values {
                        self.expr(v, None);
                    }
                    return None;
                }
                _ => {}
            }
        }
        Some(values)
    }

    /// Checks the arguments of a generic call against the parameters' types and learns from them.
    /// Arguments that would only take a default type come last (TYP-46).
    fn infer_args(&mut self, inf: &mut Infer, patterns: &[Ty], values: &[&'a Node]) -> Vec<Expr> {
        let mut out: Vec<Option<Expr>> = values.iter().map(|_| None).collect();
        for late in [false, true] {
            for (i, v) in values.iter().enumerate() {
                if out[i].is_some() {
                    continue;
                }
                let known = self.known(inf, patterns[i]);
                if !late && !known && self.soft(v) {
                    continue;
                }
                let want = self.partly(inf, patterns[i]);
                let mark = self.mark();
                self.given = self.gets(inf, patterns[i], v);
                let mut e = self.expr(v, Some(self.usual(inf, patterns[i], v).unwrap_or(want)));
                if !known && self.is_error(&e) && !self.troubled(&mark) {
                    // The type that is expected has gaps, and nobody has said so. Without it, the argument itself says what is missing.
                    e = self.expr(v, None);
                }
                // Only another argument could say more.
                let more = out.iter().enumerate().any(|(j, o)| j != i && o.is_none());
                if !late && !known && more && self.troubled(&mark) && self.cx.problems.borrow().last().is_some_and(|p| p.diagnostic.code == "TYP-47") {
                    self.back(mark);
                    continue;
                }
                let e = self.as_args(e, want, v);
                // An iterator over static data gives what is `static`, also as an argument.
                let e = if !known && matches!(&*self.kind(patterns[i]), TyKind::Param(..)) && !self.is_error(&e) && !self.is_copy(e.ty) && !self.is_place(&e) && matches!(&*self.kind(self.plain(e.ty)), TyKind::Adt(..)) { self.forever(e) } else { e };
                if !known && !self.is_error(&e) {
                    self.learn(inf, patterns[i], e.ty);
                    self.learn_from_bounds(inf);
                }
                out[i] = Some(e);
            }
        }
        out.into_iter().map(|e| e.expect("every argument was read")).collect()
    }

    /// What a closure in this place will be called with, as far as the callee's bounds and other arguments say.
    fn gets(&self, inf: &Infer, pattern: Ty, v: &Node) -> Option<Vec<Ty>> {
        let closure = v.kind == K::Closure || v.kind == K::Unary && v.node(f::UNARY_OPERAND).is_some_and(|x| x.kind == K::Closure);
        let me = match &*self.kind(pattern) {
            TyKind::RefMut(x) | TyKind::Ref(x) => *x,
            _ => pattern,
        };
        self.cx.preds(inf.of).iter().filter(|_| closure).find_map(|p| match p {
            Pred::Call(t, _, sig) if *t == me => Some(sig.params.iter().map(|t| self.partly(inf, *t)).collect()),
            _ => None,
        })
    }

    /// Gives the arguments the types that the callee takes.
    fn settle_args(&mut self, args: Vec<Expr>, types: &[Ty], values: &[&'a Node]) -> Vec<Expr> {
        args.into_iter().zip(types).zip(values).map(|((e, t), v)| self.pass(e, *t, v)).collect()
    }

    /// What a variadic function of C gets behind its parameters. C makes small numbers larger there without a word,
    /// and here the program says so (FFI-7).
    fn further(&mut self, args: &'a [Node]) -> Vec<Expr> {
        let mut out = Vec::new();
        for a in args {
            if let Some(name) = a.text(f::ARG_NAME) {
                self.report("SYN-34", a, format!("the function has no name for this argument, so `{name}:` says nothing"), Some("write the value alone".into()));
            }
            let Some(v) = a.node(f::ARG_VALUE) else { continue };
            // A literal is an `int`, or a `long` if it is too large for one.
            let int = |bits| Some(self.cx.types.int(Int::I(bits)));
            let (int, long) = (int(32), int(64));
            let mark = self.mark();
            let soft = self.soft(v);
            let mut e = self.expr(v, int.filter(|_| soft));
            if soft && self.troubled(&mark) {
                self.back(mark);
                e = self.expr(v, long);
            }
            let t = self.plain(e.ty);
            let larger = match &*self.kind(t) {
                TyKind::Bool => Some("i32"),
                TyKind::Int(i) if i.bits() < 32 => Some("i32"),
                TyKind::Float(32) => Some("f64"),
                _ => None,
            };
            if let Some(to) = larger {
                let fix = self.larger(v, to);
                self.report_fixed("FFI-7", v, format!("C makes this `{}` an `{to}` here, and the program says so", self.show(t)), None, fix.into_iter().collect());
            } else if !self.is_error(&e) && !self.cx.foreign_safe(t) {
                self.report("FFI-2", v, format!("C has no type like `{}`", self.show(e.ty)), self.cx.foreign_hint(t));
            }
            out.push(e);
        }
        out
    }

    /// An argument for a parameter. An exclusive borrow is lent, not given away (MEM-15).
    fn pass(&mut self, e: Expr, t: Ty, n: &Node) -> Expr {
        let lends = matches!(&*self.kind(t), TyKind::RefMut(_) | TyKind::SpanMut(_)) && self.is_place(&e);
        let own = self.plain(e.ty);
        // One that would last for ever is lent for the call too.
        let e = if lends && matches!(&*self.kind(own), TyKind::RefMut(_) | TyKind::SpanMut(_)) { self.lend(e, own, n) } else { e };
        self.coerce(e, t, n)
    }
    /// A value for a variable or a field. If an exclusive borrow is written as the type, the value is lent as well.
    pub fn lent_to(&mut self, e: Expr, written: Option<Ty>, n: &Node) -> Expr {
        let e = match *e.kind {
            ExprKind::Coerce(Coercion::Same, x) if written.is_some() && self.plain(x.ty) == e.ty => Expr { ty: e.ty, ..x },
            kind => Expr { kind: Box::new(kind), ..e },
        };
        let lends = written.is_some() && matches!(&*self.kind(e.ty), TyKind::RefMut(_) | TyKind::SpanMut(_)) && self.is_place(&e);
        let t = e.ty;
        if lends { self.lend(e, t, n) } else { e }
    }
    fn lend(&mut self, e: Expr, t: Ty, n: &Node) -> Expr {
        if self.is_error(&e) {
            return e;
        }
        // Whoever gets it can change what it leads to, so it must not come from behind a shared borrow (MEM-10).
        let e = self.reached(e, n);
        let (span, never) = (e.span, e.never);
        Expr { kind: Box::new(ExprKind::Coerce(Coercion::Reborrow, e)), ty: t, span, never }
    }

    /// A call of a function that is known, with its receiver if it is called as a method.
    #[allow(clippy::too_many_arguments)]
    fn call_fn(
        &mut self,
        n: &'a Node,
        d: DefId,
        pre: Vec<Option<Arg>>,
        explicit: Option<&'a [Node]>,
        receiver: Option<Expr>,
        args: &'a [Node],
        want: Option<Ty>,
        of_trait: Option<DefId>,
    ) -> Expr {
        let sig = self.cx.sig(d);
        let name = self.cx.def(d).name;
        let mut inf = Infer { of: d, found: pre, lost: false, wanted: None };
        if !self.cx.visible(d, self.module()) {
            self.report("MOD-11", n, format!("`{name}` is private to its module"), None);
        }
        self.not_for_programs(d, n);
        if let Some(nodes) = explicit
            && !self.written_args(&mut inf, nodes, n)
        {
            return self.error(n);
        }
        let skip = receiver.is_some() as usize;
        let (args, further) = args.split_at(if sig.variadic { sig.names.len().min(args.len()) } else { args.len() });
        let what = format!("`{name}`{}", if sig.variadic { ", without those behind them," } else { "" });
        let Some(values) = self.arguments(n, args, &sig.names[skip..], &what) else { return self.error(n) };
        self.advise(&mut inf, sig.ty.ret, want);
        if let Some(r) = &receiver {
            self.learn(&mut inf, sig.ty.params[0], r.ty);
        }
        let read = self.infer_args(&mut inf, &sig.ty.params[skip..], &values);
        self.learn_from_bounds(&mut inf);
        self.learn_from_impls(&mut inf);
        let bad = read.iter().any(|e| self.is_error(e));
        if bad && inf.found.iter().any(Option::is_none) {
            return self.error(n);
        }
        let Some(full) = self.finish(inf, n) else { return self.error(n) };
        if full.iter().any(|a| matches!(a, Arg::Effects(e) if e.known & SUSPEND != 0)) {
            let hint = if self.cx.path(d).starts_with("std.thread.") {
                "a thread does not pause; what does belongs into a task: `spawn` of a `std.task.Scope`"
            } else {
                "a function that waits for what it is given says so in the bound, as in `F: FnOnce() effects [suspend, E]`"
            };
            self.report("EFF-8", n, format!("`{name}` does not wait for the function that it is given, so that function cannot have the effect `suspend`"), Some(hint.into()));
            return self.error(n);
        }
        let ty = self.norm_fn(&self.cx.types.subst_fn(&sig.ty, &full));
        let mut out: Vec<Expr> = receiver.into_iter().collect();
        let before = self.cx.problems.borrow().len();
        out.extend(self.settle_args(read, &ty.params[skip..], &values));
        if self.cx.path(d) == "std.thread.spawn" {
            let mut all = self.cx.problems.borrow_mut();
            for p in all.iter_mut().skip(before).filter(|p| p.diagnostic.message.starts_with("a callable that borrows nothing")) {
                p.diagnostic.hint = Some("this thread may run for longer than what is borrowed lives; a thread of a `thread.Scope` ends before that, and may borrow: `s.spawn(..)`".into());
            }
        }
        out.extend(self.further(further));
        self.atomics(n, d, &full, &out, &values, skip);
        let (callee, effects) = match of_trait {
            Some(def) => {
                let count = self.cx.generics(def).params.len();
                self.implementation(TraitRef { def, args: full[..count].to_vec() }, d, full[count..].to_vec())
            }
            None => (Callee::Fn(d, full), ty.effects.clone()),
        };
        if let Some(lacks) = self.lacking(d).filter(|_| self.here().unsafe_depth == 0 && !sig.is_unsafe) {
            let first = lacks.split('`').nth(1).unwrap_or_default();
            let hint = format!("ask with `core.arch.has_feature(\"{first}\")` first, and say so: `unsafe(\"the processor has it\") {{ .. }}`");
            self.report("UNS-7", n, format!("`{name}` needs a processor with {lacks}, and this function runs on others too, so the call is allowed only in an `unsafe` block"), Some(hint));
        }
        if self.cx.is_intrinsic(d) && name == "embed" {
            return self.embedded(&values, n);
        }
        if self.cx.is_intrinsic(d) && matches!(name, "has_feature" | "feature_number") {
            self.feature(&values, name == "feature_number");
        }
        self.finish_call(n, name, callee, out, &ty, effects, sig.is_unsafe, self.cx.is_foreign(d))
    }

    /// `core.build.embed("path")`: the content of a file that the manifest lists (CMP-5).
    fn embedded(&mut self, values: &[&'a Node], n: &'a Node) -> Expr {
        let path = values.first().filter(|v| v.kind == K::LitStr).and_then(|v| crate::expr::unescape(v.text(f::LIT_STR_VALUE)?, '"'));
        let Some(path) = path else {
            self.report("CMP-5", n, "the path of an embedded file is written in the call, as in `embed(\"data/table.bin\")`", None);
            return self.error(n);
        };
        let own = self.cx.package_of(self.module());
        let Some(package) = self.cx.build.packages.get(own) else {
            self.report("CMP-5", n, format!("only a package with a manifest can embed files, and `{own}` has none"), Some("`opc new` makes one".into()));
            return self.error(n);
        };
        let Some(file) = package.inputs.get(&path) else {
            let listed: Vec<String> = package.inputs.keys().take(8).map(|k| format!("`{k}`")).collect();
            let listed = if listed.is_empty() { "nothing".to_string() } else { listed.join(", ") };
            self.report("CMP-5", n, format!("the manifest of `{own}` does not list `{path}` among its inputs"), Some(format!("it lists {listed}; add the file to `inputs`")));
            return self.error(n);
        };
        let span = self.cx.types.mk(TyKind::Span(self.cx.types.int(Int::U(8))));
        self.mk(ExprKind::Bytes(file.bytes.to_vec().into()), self.cx.types.mk(TyKind::Static(span)), n)
    }

    /// What the operations of `Atomic` and the fences ask of their arguments: some are only for
    /// integers (CON-15), and an order is a constant that the operation allows (CON-16, CON-17).
    fn atomics(&mut self, n: &Node, d: DefId, generic: &[Arg], args: &[Expr], values: &[&'a Node], skip: usize) {
        if self.cx.modules[self.module()].library {
            return;
        }
        let holder = self.cx.def(d).parent.filter(|p| self.cx.def(*p).kind == DefKind::Impl).and_then(|p| match &*self.kind(self.cx.header(p).self_ty) {
            TyKind::Adt(x, _) => Some(*x),
            _ => None,
        });
        let name = self.cx.def(d).name;
        let fence = holder.is_none() && self.cx.modules[self.cx.def(d).module].path == "core.atomic";
        if !fence && !holder.is_some_and(|x| self.cx.is_lang(x, "Atomic")) {
            return;
        }
        if let (false, Some(t)) = (fence, generic.first().and_then(Arg::ty)) {
            let (integer, truth) = match &*self.kind(self.plain(t)) {
                TyKind::Int(_) | TyKind::Error => (true, true),
                TyKind::Bool => (false, true),
                _ => (false, false),
            };
            let fits = match name {
                "fetch_add_wrapping" | "fetch_sub_wrapping" | "fetch_min" | "fetch_max" => integer,
                "fetch_and" | "fetch_or" | "fetch_xor" => truth,
                _ => true,
            };
            if !fits {
                let hint = if matches!(&*self.kind(self.plain(t)), TyKind::Bool) { "use `fetch_and`, `fetch_or`, `fetch_xor` or `swap`" } else { "use `swap` or `compare_exchange`" };
                self.report("CON-15", n, format!("an `Atomic[{}]` has no `{name}`", self.show(t)), Some(hint.into()));
            }
        }
        let mut orders = 0;
        for (e, at) in args[skip..].iter().zip(values) {
            if !matches!(&*self.kind(self.plain(e.ty)), TyKind::Adt(x, _) if self.cx.is_lang(*x, "AtomicOrdering")) {
                continue;
            }
            orders += 1;
            // relaxed, acquire, release, acq_rel, seq_cst
            let (code, what, allowed, shown): (_, _, &[u32], _) = match name {
                "load" => ("CON-16", "a `load`", &[0, 1, 4], "`relaxed`, `acquire` or `seq_cst`"),
                "store" => ("CON-16", "a `store`", &[0, 2, 4], "`relaxed`, `release` or `seq_cst`"),
                "compare_exchange" | "compare_exchange_weak" if orders == 2 => ("CON-16", "a failed exchange, which only loads,", &[0, 1, 4], "`relaxed`, `acquire` or `seq_cst`"),
                _ if fence => ("CON-17", "a fence", &[1, 2, 3, 4], "`acquire`, `release`, `acq_rel` or `seq_cst`"),
                _ => ("CON-16", "", &[0, 1, 2, 3, 4], ""),
            };
            match &*e.kind {
                ExprKind::New(_, v, ..) if allowed.contains(v) => {}
                ExprKind::New(..) => self.report(code, at, format!("{what} cannot have this order: it is {shown}"), None),
                ExprKind::Const(..) => {}
                _ => self.report("CON-16", at, "the order of an atomic operation is a constant, such as `Ordering.relaxed`", None),
            }
        }
    }

    /// What a function needs of the processor that this one does not have for sure (UNS-7).
    fn lacking(&self, d: DefId) -> Option<String> {
        let (mut known, needed) = (self.cx.build.features.clone(), self.cx.features(d));
        if known.include(&needed) {
            return None;
        }
        known.extend(&self.cx.features(self.owner));
        let lacks: Vec<String> = needed.iter().filter(|x| !known.has(x)).map(|x| format!("`{x}`")).collect();
        // What another one implies says nothing new.
        let implied = |x: &String| needed.iter().any(|y| opoka_target::Feature::named(self.cx.build.target.arch, y).is_some_and(|f| f.implies.contains(&x.trim_matches('`'))));
        let own: Vec<String> = lacks.iter().filter(|x| !implied(x)).cloned().collect();
        (!lacks.is_empty()).then(|| own.join(" and "))
    }

    /// The name of a feature that a program asks for. It is there when the program is made, and some processor
    /// has it: `here` asks for one of the kind that this program is for.
    fn feature(&self, values: &[&Node], here: bool) {
        let Some(v) = values.first() else { return };
        let name = if v.kind == K::LitStr { v.text(f::LIT_STR_VALUE).and_then(|t| crate::expr::unescape(t, '"')) } else { None };
        let Some(name) = name else {
            self.report("ATT-10", v, "the compiler has to know the feature, so its name is written here as a text", None);
            return;
        };
        let arch = self.cx.build.target.arch;
        if !opoka_target::FEATURES.iter().any(|x| x.name == name && (!here || x.arch == arch)) {
            let known: Vec<&str> = opoka_target::FEATURES.iter().filter(|x| x.arch == arch).map(|x| x.name).collect();
            self.report("ATT-10", v, format!("no processor has a feature `{name}` that this compiler knows; {arch} can have {}", known.join(", ")), None);
        }
    }

    /// What a program cannot call. A handler of interrupts ends with an instruction for the processor, and a destructor runs once.
    fn not_for_programs(&self, d: DefId, n: &Node) {
        if !self.naming && self.cx.attribute(d, "interrupt").is_some() {
            let hint = "in assembly, `in(sym) NAME` is its address, which goes in the processor's table";
            self.report("ATT-7", n, format!("only the processor calls `{}`", self.cx.def(d).name), Some(hint.into()));
        }
        // A value that has been destroyed by hand would be destroyed again where its scope ends.
        let of = self.cx.def(d).parent.and_then(|p| match self.cx.def(p).kind {
            DefKind::Trait => Some(p),
            DefKind::Impl => self.cx.header(p).trait_ref.as_ref().map(|r| r.def),
            _ => None,
        });
        if of.is_some() && of == self.cx.lang("Drop") {
            let hint = "a value ends where its scope does; to end it before that, put it in a block of its own, or write `let _ = x;`";
            self.report("MEM-7", n, "nobody calls a destructor: the compiler does, once for each value", Some(hint.into()));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_call(&mut self, n: &'a Node, name: &str, callee: Callee, args: Vec<Expr>, ty: &FnTy, effects: Effects, is_unsafe: bool, foreign: bool) -> Expr {
        if is_unsafe && self.here().unsafe_depth == 0 {
            let inside = self.cx.def(self.owner).node.kind == K::Fn && self.cx.def(self.owner).node.flag(f::FN_UNSAFE);
            let (code, what) = match () {
                _ if foreign => ("FFI-4", "a foreign function, and calling one"),
                _ if inside => ("UNS-4", "an unsafe function. The body of an unsafe function is not an unsafe block, so the call"),
                _ => ("UNS-3", "an unsafe function, and calling one"),
            };
            self.report(code, n, format!("`{name}` is {what} is allowed only in an `unsafe` block"), Some("write `unsafe(\"why this is sound\") { .. }` around it".into()));
        }
        if self.here().clause.is_some() && ty.params.iter().any(|t| matches!(&*self.kind(*t), TyKind::RefMut(_))) {
            self.report("CTR-2", n, format!("`{name}` can change what it is given, and a contract must not change anything"), None);
        }
        self.effect(&effects, n, &format!("this call of `{name}`"));
        self.suspending(&effects, n, name);
        if effects.known & SUSPEND != 0
            && let Callee::Value(_, f, _) = &callee
            && matches!(&*self.kind(self.plain(f.ty)), TyKind::Fn(_) | TyKind::Callable(_)) {
                let hint = "take the function as a parameter of its own type, as in `F: Fn() effects [suspend]`";
                self.report("CON-25", n, format!("nothing says how much memory `{name}` needs when it pauses, because it is only known when the program runs"), Some(hint.into()));
            }
        if let Some(e) = ty.fails {
            self.failing(n, e);
        }
        if matches!(&*self.kind(ty.ret), TyKind::Dyn(_)) {
            self.cx.no_size(self.module(), n, ty.ret, &format!("`{name}` would return"));
            return self.mk(ExprKind::Error, self.cx.types.error(), n);
        }
        self.mk(ExprKind::Call(callee, args, ty.fails), ty.ret, n)
    }

    /// The view `list.span()` or `list.span_mut()` of what a borrow leads to.
    pub(crate) fn viewed(&mut self, e: Expr, name: &str, ty: Ty, n: &Node) -> Expr {
        let steps = self.derefs(e.ty);
        let t = steps[1].0;
        let place = self.apply(e, &steps[..2], n);
        let list = self.borrow(name == "span_mut", place, n);
        let callee = match self.find_method(t, name) {
            Some(Found::Inherent(m, args)) => Callee::Fn(m, args),
            Some(Found::Builtin(b)) => Callee::Op(b.op, vec![t]),
            _ => return self.error(n),
        };
        self.mk(ExprKind::Call(callee, vec![list], None), ty, n)
    }

    /// `x.m(args)`, or a call of the field `m`.
    fn method(&mut self, n: &'a Node, path: &'a Node, explicit: Option<&'a [Node]>, args: &'a [Node], want: Option<Ty>) -> Expr {
        let base = path.node(f::DOT_BASE).expect("a dot has a base");
        let name = path.text(f::DOT_MEMBER).unwrap_or("");
        // The elements of `[1, 2, 3].span()` take the type that the view is expected to have.
        let hint = want.filter(|_| matches!(name, "span" | "span_mut") && self.soft(base)).and_then(|t| match &*self.kind(self.plain(t)) {
            TyKind::Span(e) | TyKind::SpanMut(e) => Some(self.cx.types.mk(TyKind::Array(*e, Const::Error))),
            _ => None,
        });
        let e = self.expr(base, hint);
        let e = if self.is_place(&e) && !self.is_copy(e.ty) { e } else { self.forever(e) };
        if self.is_error(&e) {
            for a in args {
                a.node(f::ARG_VALUE).map(|v| self.expr(v, None));
            }
            return self.error(n);
        }
        let steps = self.derefs(e.ty);
        // A borrow has methods of its own, such as `clone`, but a method of what it leads to is meant
        // if there is one. One that is private to another module is only meant if there is nothing else.
        let mut hidden: Option<(usize, Found)> = None;
        for through in [false, true] {
            for (k, (t, _)) in steps.iter().enumerate() {
                let borrow = matches!(&*self.kind(*t), TyKind::Ref(_) | TyKind::RefMut(_));
                if borrow && !through && k + 1 < steps.len() {
                    continue;
                }
                let Some(mut found) = self.find_method(*t, name) else { continue };
                // An associated function without a receiver is no method, so it hides none.
                if matches!(&found, Found::Inherent(m, _) if self.cx.def(*m).kind == DefKind::Fn && self.cx.sig(*m).receiver.is_none())
                    && let Some((r, m)) = self.trait_members(*t, name).into_iter().next() {
                        found = Found::Trait(r, m);
                    }
                if matches!(&found, Found::Inherent(m, _) if !self.cx.visible(*m, self.module())) {
                    if hidden.is_none() {
                        hidden = Some((k, found));
                    }
                    continue;
                }
                return self.call_on_view(n, name, e, &steps[..=k], found, explicit, args, want);
            }
        }
        if let Some((k, found)) = hidden {
            return self.call_on_view(n, name, e, &steps[..=k], found, explicit, args, want);
        }
        // Two iterators in one, of which only one gives something `static`, give together what borrows.
        let (own, looser) = (self.plain(e.ty), self.cx.looser(e.ty));
        if own != looser
            && says_more(self.cx, own, looser)
            && let Some(found) = self.find_method(looser, name) {
                let e = self.mk(ExprKind::Coerce(Coercion::Same, e), looser, base);
                return self.call_method(n, name, e, &[(looser, Step::Start)], found, explicit, args, want);
            }
        let field = steps.iter().any(|(t, _)| match &*self.kind(*t) {
            TyKind::Adt(d, _) if self.cx.def(*d).kind != DefKind::Enum => self.cx.variants(*d)[0].fields.iter().any(|x| x.name == name),
            TyKind::Tuple(e) => name.parse::<usize>().is_ok_and(|i| i < e.len()),
            _ => false,
        });
        if field {
            let callee = self.field(e, path, false);
            return self.call_value(n, callee, args);
        }
        // What only needs the elements of a list, or the text of a string, is a method of the view of it.
        for (k, (t, _)) in steps.iter().enumerate() {
            let views: &[&str] = match &*self.kind(*t) {
                TyKind::Array(..) => &["span", "span_mut"],
                TyKind::SpanMut(_) => &["as_span"],
                TyKind::Adt(d, _) if self.cx.is_lang(*d, "Vec") => &["span", "span_mut"],
                TyKind::Adt(d, _) if self.cx.is_lang(*d, "String") => &["as_str"],
                _ => continue,
            };
            for way in views {
                let view = match (&*self.kind(*t), *way) {
                    (TyKind::Array(x, _) | TyKind::SpanMut(x), "span" | "as_span") => TyKind::Span(*x),
                    (TyKind::Array(x, _), _) => TyKind::SpanMut(*x),
                    (TyKind::Adt(_, a), "span") => TyKind::Span(a[0].ty().expect("a list has elements")),
                    (TyKind::Adt(_, a), "span_mut") => TyKind::SpanMut(a[0].ty().expect("a list has elements")),
                    _ => TyKind::Str,
                };
                let view = self.cx.types.mk(view);
                let (Some(first), Some(then)) = (self.find_method(*t, way), self.find_method(view, name)) else { continue };
                let viewed = self.call_method(base, way, e, &steps[..=k], first, None, &[], None);
                let viewed = self.forever(viewed);
                let start = [(self.plain(viewed.ty), Step::Start)];
                return self.call_on_view(n, name, viewed, &start, then, explicit, args, want);
            }
        }
        if let Some((t, _)) = steps.iter().find(|(t, _)| !self.cx.trait_members_named(name).is_empty() && !self.cx.types.has_error(*t)) {
            for (def, _) in self.cx.trait_members_named(name) {
                let r = TraitRef { def, args: vec![Arg::Ty(*t)] };
                if self.cx.generics(def).params.len() == 1 && !self.cx.in_scope(def, self.module()) && self.cx.prove(&r, &self.env).is_some() {
                    let path = self.cx.path(def);
                    self.report_fixed("MOD-10", n, format!("`{name}` is a method of the trait `{path}`, which is not in scope"), Some(format!("import it: `use {path};`")), self.importing(&path));
                    return self.error(n);
                }
            }
        }
        if !self.other_method(&e, name, path, n, args) {
            self.no_member(e.ty, name, path, "method");
        }
        for a in args {
            a.node(f::ARG_VALUE).map(|v| self.expr(v, None));
        }
        self.error(n)
    }

    /// A call of a method. A view of `static` things is also one of things that may end, so `WORDS.contains(&word)`
    /// asks a `static Span[static str]` for any text (TYP-29).
    #[allow(clippy::too_many_arguments)]
    fn call_on_view(
        &mut self,
        n: &'a Node,
        name: &str,
        e: Expr,
        steps: &[(Ty, Step)],
        found: Found,
        explicit: Option<&'a [Node]>,
        args: &'a [Node],
        want: Option<Ty>,
    ) -> Expr {
        let t = self.plain(steps[steps.len() - 1].0);
        let looser = self.cx.looser(t);
        if args.is_empty() || looser == t || !matches!(&*self.kind(t), TyKind::Span(_)) {
            return self.call_method(n, name, e, steps, found, explicit, args, want);
        }
        let mark = self.mark();
        let first = self.call_method(n, name, e.clone(), steps, found, explicit, args, want);
        if !self.troubled(&mark) || !self.cx.problems.borrow()[mark.problems..].iter().any(|p| p.diagnostic.code == "TYP-3") {
            return first;
        }
        if let Some(then) = self.find_method(looser, name) {
            self.back(mark);
            let mark = self.mark();
            let place = self.apply(e.clone(), steps, n);
            let view = self.mk(ExprKind::Coerce(Coercion::Same, place), looser, n);
            let second = self.call_method(n, name, view, &[(looser, Step::Start)], then, explicit, args, want);
            if !self.troubled(&mark) {
                return second;
            }
            self.back(mark);
            let found = self.find_method(t, name).expect("it was found before");
            return self.call_method(n, name, e, steps, found, explicit, args, want);
        }
        first
    }

    #[allow(clippy::too_many_arguments)]
    fn call_method(
        &mut self,
        n: &'a Node,
        name: &str,
        e: Expr,
        steps: &[(Ty, Step)],
        found: Found,
        explicit: Option<&'a [Node]>,
        args: &'a [Node],
        want: Option<Ty>,
    ) -> Expr {
        let t = steps[steps.len() - 1].0;
        let (m, mut pre, of_trait) = match found {
            Found::Ambiguous(a, b) => {
                let (a, b) = (self.cx.def(a).name, self.cx.def(b).name);
                self.report("TYP-48", n, format!("both `{a}` and `{b}` have a method `{name}`"), Some(format!("write `{a}.{name}(x, ..)` to choose one")));
                return self.error(n);
            }
            Found::Builtin(b) => {
                let names: Vec<String> = b.params.iter().map(|_| "other".into()).collect();
                let Some(values) = self.arguments(n, args, &names, &format!("`{name}`")) else { return self.error(n) };
                let place = self.apply(e, steps, n);
                let receiver = match b.op {
                    Op::ArraySpan => self.borrow(false, place, n),
                    Op::ArraySpanMut => self.borrow(true, place, n),
                    Op::ArrayLen => self.borrow(false, place, n),
                    _ => place,
                };
                let mut out = vec![receiver];
                for (v, t) in values.iter().zip(&b.params) {
                    out.push(self.check(v, *t));
                }
                if b.traps {
                    self.traps(n, &format!("`{name}`"));
                }
                return self.mk(ExprKind::Call(Callee::Op(b.op, vec![t]), out, None), b.ret, n);
            }
            Found::Inherent(m, args) => (m, args.into_iter().map(Some).collect::<Vec<_>>(), None),
            Found::Trait(mut r, m) => {
                // What a type gives through a trait is `static` where the value is (TYP-29). A bound of a parameter is said of
                // the parameter itself.
                if steps.len() == 1 && matches!(&*self.kind(e.ty), TyKind::Static(x) if !matches!(&*self.kind(*x), TyKind::Param(..) | TyKind::Proj(..))) {
                    r.args[0] = Arg::Ty(e.ty);
                }
                (m, self.said(&r), Some(r.def))
            }
        };
        // The impl is for a type that does not exist, which has been said. It fits every type, so this call may be right.
        if self.cx.def(m).parent.is_some_and(|p| self.cx.def(p).kind == DefKind::Impl && self.cx.types.has_error(self.cx.header(p).self_ty)) {
            for a in args {
                a.node(f::ARG_VALUE).map(|v| self.expr(v, None));
            }
            return self.error(n);
        }
        if self.cx.def(m).kind != DefKind::Fn {
            self.report("TYP-48", n, format!("`{name}` is a constant, not a method"), None);
            return self.error(n);
        }
        let sig = self.cx.sig(m);
        let Some(how) = sig.receiver else {
            let hint = format!("call it as `{}.{name}(..)`", self.show(t));
            self.report("TYP-48", n, format!("`{name}` is an associated function: it has no receiver"), Some(hint));
            return self.error(n);
        };
        pre.resize(self.cx.generics(m).params.len(), None);
        let place = self.apply(e, steps, n);
        let receiver = match how {
            Receiver::Value => {
                let t = self.plain(place.ty);
                let lends = matches!(&*self.kind(t), TyKind::RefMut(_) | TyKind::SpanMut(_)) && self.is_place(&place);
                if lends { self.lend(place, t, n) } else { place }
            }
            Receiver::Ref => self.look_at(place, n),
            Receiver::RefMut => {
                // The library's methods of a `SpanMut` change what it shows, and not the view, which needs no `var` for that.
                let shows = matches!(&*self.kind(self.plain(place.ty)), TyKind::SpanMut(_)) && self.cx.path(m).starts_with("core.span.");
                let e = if shows {
                    let place = self.reached(place, n);
                    let ty = self.cx.types.mk(TyKind::RefMut(place.ty));
                    self.mk(ExprKind::Ref(true, place), ty, n)
                } else {
                    self.borrow(true, place, n)
                };
                match *e.kind {
                    ExprKind::Ref(true, x) => Expr { kind: Box::new(ExprKind::Receiver(x)), ..e },
                    kind => Expr { kind: Box::new(kind), ..e },
                }
            }
        };
        self.call_fn(n, m, pre, explicit, Some(receiver), args, want, of_trait)
    }

    /// A call of a value: a function pointer, a closure, or a parameter with an `Fn` bound.
    fn call_value(&mut self, n: &'a Node, e: Expr, args: &'a [Node]) -> Expr {
        if self.is_error(&e) {
            for a in args {
                a.node(f::ARG_VALUE).map(|v| self.expr(v, None));
            }
            return self.error(n);
        }
        let steps = self.derefs(e.ty);
        for (k, (t, _)) in steps.iter().enumerate() {
            let Some((kind, sig)) = self.callable(*t) else { continue };
            let sig = self.norm_fn(&sig);
            let names: Vec<String> = sig.params.iter().map(|t| self.show(*t)).collect();
            if args.iter().any(|a| a.text(f::ARG_NAME).is_some()) {
                self.report("SYN-34", n, "the parameters of a function value have no names", None);
                return self.error(n);
            }
            let Some(values) = self.arguments(n, args, &names, "this function value") else { return self.error(n) };
            let place = self.apply(e, &steps[..=k], n);
            let by_value = matches!(&*self.kind(*t), TyKind::Fn(_) | TyKind::Callable(_));
            let callee = match kind {
                _ if by_value => place,
                CallKind::Fn => self.borrow(false, place, n),
                CallKind::FnMut => self.borrow(true, place, n),
                CallKind::FnOnce => place,
            };
            let mut out = Vec::new();
            for (v, t) in values.iter().zip(&sig.params) {
                let e = self.expr(v, Some(*t));
                out.push(self.pass(e, *t, v));
            }
            let c = sig.c;
            let name = short(n.node(f::CALL_CALLEE).expect("a call has a callee"));
            return self.finish_call(n, &name, Callee::Value(kind, callee, Box::new(sig.clone())), out, &sig, sig.effects.clone(), c, c);
        }
        self.report("TYP-40", n, format!("a `{}` cannot be called", self.show(e.ty)), None);
        self.error(n)
    }

    /// `S(field: value, ..)` or `E.variant(..)` (SYN-35).
    fn construct(&mut self, n: &'a Node, d: DefId, variant: u32, targs: Option<Vec<Arg>>, args: &'a [Node], want: Option<Ty>) -> Expr {
        let variants = self.cx.variants(d);
        let v = &variants[variant as usize];
        let is_union = self.cx.def(d).kind == DefKind::Union;
        let home = self.cx.def(d).module;
        // The reserved bits of a bit layout have no name (MEM-36).
        let slots: Vec<u32> = (0..v.fields.len() as u32).filter(|i| v.fields[*i as usize].name != "_").collect();
        if let Some(x) = v.fields.iter().find(|x| !self.cx.sees_field(x, home, self.module()) && x.name != "_") {
            let hint = "its module decides how values are made; use one of its functions";
            self.report("MOD-12", n, format!("`{}` has the private field `{}`, so only its own module can construct it", v.name, x.name), Some(hint.into()));
            return self.error(n);
        }
        let mut used = slots.clone();
        if is_union {
            let given = args.first().and_then(|a| a.text(f::ARG_NAME));
            used = v.fields.iter().position(|x| Some(x.name.as_str()) == given).map(|i| i as u32).into_iter().collect();
            if args.len() != 1 || used.is_empty() {
                self.report("TYP-17", n, "a union value names exactly one field", None);
                return self.error(n);
            }
        }
        let named = args.iter().any(|a| a.text(f::ARG_NAME).is_some());
        let form = || {
            let list: Vec<String> = slots.iter().map(|i| if v.positional { "..".into() } else { format!("{}: ..", v.fields[*i as usize].name) }).collect();
            format!("write `{}({})`", short(n.node(f::CALL_CALLEE).unwrap_or(n)), list.join(", "))
        };
        if !args.is_empty() && named == v.positional || !v.positional && args.iter().any(|a| a.text(f::ARG_NAME).is_none()) {
            let message = if v.positional { "this payload has no names" } else { "every field is named" };
            // Without any name, the values can only be meant in the order of the fields.
            let fix = (!v.positional && !named && args.len() == used.len()).then(|| Fix {
                title: "name the fields in the order in which they are declared".into(),
                grade: Grade::Auto,
                replace: args.iter().zip(&used).map(|(a, i)| Replacement { start: a.span.start as usize, end: a.span.start as usize, text: format!("{}: ", v.fields[*i as usize].name) }).collect(),
            });
            self.report_fixed("SYN-35", n, message.into(), Some(form()), fix.into_iter().collect());
            return self.error(n);
        }
        let fields: Vec<&str> = used.iter().map(|i| v.fields[*i as usize].name.as_str()).collect();
        let sorted = self.in_order(args, &fields);
        let wrong = args.len() != used.len() || args.iter().zip(&fields).any(|(a, name)| a.text(f::ARG_NAME).is_some_and(|x| x != *name));
        if let Some((_, fix)) = &sorted {
            self.report_fixed("SYN-34", n, "the fields are named in the order in which they are declared".into(), Some(form()), vec![fix.clone()]);
        } else if wrong {
            let given: Vec<&str> = args.iter().filter_map(|a| a.text(f::ARG_NAME)).collect();
            let missing: Vec<&str> = used.iter().map(|i| v.fields[*i as usize].name.as_str()).filter(|x| !given.contains(x)).collect();
            let unknown = given.iter().find(|x| !v.fields.iter().any(|y| y.name == **x));
            let message = match (unknown, missing.is_empty() || v.positional) {
                (Some(x), _) => format!("`{}` has no field `{x}`", v.name),
                (None, true) if v.positional => format!("`{}` holds {} value{}, and this gives {}", v.name, used.len(), plural(used.len()), args.len()),
                (None, true) => "a value names every field once".into(),
                (None, false) => format!("{} missing: a value names every field", list(&missing)),
            };
            self.report("SYN-35", n, message, Some(form()));
            for a in args {
                a.node(f::ARG_VALUE).map(|v| self.expr(v, None));
            }
            return self.error(n);
        }
        let identity = self.cx.generics(d).identity(&self.cx.types);
        let pattern = self.cx.adt(d, identity.clone());
        let mut inf = Infer { of: d, found: targs.map_or(vec![None; identity.len()], |a| a.into_iter().map(Some).collect()), lost: false, wanted: None };
        self.advise(&mut inf, pattern, want);
        let patterns: Vec<Ty> = used.iter().map(|i| v.fields[*i as usize].ty).collect();
        let given: Vec<&'a Node> = sorted.map_or_else(|| args.iter().collect(), |s| s.0);
        let values: Vec<&'a Node> = given.iter().filter_map(|a| a.node(f::ARG_VALUE)).collect();
        let read = self.infer_args(&mut inf, &patterns, &values);
        if read.iter().any(|e| self.is_error(e)) && inf.found.iter().any(Option::is_none) {
            return self.error(n);
        }
        let Some(full) = self.finish(inf, n) else { return self.error(n) };
        let types: Vec<Ty> = patterns.iter().map(|t| self.cx.norm(self.cx.types.subst(*t, &full), &self.env)).collect();
        // What borrows only static data makes a value that does the same, where one is expected (TYP-29).
        let fixed = want.is_some_and(|w| match &*self.kind(self.cx.norm(w, &self.env)) {
            TyKind::Static(t) => matches!(&*self.kind(*t), TyKind::Adt(x, _) if *x == d),
            _ => false,
        });
        let g = self.cx.generics(self.owner);
        let mut fields = Vec::new();
        for (((mut e, t), v), written) in read.into_iter().zip(&types).zip(&values).zip(&patterns) {
            if fixed && self.cx.is_ref(*t, &g) {
                e = self.coerce(e, self.cx.types.mk(TyKind::Static(*t)), v);
            }
            let e = self.coerce(e, *t, v);
            // A field of any type `T` takes what it gets.
            let written = (!matches!(&*self.kind(*written), TyKind::Param(..))).then_some(*t);
            fields.push(self.lent_to(e, written, v));
        }
        let mut ty = self.cx.adt(d, full.clone());
        if fixed {
            ty = self.cx.types.mk(TyKind::Static(ty));
        }
        self.mk(ExprKind::New(d, variant, full, used.into_iter().zip(fields).collect()), ty, n)
    }
}

fn list(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    format!("{} {}", quoted.join(" and "), if names.len() == 1 { "is" } else { "are" })
}

fn example(kind: DefKind, name: &str, at: &Node) -> String {
    let name = name.split('[').next().unwrap_or(name);
    let member = at.node(f::CALL_CALLEE).filter(|_| at.kind == K::Call).unwrap_or(at);
    let member = if member.kind == K::Dot { member.text(f::DOT_MEMBER).unwrap_or("") } else { "" };
    match kind {
        DefKind::Fn => format!("{name}[u8](..)"),
        _ if member.is_empty() || member == name => format!("{name}[u8]"),
        _ => format!("{name}[u8].{member}"),
    }
}

impl<'a> Fcx<'_, 'a> {
    /// How a function of a generic type is called with the type's arguments.
    fn owner_example(&self, d: DefId) -> String {
        let def = self.cx.def(d);
        let owner = def.parent.map_or(String::new(), |p| match self.cx.def(p).kind {
            DefKind::Impl => self.show(self.cx.header(p).self_ty),
            _ => self.cx.def(p).name.to_string(),
        });
        format!("{}[u8].{}(..)", owner.split('[').next().unwrap_or(&owner), def.name)
    }
    /// `T.f[A](..)` as `T[A].f(..)`, if the type has no arguments yet.
    fn arguments_of_type(&self, call: &Node) -> Option<Fix> {
        let given = call.node(f::CALL_CALLEE).filter(|c| c.kind == K::Index)?;
        let path = given.node(f::INDEX_BASE).filter(|p| p.kind == K::Dot)?;
        let owner = path.node(f::DOT_BASE).filter(|o| matches!(o.kind, K::Name | K::Dot))?;
        let text = self.cx.modules[self.module()].text;
        let (name, end) = (path.span.end as usize, given.span.end as usize);
        let args = text.get(name..end)?.to_string();
        let at = owner.span.end as usize;
        let title = format!("write `{}{args}{}`", text.get(owner.span.start as usize..at)?, text.get(at..name)?);
        Some(Fix { title, grade: Grade::Auto, replace: vec![Replacement { start: at, end: at, text: args }, Replacement { start: name, end, text: String::new() }] })
    }
}

/// An expression read as a type or a constant argument: `Vec[u8]`, `&T`, `[u8; 4]` (SYN-36).
pub fn as_type(n: &Node) -> Option<Node> {
    let with = |kind: K, fields: Vec<(usize, Value)>| {
        let mut out = Node::new(kind);
        out.span = n.span;
        for (i, v) in fields {
            out.set(i, v);
        }
        out
    };
    let path = |segments: Vec<Node>| with(K::TypePath, vec![(f::TYPE_PATH_SEGMENTS, Value::List(segments))]);
    let segment = |name: &str| with(K::Segment, vec![(f::SEGMENT_NAME, Value::Text(name.into()))]);
    Some(match n.kind {
        K::Name => path(vec![segment(n.text(f::NAME_NAME)?)]),
        K::Dot => {
            let mut base = as_type(n.node(f::DOT_BASE)?).filter(|b| b.kind == K::TypePath)?;
            let mut segments = base.list(f::TYPE_PATH_SEGMENTS).to_vec();
            segments.push(segment(n.text(f::DOT_MEMBER)?));
            base.set(f::TYPE_PATH_SEGMENTS, Value::List(segments));
            base.span = n.span;
            base
        }
        K::Index => {
            let mut base = as_type(n.node(f::INDEX_BASE)?).filter(|b| b.kind == K::TypePath)?;
            let args: Option<Vec<Node>> = n.list(f::INDEX_ARGS).iter().map(|a| a.node(f::ARG_VALUE).and_then(as_type)).collect();
            let mut segments = base.list(f::TYPE_PATH_SEGMENTS).to_vec();
            segments.last_mut()?.set(f::SEGMENT_ARGS, Value::List(args?));
            base.set(f::TYPE_PATH_SEGMENTS, Value::List(segments));
            base.span = n.span;
            base
        }
        K::LitInt => with(K::TypeArgInt, vec![(f::TYPE_ARG_INT_VALUE, Value::Text(n.text(f::LIT_INT_VALUE)?.into()))]),
        K::Unary => {
            let exclusive = match n.word(f::UNARY_OP)? {
                "ref" => false,
                "ref_mut" => true,
                _ => return None,
            };
            let inner = as_type(n.node(f::UNARY_OPERAND)?)?;
            with(K::TypeRef, vec![(f::TYPE_REF_MUT, Value::Flag(exclusive)), (f::TYPE_REF_INNER, Value::Node(Box::new(inner)))])
        }
        K::Tuple => {
            let elems: Option<Vec<Node>> = n.list(f::TUPLE_ELEMS).iter().map(as_type).collect();
            with(K::TypeTuple, vec![(f::TYPE_TUPLE_ELEMS, Value::List(elems?))])
        }
        K::ArrayRepeat => {
            let elem = as_type(n.node(f::ARRAY_REPEAT_VALUE)?)?;
            let len = n.node(f::ARRAY_REPEAT_LEN)?.clone();
            let len = with(K::LenExpr, vec![(f::LEN_EXPR_EXPR, Value::Node(Box::new(len)))]);
            with(K::TypeArray, vec![(f::TYPE_ARRAY_ELEM, Value::Node(Box::new(elem))), (f::TYPE_ARRAY_LEN, Value::Node(Box::new(len)))])
        }
        _ => return None,
    })
}
