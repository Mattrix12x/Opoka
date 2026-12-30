//! Iterators. Opoka has the same ones, but what a closure gives must not come from what it has captured. Where it does, the code of the
//! closure stands in a loop.
use crate::body::{Body, Dest, Val};
use ra_ap_hir::Type;
use ra_ap_syntax::ast::{self, HasGenericArgs};

impl<'p, 'db> Body<'p, 'db> {
    pub fn chain_into(&mut self, _: &ast::Expr, _: &Dest) -> bool {
        false
    }
    /// What a loop goes over.
    pub fn iterable(&mut self, e: &ast::Expr) -> Val<'db> {
        self.argument(e)
    }

    pub fn item_of(&self, t: &Type<'db>) -> Option<Type<'db>> {
        t.clone().iterator_item(self.port.db).or_else(|| t.clone().into_iterator_iter(self.port.db).and_then(|i| i.iterator_item(self.port.db)))
    }

    /// Whether what a chain gives comes out of a constant.
    fn from_constant(&self, e: &ast::Expr) -> bool {
        match e {
            ast::Expr::MethodCallExpr(m) => m.receiver().is_some_and(|r| self.from_constant(&r)),
            ast::Expr::RefExpr(r) => r.expr().is_some_and(|e| self.from_constant(&e)),
            ast::Expr::PathExpr(p) => p.path().is_some_and(|p| matches!(self.port.sema.resolve_path(&p), Some(ra_ap_hir::PathResolution::Def(ra_ap_hir::ModuleDef::Const(_) | ra_ap_hir::ModuleDef::Static(_))))),
            _ => false,
        }
    }

    /// Whether a closure in a chain has captured something. Opoka believes that what comes out of the chain borrows from that
    /// too, so where borrows come out, a loop is better.
    fn chain_captures(&self, e: &ast::Expr) -> bool {
        let ast::Expr::MethodCallExpr(m) = e else { return false };
        let here = Self::arguments_of(m).iter().any(|a| match a {
            ast::Expr::ClosureExpr(_) => self.type_of(a).and_then(|t| t.as_closure()).is_some_and(|c| !c.captured_items(self.port.db).is_empty()),
            ast::Expr::PathExpr(p) => p.path().and_then(|p| self.local(&ra_ap_syntax::AstNode::syntax(&p).text().to_string())).is_some(),
            _ => false,
        });
        here || m.receiver().is_some_and(|r| self.chain_captures(&r))
    }

    /// A method of an iterator. None if this is not one.
    pub fn iteration(&mut self, m: &ast::MethodCallExpr, recv: &ast::Expr, name: &str, args: &[ast::Expr], ty: Option<Type<'db>>) -> Option<Val<'db>> {
        let of = self.type_of(recv)?;
        if name == "iter"
            && let ast::Expr::ArrayExpr(a) = recv
            && matches!(a.kind(), ast::ArrayExprKind::ElementList(ref l) if l.clone().count() == 0)
            && let Some(t) = of.as_array(self.port.db).and_then(|t| self.port.ty(&t.0))
        {
            return Some(Val { s: format!("{}[{t}]()", self.port.library("opc.support.no_items")), ty, atom: true });
        }
        if self.kind(&of).starts_with("Range") && matches!(name, "start" | "end" | "contains" | "is_empty") {
            return None;
        }
        // Another one of a list that was an iterator.
        if name == "clone" && let ast::Expr::PathExpr(p) = recv && p.path().is_some_and(|p| self.lists.contains(&ra_ap_syntax::AstNode::syntax(&p).text().to_string())) {
            let l = self.expr(recv);
            return Some(Val { s: format!("{}.clone().into_iter()", l.s.trim_end_matches(".into_iter()")), ty, atom: true });
        }
        if !of.clone().strip_references().impls_iterator(self.port.db) {
            if name == "iter" && self.kind(&of) == "Option" {
                let r = self.expr(recv);
                return Some(Val { s: format!("{}.as_ref().into_iter()", r.p()), ty, atom: true });
            }
            return None;
        }
        let e = ast::Expr::MethodCallExpr(m.clone());
        let val = |s: String| Val { s, ty: ty.clone(), atom: true };
        // A function that gives an iterator has the list ready when it ends, but Opoka believes the closure to be in it.
        let keeps = self.collects && args.iter().any(|a| self.type_of(a).and_then(|t| t.as_closure()).is_some_and(|c| c.captured_items(self.port.db).iter().any(|i| !matches!(i.kind(), ra_ap_hir::CaptureKind::Move) && !i.local().ty(self.port.db).is_reference() && !i.has_field_projections())));
        let plain = !keeps && args.iter().all(|a| !matches!(a, ast::Expr::ClosureExpr(_) | ast::Expr::PathExpr(_)) || !self.type_of(a).is_some_and(|t| t.as_callable(self.port.db).is_some()) || self.is_plain_closure(a));
        if name == "rfind" {
            let r = self.argument(recv);
            let v = self.operands(args);
            return Some(val(format!("{}.rev().find({})", r.p(), crate::calls::join(&v))));
        }
        match name {
            "map" | "filter" | "filter_map" | "flat_map" | "take_while" | "skip_while" | "map_while" | "inspect" | "flatten" if !plain || matches!(name, "flat_map" | "flatten") => {
                let t = self.item_of(ty.as_ref()?)?;
                if self.port.borrows(&t) {
                    self.keep_in_chain(recv);
                }
                let Some(shown) = self.port.ty(&t) else {
                    self.problem("what an iterator gives", &e);
                    return Some(val("todo()".into()));
                };
                let out = self.fresh("list");
                let shown = self.item.clone().filter(|i| crate::body::loose(i) == crate::body::loose(&shown)).unwrap_or_else(|| {
                    let list = self.as_declared(format!("Vec[{shown}]"));
                    list["Vec[".len()..list.len() - 1].to_string()
                });
                self.emit(format!("var {out}: Vec[{shown}] = Vec.new();"));
                self.stream(&e, &mut |s, x| s.emit(format!("{out}.push({});", x.s)));
                Some(val(format!("{out}.into_iter()")))
            }
            "for_each" => {
                self.stream(recv, &mut |s, x| {
                    let v = s.apply(&args[0], vec![x]);
                    if !v.s.is_empty() {
                        s.give(v, &Dest::Discard);
                    }
                });
                Some(Val { s: String::new(), ty, atom: true })
            }
            "collect" => Some(self.collect(recv, ty)),
            "next" | "find" | "find_map" | "max_by_key" | "min_by_key" | "last" if ty.as_ref().is_some_and(|t| self.port.borrows(t)) && matches!(recv, ast::Expr::MethodCallExpr(_)) && self.chain_captures(&e) && !self.from_constant(recv) => Some(self.ending(recv, name, args, ty)),
            "any" | "all" | "find" | "find_map" | "position" | "fold" | "max_by_key" | "min_by_key" | "max_by" | "min_by" if !plain || name == "fold" && ty.as_ref().is_some_and(|t| self.port.borrows(t)) => Some(self.ending(recv, name, args, ty)),
            "try_for_each" | "try_fold" | "partition" | "unzip" => Some(self.ending(recv, name, args, ty)),
            _ => {
                let r = self.argument(recv);
                let mut v = self.operands(args);
                if matches!(name, "chain" | "zip" | "eq" | "cmp" | "partial_cmp" | "lt") && !v.is_empty() && !v[0].ty.as_ref().is_some_and(|t| t.impls_iterator_()(self)) {
                    let lent = v[0].ty.as_ref().is_some_and(|t| t.is_reference());
                    v[0].s = format!("{}.{}()", v[0].s.strip_prefix('&').map(str::to_string).unwrap_or(v[0].p()), if v[0].ty.as_ref().is_some_and(|t| self.kind(t) == "Option") && lent { "as_ref().into_iter" } else if lent { "iter" } else { "into_iter" });
                }
                let turbo = m.generic_arg_list().map(|l| l.generic_args().filter_map(|a| if let ast::GenericArg::TypeArg(t) = a { t.ty() } else { None }).map(|t| self.port.written(&t)).collect::<Vec<_>>()).filter(|v| !v.is_empty());
                let turbo = match (name, turbo) {
                    ("sum" | "product", _) => ty.as_ref().and_then(|t| self.port.ty(t)).map_or(String::new(), |t| format!("[{t}]")),
                    (_, Some(t)) => format!("[{}]", t.join(", ")),
                    _ => String::new(),
                };
                if matches!(name, "rposition" | "cycle" | "by_ref" | "is_sorted" | "try_next" | "dedup") {
                    let f = self.port.library(&format!("opc.support.{name}"));
                    return Some(val(format!("{f}({}{})", r.s, v.iter().map(|v| format!(", {}", v.s)).collect::<String>())));
                }
                Some(val(format!("{}.{name}{turbo}({})", r.p(), crate::calls::join(&v))))
            }
        }
    }

    /// Runs `f` for everything that an iterator gives.
    pub fn stream(&mut self, e: &ast::Expr, f: &mut dyn FnMut(&mut Self, Val<'db>)) {
        if let ast::Expr::ParenExpr(p) = e {
            return self.stream(&p.expr().unwrap(), f);
        }
        if let ast::Expr::MethodCallExpr(m) = e {
            let name = m.name_ref().map(|n| n.text().to_string()).unwrap_or_default();
            let recv = m.receiver().unwrap();
            let args = Self::arguments_of(m);
            let is_iterator = self.type_of(&recv).is_some_and(|t| t.strip_references().impls_iterator(self.port.db));
            if is_iterator {
                match name.as_str() {
                    "map" => return self.stream(&recv, &mut |s, x| {
                        let v = s.apply(&args[0], vec![x]);
                        f(s, v)
                    }),
                    "inspect" => return self.stream(&recv, &mut |s, x| {
                        let x = s.steady(x);
                        let y = s.lent(&x);
                        let v = s.apply(&args[0], vec![y]);
                        s.give(v, &Dest::Discard);
                        f(s, x)
                    }),
                    "filter" => return self.stream(&recv, &mut |s, x| {
                        let x = s.steady(x);
                        let y = s.lent(&x);
                        let c = s.apply(&args[0], vec![y]);
                        let body = s.block(|s| f(s, x));
                        s.emit(format!("if {} {body}", c.s));
                    }),
                    "filter_map" => return self.stream(&recv, &mut |s, x| {
                        let v = s.apply(&args[0], vec![x]);
                        s.each_of(v, f)
                    }),
                    "flat_map" => return self.stream(&recv, &mut |s, x| {
                        let v = s.apply(&args[0], vec![x]);
                        s.each_of(v, f)
                    }),
                    "flatten" => return self.stream(&recv, &mut |s, x| s.each_of(x, f)),
                    "take_while" | "map_while" => {
                        return self.wrapped(None, Dest::Discard, |s, label| {
                            s.stream(&recv, &mut |s, x| {
                                let x = s.steady(x);
                                if name == "map_while" {
                                    let v = s.apply(&args[0], vec![x]);
                                    let own = s.fresh("x");
                                    let t = v.ty.as_ref().and_then(|t| t.as_adt_with_args()).and_then(|a| a.1.first().cloned().flatten());
                                    s.leave_loop(label, "break");
                                    let stop = s.out.pop().unwrap();
                                    s.emit(format!("let {own} = {} orelse {{\n{stop}\n}};", v.p()));
                                    return f(s, Val { s: own, ty: t, atom: true });
                                }
                                let y = s.lent(&x);
                                let c = s.apply(&args[0], vec![y]);
                                s.leave_loop(label, "break");
                                let stop = s.out.pop().unwrap();
                                s.emit(format!("if not {} {{\n{stop}\n}}", c.p()));
                                f(s, x)
                            })
                        });
                    }
                    _ => {}
                }
            }
        }
        let v = self.argument(e);
        self.each_of(v, f)
    }

    /// Everything in a list, an iterator or an `Option`.
    fn each_of(&mut self, v: Val<'db>, f: &mut dyn FnMut(&mut Self, Val<'db>)) {
        let item = v.ty.as_ref().and_then(|t| self.item_of(t));
        let x = self.fresh("x");
        if v.ty.as_ref().is_some_and(|t| self.kind(t) == "Option") {
            let body = self.block(|s| f(s, Val { s: x.clone(), ty: item, atom: true }));
            return self.emit(format!("match {} {{\nOption.some({x}) => {body}\nOption.none => {{\n}}\n}}", v.s));
        }
        let (label, body) = self.looping(None, Dest::Discard, |s| f(s, Val { s: x.clone(), ty: item, atom: true }));
        self.emit(format!("{label}for {x} in {} {body}", v.s));
    }
    /// A value with a name.
    fn steady(&mut self, v: Val<'db>) -> Val<'db> {
        if v.s.chars().all(|c| c.is_alphanumeric() || c == '_') { v } else { self.stash(&v, "x") }
    }
    fn lent(&self, v: &Val<'db>) -> Val<'db> {
        Val { s: format!("&{}", v.s), ty: v.ty.clone().map(|t| t.add_reference(self.port.db, ra_ap_hir::Mutability::Shared)), atom: false }
    }

    fn collect(&mut self, recv: &ast::Expr, ty: Option<Type<'db>>) -> Val<'db> {
        let val = |s: String| Val { s, ty: ty.clone(), atom: true };
        let Some(shown) = ty.as_ref().and_then(|t| self.port.ty(t)).map(|t| self.as_declared(t)) else {
            self.problem("what is collected", recv);
            return val("todo()".into());
        };
        let kind = ty.as_ref().map(|t| self.kind(t)).unwrap_or_default();
        if matches!(kind.as_str(), "Result" | "Option") {
            let word = if kind == "Result" { "Result" } else { "Option" };
            let inner = ty.as_ref().and_then(|t| t.as_adt_with_args()).and_then(|a| a.1.first().cloned().flatten()).and_then(|t| self.port.ty(&t)).unwrap_or("Vec[_]".into());
            let (out, list) = (self.fresh("all"), self.fresh("list"));
            self.emit(format!("var {out}: {shown};"));
            self.wrapped(None, Dest::Discard, |s, label| {
                s.emit(format!("var {list}: {inner} = {inner}.new();"));
                s.stream(recv, &mut |s, x| {
                    let v = s.fresh("v");
                    let e = s.fresh("e");
                    let put = s.put(&list, &inner, &v);
                    s.leave_loop(label, "break");
                    let stop = s.out.pop().unwrap();
                    if word == "Result" {
                        s.emit(format!("match {} {{\nResult.ok({v}) => {{\n{put}\n}}\nResult.err({e}) => {{\n{out} = Result.err({e});\n{stop}\n}}\n}}", x.s));
                    } else {
                        s.emit(format!("match {} {{\nOption.some({v}) => {{\n{put}\n}}\nOption.none => {{\n{out} = Option.none;\n{stop}\n}}\n}}", x.s));
                    }
                });
                s.emit(format!("{out} = {word}.{}({list});", if word == "Result" { "ok" } else { "some" }));
            });
            return val(out);
        }
        if shown.starts_with("Vec[") && self.port.borrows(ty.as_ref().unwrap()) && self.chain_captures(recv) && !self.from_constant(recv) {
            let list = self.fresh("list");
            self.emit(format!("var {list}: {shown} = Vec.new();"));
            self.stream(recv, &mut |s, x| s.emit(format!("{list}.push({});", x.s)));
            return val(list);
        }
        // `Rc<[T]>` and `Box<[T]>`.
        let (around, target) = match shown.split_once("[Vec[") {
            Some((w @ ("Rc" | "Box"), _)) => (Some(shown.clone()), shown[w.len() + 1..shown.len() - 1].to_string()),
            _ => match shown.as_str() {
                "Rc[String]" => (Some(shown.clone()), "String".to_string()),
                _ => (None, shown.clone()),
            },
        };
        let r = self.argument(recv);
        let s = match r.s.strip_suffix(".into_iter()") {
            Some(list) if target.starts_with("Vec[") && list.starts_with("list") && list.chars().all(|c| c.is_alphanumeric()) => list.to_string(),
            // What was inferred does not say what is `static`.
            _ if target.starts_with("Vec[") && crate::body::borrows(&target) && !target.contains("static ") => {
                let f = self.port.library("opc.support.listed");
                format!("{f}({})", r.s)
            }
            _ if !crate::types::speakable(&target) => {
                let all = self.fresh("all");
                self.emit(format!("let {all}: {target} = {}.collect();", r.p()));
                all
            }
            _ => format!("{}.collect[{target}]()", r.p()),
        };
        val(match around {
            Some(w) => format!("{w}.new({s})"),
            None => s,
        })
    }
    fn put(&self, list: &str, kind: &str, v: &str) -> String {
        if kind.starts_with("Vec[") {
            format!("{list}.push({v});")
        } else if kind == "String" {
            format!("{list}.push({v});")
        } else if kind.starts_with("HashMap[") || kind.starts_with("BTreeMap[") {
            format!("{list}.insert({v}.0, {v}.1);")
        } else if kind == "()" {
            String::new()
        } else {
            format!("{list}.insert({v});")
        }
    }

    /// What ends an iteration with a value.
    fn ending(&mut self, recv: &ast::Expr, name: &str, args: &[ast::Expr], ty: Option<Type<'db>>) -> Val<'db> {
        if ty.as_ref().is_some_and(|t| self.port.borrows(t)) {
            self.keep_in_chain(recv);
        }
        // What it goes through may say more about what is `static`.
        let mut root = recv.clone();
        while let ast::Expr::MethodCallExpr(m) = &root {
            root = m.receiver().unwrap();
        }
        let depth = self.expected.len();
        self.expected.splice(0..0, self.declared(&root));
        let known = self.expected.len() - depth;
        let shown = ty.as_ref().and_then(|t| self.port.ty(t)).map(|t| self.as_declared(t));
        self.expected.drain(0..known);
        let shown = shown.unwrap_or_else(|| {
            self.problem("what an iteration gives", recv);
            "()".into()
        });
        let out = self.fresh("found");
        let done = Val { s: out.clone(), ty: ty.clone(), atom: true };
        match name {
            "any" | "all" => {
                self.emit(format!("var {out}: bool = {};", name == "all"));
                self.wrapped(None, Dest::Discard, |s, label| {
                    s.stream(recv, &mut |s, x| {
                        let c = s.apply(&args[0], vec![x]);
                        s.leave_loop(label, "break");
                        let stop = s.out.pop().unwrap();
                        s.emit(if name == "any" { format!("if {} {{\n{out} = true;\n{stop}\n}}", c.s) } else { format!("if not {} {{\n{out} = false;\n{stop}\n}}", c.p()) });
                    });
                });
            }
            "last" => {
                self.emit(format!("var {out}: {shown} = Option.none;"));
                self.stream(recv, &mut |s, x| s.emit(format!("{out} = Option.some({});", x.s)));
            }
            "next" => {
                self.emit(format!("var {out}: {shown} = Option.none;"));
                self.wrapped(None, Dest::Discard, |s, label| {
                    s.stream(recv, &mut |s, x| {
                        s.emit(format!("{out} = Option.some({});", x.s));
                        s.leave_loop(label, "break");
                    });
                });
            }
            "find" | "find_map" | "position" => {
                self.emit(format!("var {out}: {shown} = Option.none;"));
                let at = self.fresh("at");
                if name == "position" {
                    self.emit(format!("var {at}: usize = 0;"));
                }
                self.wrapped(None, Dest::Discard, |s, label| {
                    s.stream(recv, &mut |s, x| {
                        let x = s.steady(x);
                        let c = if name == "find" {
                            let y = s.lent(&x);
                            s.apply(&args[0], vec![y])
                        } else {
                            s.apply(&args[0], vec![x.clone()])
                        };
                        s.leave_loop(label, "break");
                        let stop = s.out.pop().unwrap();
                        match name {
                            "find" => s.emit(format!("if {} {{\n{out} = Option.some({});\n{stop}\n}}", c.s, x.s)),
                            "position" => s.emit(format!("if {} {{\n{out} = Option.some({at});\n{stop}\n}}\n{at} += 1;", c.s)),
                            _ => s.emit(format!("{out} = {};\nif {out}.is_some() {{\n{stop}\n}}", c.s)),
                        }
                    });
                });
            }
            "fold" => {
                let first = self.argument(&args[0]);
                self.emit(format!("var {out}: {shown} = {};", first.s));
                let t = ty.clone();
                self.stream(recv, &mut |s, x| {
                    let v = s.apply(&args[1], vec![Val { s: out.clone(), ty: t.clone(), atom: true }, x]);
                    s.emit(format!("{out} = {};", v.s));
                });
            }
            "max_by_key" | "min_by_key" => {
                self.emit(format!("var {out}: {shown} = Option.none;"));
                let best = self.fresh("best");
                let key = ty.as_ref().and_then(|_| self.type_of(&args[0])).and_then(|t| t.as_callable(self.port.db)).map(|c| c.return_type()).and_then(|t| self.port.ty(&t)).unwrap_or("_".into());
                self.emit(format!("var {best}: Option[{key}] = Option.none;"));
                self.stream(recv, &mut |s, x| {
                    let x = s.steady(x);
                    let y = s.lent(&x);
                    let k = s.apply(&args[0], vec![y]);
                    let k = s.stash(&k, "key");
                    let b = s.fresh("b");
                    // The last of the greatest, and the first of the least.
                    let better = if name == "max_by_key" { format!("{} >= *{b}", k.s) } else { format!("{} < *{b}", k.s) };
                    let c = s.fresh("better");
                    s.emit(format!("let {c}: bool = match &{best} {{\nOption.some({b}) => {better},\nOption.none => true,\n}};\nif {c} {{\n{best} = Option.some({});\n{out} = Option.some({});\n}}", k.s, x.s));
                });
            }
            "partition" => {
                let half = shown.trim_start_matches('(').split(", Vec").next().unwrap_or("Vec[_]").to_string();
                let other = self.fresh("others");
                self.emit(format!("var {out}: {half} = Vec.new();\nvar {other}: {half} = Vec.new();"));
                self.stream(recv, &mut |s, x| {
                    let x = s.steady(x);
                    let y = s.lent(&x);
                    let c = s.apply(&args[0], vec![y]);
                    // They can be copied into the lists.
                    let own = x.ty.as_ref().and_then(|t| s.port.ty(t)).unwrap_or_default();
                    let star = if half == format!("Vec[{}]", own.trim_start_matches('&').trim_start()) && own.starts_with('&') { "*" } else { "" };
                    s.emit(format!("if {} {{\n{out}.push({star}{});\n}} else {{\n{other}.push({star}{});\n}}", c.s, x.s, x.s));
                });
                return Val { s: format!("({out}, {other})"), ty, atom: true };
            }
            "unzip" => {
                let other = self.fresh("others");
                let parts: Vec<String> = ty.as_ref().map(|t| t.tuple_fields(self.port.db)).unwrap_or_default().iter().filter_map(|t| self.port.ty(t)).collect();
                if parts.len() == 2 {
                    self.emit(format!("var {out}: {} = {}.new();\nvar {other}: {} = {}.new();", parts[0], parts[0], parts[1], parts[1]));
                    self.stream(recv, &mut |s, x| {
                        let (a, b) = (s.fresh("a"), s.fresh("b"));
                        s.emit(format!("let ({a}, {b}) = {};", x.s));
                        let (p, q) = (s.put(&out, &parts[0], &a), s.put(&other, &parts[1], &b));
                        s.emit(p);
                        s.emit(q);
                    });
                }
                return Val { s: format!("({out}, {other})"), ty, atom: true };
            }
            "try_for_each" => {
                let word = if shown.starts_with("Option") { "Option.some(())" } else { "Result.ok(())" };
                self.emit(format!("var {out}: {shown} = {word};"));
                self.wrapped(None, Dest::Discard, |s, label| {
                    s.stream(recv, &mut |s, x| {
                        let v = s.apply(&args[0], vec![x]);
                        s.leave_loop(label, "break");
                        let stop = s.out.pop().unwrap();
                        s.emit(format!("{out} = {};\nif {out}.{}() {{\n{stop}\n}}", v.s, if word.starts_with('O') { "is_none" } else { "is_err" }));
                    });
                });
            }
            other => {
                self.problem(&format!("iterator {other}"), recv);
            }
        }
        done
    }
}

trait MaybeIterator<'db> {
    fn impls_iterator_(&self) -> Box<dyn Fn(&Body<'_, 'db>) -> bool + '_>;
}
impl<'db> MaybeIterator<'db> for Type<'db> {
    fn impls_iterator_(&self) -> Box<dyn Fn(&Body<'_, 'db>) -> bool + '_> {
        Box::new(|b| self.clone().impls_iterator(b.port.db))
    }
}
