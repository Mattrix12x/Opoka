//! Attributes that give a declaration a place or a task in the finished program (ATT-7 to ATT-9 and ATT-13).

use crate::cx::*;
use crate::expr::unescape;
use crate::items::Program;
use crate::ty::*;
use opoka_diag::{Fix, Grade, Replacement};
use opoka_target::{Arch, Features};
use opoka_tree::{field as f, Kind as K, Node};

impl<'a> Program<'a> {
    /// Attributes whose arguments mean something wrong, or that ask for something else than what the
    /// declaration is.
    pub(crate) fn check_attributes(&self, d: DefId) {
        let n = self.cx.def(d).node;
        if n.kind.info().fields.first().is_none_or(|x| x.name != "attrs") {
            return;
        }
        let cx = &self.cx;
        for a in n.list(0) {
            let name = a.text(f::ATTR_NAME).unwrap_or("");
            match name {
                "align" => {
                    let given = a.list(f::ATTR_ARGS).first().and_then(|x| x.text(f::ATTR_INT_VALUE)).and_then(parse_int);
                    if given.is_none_or(|x| !x.0.is_power_of_two() || x.0 > 1 << 28) {
                        self.report(d, "MEM-37", a, "an alignment is a power of two, and at most 2^28", None);
                    }
                }
                "section" => {
                    let name = a.list(f::ATTR_ARGS).first().and_then(|x| x.text(f::ATTR_STR_VALUE)).and_then(|t| unescape(t, '"'));
                    if name.is_none_or(|n| n.is_empty() || n.contains(|c: char| c == '"' || c == '\\' || c.is_control())) {
                        self.report(d, "ATT-9", a, "a section has a name without quotes and backslashes, as in `@section(\".text.start\")`", None);
                    }
                    self.is_one(d, a, "ATT-9");
                }
                "must_not_suspend" if !a.list(f::ATTR_ARGS).is_empty() && self.cx.attribute_text(d, "must_not_suspend").is_none_or(|t| t.trim().is_empty()) => {
                    self.report(d, "ATT-14", a, "`@must_not_suspend` says why, in quotes", Some("for example `@must_not_suspend(\"other tasks would wait for the lock\")`".into()));
                }
                "entry" | "trap_handler" | "global_allocator" => {
                    self.check_role(d, a, name);
                }
                "interrupt" => {
                    self.is_one(d, a, "ATT-7");
                    self.check_interrupt(d, a);
                }
                "naked" => {
                    self.is_one(d, a, "ATT-13");
                }
                "target_feature" => {
                    self.check_features(d, a);
                }
                "export" | "link_name" => {
                    let symbol = a.list(f::ATTR_ARGS).first().and_then(|x| x.text(f::ATTR_STR_VALUE)).and_then(|t| unescape(t, '"'));
                    if symbol.is_none_or(|s| s.is_empty() || s.contains(|c: char| matches!(c, '"' | '\\') || c.is_control() || c.is_whitespace())) {
                        self.report(d, "ATT-6", a, "a symbol has a name without quotes, backslashes and spaces", None);
                    }
                    if name == "export" {
                        self.check_export(d, a);
                    } else if !cx.def(d).parent.is_some_and(|p| cx.def(p).kind == DefKind::Extern) {
                        self.report(d, "ATT-6", a, "`@link_name` says what something from elsewhere is called there, so it belongs into an `extern \"c\"` block", Some("`@export(\"name\")` gives a name to what other languages use".into()));
                    }
                }
                _ => {}
            }
        }
    }

    /// What other languages use. Its types have been checked where they stand (FFI-2).
    fn check_export(&self, d: DefId, a: &Node) {
        let (cx, def) = (&self.cx, self.cx.def(d));
        if !self.is_one(d, a, "ATT-6") || def.kind != DefKind::Fn || cx.sig(d).ty.c {
            return;
        }
        let before = cx.problems.borrow().len();
        self.report(d, "ATT-6", a, "other languages call a function by the rules of C, and this one does not follow them", None);
        let from = def.node.list(0).last().map_or(0, |x| x.span.end as usize);
        let place = cx.modules[def.module].text.get(from..).and_then(|t| t.find("fn ")).map(|i| from + i);
        if let (Some(at), Some(p)) = (place, cx.problems.borrow_mut().get_mut(before)) {
            let replace = vec![Replacement { start: at, end: at, text: "extern \"c\" ".into() }];
            p.diagnostic.fixes.push(Fix { title: "write `extern \"c\" fn`".into(), grade: Grade::Auto, replace });
        }
    }

    /// Features that the processor for a function has. Whoever calls it has to know that, so nothing calls it
    /// that cannot.
    fn check_features(&self, d: DefId, a: &Node) {
        let (cx, target) = (&self.cx, self.cx.build.target);
        let mut all = Features::default();
        for name in feature_names(a) {
            if let Err(why) = all.add(target, &name) {
                let elsewhere = opoka_target::FEATURES.iter().find(|f| f.name == name && f.arch != target.arch);
                let hint = elsewhere.map(|f| format!("write `@cfg(arch(\"{}\"))` before it, and another version for other processors", f.arch));
                self.report(d, "ATT-10", a, why, hint);
                return;
            }
        }
        let def = cx.def(d);
        let of_trait = def.parent.is_some_and(|p| cx.def(p).kind == DefKind::Trait || cx.def(p).kind == DefKind::Impl && cx.header(p).trait_ref.is_some());
        let by_itself = ["test", "bench", "entry", "trap_handler", "interrupt"].into_iter().find(|r| cx.attribute(d, r).is_some());
        let why = match by_itself {
            _ if cx.build.features.include(&all) => return,
            _ if of_trait => "whoever calls a method of a trait does not know which processor it needs; let it call a function that has this attribute".into(),
            Some(role) => format!("nothing asks the processor before it runs a function marked `@{role}`"),
            None if def.name == "main" && def.parent.is_none() => "nothing asks the processor before it runs `main`".into(),
            None => return,
        };
        self.report(d, "ATT-10", a, why, None);
    }

    /// Something that has one address: no function with parameters for types or effects, and no member of a
    /// trait or an implementation, which may have some.
    fn is_one(&self, d: DefId, a: &Node, code: &'static str) -> bool {
        let def = self.cx.def(d);
        let many = def.kind == DefKind::Fn && (!self.cx.generics(d).params.is_empty() || def.parent.is_some());
        if many {
            let name = a.text(f::ATTR_NAME).unwrap_or("");
            self.report(d, code, a, format!("`@{name}` is for a function of a module, without generic parameters"), None);
        }
        !many
    }

    /// The start of a program without an operating system, what it does when it traps, and where its memory comes from.
    fn check_role(&self, d: DefId, a: &Node, role: &str) {
        let (cx, n) = (&self.cx, self.cx.def(d).node);
        let target = cx.build.target;
        if target.hosted() {
            let hint = format!("choose a target such as `--target {}-none`, or write `@cfg(os(\"none\"))` before it", target.arch);
            self.report(d, "ATT-8", a, format!("`@{role}` is for programs without an operating system, and this one is for {target}"), Some(hint));
            return;
        }
        if !self.is_one(d, a, "ATT-8") {
            return;
        }
        if let Some(first) = cx.marked(role).first().filter(|x| **x != d) {
            self.report(d, "ATT-8", a, format!("a program has one `@{role}`, and `{}` is it already", cx.path(*first)), None);
        }
        if role == "global_allocator" {
            let t = cx.const_type(d);
            let fits = cx.lang("Allocator").is_some_and(|def| cx.prove(&TraitRef { def, args: vec![Arg::Ty(t)] }, &[]).is_some());
            if !fits && !cx.types.has_error(t) {
                self.report(d, "ATT-8", a, format!("`{}` does not implement `core.alloc.Allocator`", cx.show(t)), None);
            }
            if n.flag(f::STATIC_MUTABLE) {
                self.report(d, "ATT-8", a, "the allocator is used through shared borrows, so it is a `static`, and not a `static var`", None);
            }
            return;
        }
        let sig = cx.sig(d);
        let never = matches!(&*cx.types.kind(sig.ty.ret), TyKind::Never);
        let plain = !sig.is_unsafe && !sig.ty.c && sig.ty.fails.is_none() && never;
        let (fits, form) = match role {
            "entry" => (plain && sig.ty.params.is_empty(), "fn() -> never"),
            _ => {
                let report = |t: Ty| matches!(&*cx.types.kind(t), TyKind::Ref(r) if matches!(&*cx.types.kind(*r), TyKind::Adt(x, _) if cx.is_lang(*x, "TrapReport")));
                let quiet = sig.ty.effects.params.is_empty() && sig.ty.effects.known & !IO == 0;
                (plain && quiet && matches!(sig.ty.params[..], [t] if report(t)), "fn(report: &core.trap.TrapReport) effects [io] -> never")
            }
        };
        if !fits && !cx.types.has_error(sig.ty.ret) && !sig.ty.params.iter().any(|t| cx.types.has_error(*t)) {
            self.report(d, "ATT-8", a, format!("the function has the type `{form}`"), None);
        }
    }

    /// What the processor gives a handler of interrupts, and what it takes back.
    fn check_interrupt(&self, d: DefId, a: &Node) {
        let cx = &self.cx;
        let sig = cx.sig(d);
        if cx.types.has_error(sig.ty.ret) || sig.ty.params.iter().any(|t| cx.types.has_error(*t)) {
            return;
        }
        if cx.build.target.is_guest() {
            self.report(d, "ATT-7", a, format!("nothing interrupts a program on {}", cx.build.target), Some("`@export` a function that the host calls when something happens".into()));
            return;
        }
        let frame = |t: Ty| matches!(&*cx.types.kind(t), TyKind::RefMut(r) if matches!(&*cx.types.kind(*r), TyKind::Adt(x, _) if cx.is_lang(*x, "InterruptFrame")));
        let intel = cx.build.target.arch == Arch::X86_64;
        let given = match sig.ty.params[..] {
            [] => true,
            [t] => frame(t),
            [t, e] => frame(t) && intel && matches!(&*cx.types.kind(e), TyKind::Int(Int::U(64))),
            _ => false,
        };
        let back = matches!(&*cx.types.kind(sig.ty.ret), TyKind::Never) || sig.ty.ret == cx.types.unit();
        if !given || !back || sig.ty.fails.is_some() || sig.ty.c {
            let hint = if intel {
                "write `fn()`, `fn(frame: &mut core.arch.InterruptFrame)`, or `fn(frame: &mut core.arch.InterruptFrame, error: u64)` for an exception with an error code"
            } else {
                "write `fn()` or `fn(frame: &mut core.arch.InterruptFrame)`"
            };
            self.report(d, "ATT-7", a, "the processor calls this function, and gives it nothing but the registers of what it has interrupted", Some(hint.into()));
        }
    }
}

/// The names in `@target_feature("avx2,fma")`.
fn feature_names(a: &Node) -> Vec<String> {
    let text = a.list(f::ATTR_ARGS).first().and_then(|x| x.text(f::ATTR_STR_VALUE)).and_then(|t| unescape(t, '"')).unwrap_or_default();
    text.split(',').map(|n| n.trim().to_string()).collect()
}

impl<'a> Cx<'a> {
    /// What the processor needs for a function, beyond what it needs for the whole build (ATT-10).
    pub fn features(&self, d: DefId) -> Features {
        let mut all = Features::default();
        if let Some(a) = self.attribute(d, "target_feature") {
            for name in feature_names(a) {
                // What is wrong with it has been said at the declaration.
                let _ = all.add(self.build.target, &name);
            }
        }
        all
    }
    /// The text that an attribute of a declaration has as its argument.
    pub fn attribute_text(&self, d: DefId, name: &str) -> Option<String> {
        self.attribute(d, name)?.list(f::ATTR_ARGS).first()?.text(f::ATTR_STR_VALUE).and_then(|t| unescape(t, '"'))
    }
    /// The attribute of a declaration with a name.
    pub fn attribute(&self, d: DefId, name: &str) -> Option<&'a Node> {
        let n = self.def(d).node;
        n.kind.info().fields.first().filter(|x| x.name == "attrs")?;
        n.list(0).iter().find(|a| a.text(f::ATTR_NAME) == Some(name))
    }
    /// The declarations of the program with an attribute, without those of the library.
    pub fn marked(&self, name: &str) -> Vec<DefId> {
        self.all().filter(|d| !self.modules[self.def(*d).module].library && matches!(self.def(*d).node.kind, K::Fn | K::Static) && self.attribute(*d, name).is_some()).collect()
    }
}
