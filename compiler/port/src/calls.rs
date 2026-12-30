//! Calls of functions, methods and macros. What Rust's library does and Opoka's does not is in `opc.support`.
use crate::body::{quoted, Body, Dest, Leave, Val};
use crate::items::Passing;
use ra_ap_hir::{AsAssocItem, AssocItemContainer, Function, ModuleDef, PathResolution, Type};
use ra_ap_syntax::ast::{self, AstNode, AstToken, HasGenericArgs};
use ra_ap_syntax::SyntaxNode;

impl<'p, 'db> Body<'p, 'db> {
    fn support(&self, name: &str) -> String {
        self.port.library(&format!("opc.support.{name}"))
    }
    /// What kind of thing a type is, without the borrows around it.
    pub fn kind(&self, t: &Type<'db>) -> String {
        let t = t.strip_references();
        if t.is_str() {
            "str".into()
        } else if t.as_slice().is_some() {
            "slice".into()
        } else if t.is_array() {
            "array".into()
        } else if t.is_char() {
            "char".into()
        } else if t.is_bool() {
            "bool".into()
        } else if t.is_float() {
            "float".into()
        } else if t.is_int_or_uint() {
            "int".into()
        } else if t.is_closure() {
            "closure".into()
        } else if let Some(a) = t.as_adt() {
            if self.port.is_ours(a) { "ours".into() } else { a.name(self.port.db).as_str().into() }
        } else {
            String::new()
        }
    }
    fn show(&self, t: &Option<Type<'db>>) -> Option<String> {
        t.as_ref().and_then(|t| self.port.ty(t)).map(|t| self.as_declared(t))
    }

    /// What a list, a set or an iterator gives, one after the other.
    pub fn element(&self, t: &Type<'db>) -> Option<Type<'db>> {
        if !matches!(self.kind(t).as_str(), "Vec" | "slice" | "array" | "HashSet" | "BTreeSet") {
            if self.kind(t) == "Option" {
                let e = t.strip_references().as_adt_with_args().and_then(|a| a.1.first().cloned().flatten())?;
                return Some(if t.is_reference() { e.add_reference(self.port.db, ra_ap_hir::Mutability::Shared) } else { e });
            }
            return self.item_of(t);
        }
        let s = t.strip_references();
        let e = s.as_slice().or_else(|| s.as_array(self.port.db).map(|a| a.0)).or_else(|| s.as_adt_with_args().and_then(|a| a.1.first().cloned().flatten()))?;
        Some(if t.is_reference() { e.add_reference(self.port.db, ra_ap_hir::Mutability::Shared) } else { e })
    }

    /// Arguments of a function of the program, some of which its caller has to make.
    fn passed(&mut self, f: Function, vals: Vec<Val<'db>>, args: usize) -> Vec<Val<'db>> {
        let how = self.port.passing(f);
        // `Type::method(x, ..)` has the receiver in front.
        let skip = args.saturating_sub(how.len());
        let mut out = Vec::new();
        for (i, v) in vals.into_iter().enumerate() {
            let made = |s: String, v: &Val<'db>| Val { s, ty: v.ty.clone(), atom: true };
            out.push(match i.checked_sub(skip).and_then(|i| how.get(i)) {
                Some(Passing::Into(Some(t), text)) if v.ty.as_ref().is_some_and(|x| x.as_type_param(self.port.db).is_none() && self.port.ty(x).as_ref() != Some(text)) => {
                    let of = v.ty.clone();
                    self.library_method(v, of, "into", Vec::new(), Some(t.clone()))
                }
                // What is shown of each.
                Some(Passing::Items(t)) if t == "T" => {
                    let item = v.ty.as_ref().and_then(|t| self.element(t));
                    let of = v.ty.as_ref().map(|t| (self.kind(t), t.is_reference())).unwrap_or_default();
                    let s = if of.1 { format!("{}.iter()", v.p()) } else if matches!(of.0.as_str(), "Vec" | "array") { format!("{}.into_iter()", v.p()) } else { v.p() };
                    let kind = item.as_ref().map(|t| self.kind(t)).unwrap_or_default();
                    let shown = item.as_ref().and_then(|t| self.port.ty(t)).unwrap_or("_".into());
                    match kind.as_str() {
                        "String" if item.is_some_and(|t| !t.is_reference()) => made(format!("{s}.collect[Vec[String]]()"), &v),
                        "str" => made(format!("{s}.map(fn (x: {shown}) -> String {{\nreturn String.from(x);\n}}).collect[Vec[String]]()"), &v),
                        "ours" => made(format!("{s}.map(fn (x: {shown}) -> String {{\nreturn x.shown();\n}}).collect[Vec[String]]()"), &v),
                        _ => made(format!("{s}.map(fn (x: {shown}) -> String {{\nreturn String.format(f\"{{x}}\");\n}}).collect[Vec[String]]()"), &v),
                    }
                }
                Some(Passing::Items(t)) => match v.ty.as_ref().map(|t| (self.kind(t), t.is_reference())) {
                    Some((k, false)) if k == "Vec" => v,
                    Some((k, false)) if k == "array" => made(format!("Vec[{t}].from({})", v.s), &v),
                    Some((k, _)) if matches!(k.as_str(), "Vec" | "slice" | "array" | "HashSet" | "BTreeSet") => made(format!("{}.iter().collect[Vec[{t}]]()", v.p()), &v),
                    Some((k, _)) if k == "Option" => made(format!("{}.into_iter().collect[Vec[{t}]]()", v.p()), &v),
                    _ => match v.s.strip_suffix(".into_iter()") {
                        Some(l) if l.chars().all(|c| c.is_alphanumeric() || c == '_') => made(l.to_string(), &v),
                        _ => made(format!("{}.collect[Vec[{t}]]()", v.p()), &v),
                    },
                },
                _ => v,
            });
        }
        out
    }

    // ---- functions ----

    /// A function where a value is expected.
    pub fn function_value(&mut self, f: Function, path: &ast::Path) -> String {
        if !self.is_library(f) && f.as_assoc_item(self.port.db).is_none() {
            return self.port.item(ModuleDef::Function(f)).unwrap_or_default();
        }
        // A closure that calls it.
        let e = path.syntax().parent().and_then(ast::Expr::cast);
        let callable = e.and_then(|e| self.type_of(&e)).and_then(|t| t.as_callable(self.port.db));
        let Some(c) = callable else { return "todo()".into() };
        self.wrapping(path, c.params().iter().map(|p| p.ty().clone()).collect(), c.return_type())
    }
    pub fn wrapping(&mut self, path: &ast::Path, params: Vec<Type<'db>>, ret: Type<'db>) -> String {
        let mut shown = Vec::new();
        let r = self.port.ty(&ret).map_or(String::new(), |r| if r == "()" { r.clone() } else { format!(" -> {r}") });
        let body = self.block(|s| {
            let vals: Vec<Val<'db>> = params.iter().map(|t| {
                let name = s.fresh("x");
                shown.push(format!("{name}: {}", s.port.ty(t).map_or("_".into(), |t| s.port.taken(&t))));
                Val { s: name, ty: Some(t.clone()), atom: true }
            }).collect();
            let v = s.call_path(path, vals, Some(ret.clone()));
            s.emit(if ret.is_unit() { format!("{};", v.s) } else { format!("return {};", v.s) });
        });
        format!("fn ({}){} {body}", shown.join(", "), if r == "()" { "" } else { &r })
    }

    pub fn call(&mut self, c: &ast::CallExpr, ty: Option<Type<'db>>) -> Val<'db> {
        let callee = c.expr().unwrap();
        let args = Self::arguments_of(c);
        let mut bare = callee.clone();
        while let ast::Expr::ParenExpr(p) = &bare {
            bare = p.expr().unwrap();
        }
        if let ast::Expr::PathExpr(p) = &bare {
            let path = p.path().unwrap();
            let local = path.qualifier().is_none() && self.local(&path.syntax().text().to_string()).is_some();
            if !local {
                let vals = self.operands(&args);
                return self.call_path(&path, vals, ty);
            }
        }
        // Something that can be called.
        let f = self.expr(&bare);
        let vals = self.operands(&args);
        let f = f.s.strip_prefix('*').map(str::to_string).unwrap_or_else(|| f.p());
        let given = self.scopes.iter().rev().find(|l| l.1.name == f).map(|l| l.1.given.clone()).unwrap_or_default();
        let args: Vec<String> = vals.iter().map(|v| v.s.clone()).chain(given.into_iter().map(|g| g.0)).collect();
        Val { s: format!("{f}({})", args.join(", ")), ty, atom: true }
    }

    pub fn call_path(&mut self, path: &ast::Path, vals: Vec<Val<'db>>, ty: Option<Type<'db>>) -> Val<'db> {
        let val = |s: String| Val { s, ty: ty.clone(), atom: true };
        let last = path.segment().and_then(|s| s.name_ref()).map(|n| n.text().to_string()).unwrap_or_default();
        match self.port.sema.resolve_path(path) {
            Some(PathResolution::Def(ModuleDef::EnumVariant(v))) => {
                let name = self.variant(v);
                return val(format!("{name}({})", join(&vals)));
            }
            Some(PathResolution::Def(ModuleDef::Adt(a))) => {
                let name = self.port.item(a).or_else(|| self.port.known(a.name(self.port.db).as_str())).unwrap_or_default();
                if name == "Reverse" {
                    return val(format!("Reverse(value: {})", vals[0].s));
                }
                return val(format!("{name}({})", vals.iter().enumerate().map(|(i, v)| format!("n{i}: {}", v.s)).collect::<Vec<_>>().join(", ")));
            }
            Some(PathResolution::SelfType(_)) => {
                let name = self.owner(path);
                return val(format!("{name}({})", vals.iter().enumerate().map(|(i, v)| format!("n{i}: {}", v.s)).collect::<Vec<_>>().join(", ")));
            }
            Some(PathResolution::Def(ModuleDef::Function(f))) => {
                let of = f.as_assoc_item(self.port.db);
                if f.has_self_param(self.port.db) {
                    // `Type::method(x, ..)`.
                    let (first, rest) = vals.split_first().unwrap();
                    let recv = first.ty.clone();
                    if self.is_library(f) {
                        return self.library_method(first.clone(), recv, &last, rest.to_vec(), ty);
                    }
                    let s = first.s.strip_prefix('&').filter(|s| !s.starts_with("mut ")).map(str::to_string).unwrap_or_else(|| first.p());
                    return val(format!("{s}.{}({})", crate::names::word(&last), join(rest)));
                }
                if !self.is_library(f) {
                    let n = vals.len();
                    let vals = self.passed(f, vals, n);
                    let turbo = path.segment().and_then(|s| s.generic_arg_list()).map(|l| l.generic_args().filter_map(|a| if let ast::GenericArg::TypeArg(t) = a { t.ty() } else { None }).map(|t| self.port.written(&t)).collect::<Vec<_>>()).filter(|v| !v.is_empty()).map_or(String::new(), |v| format!("[{}]", v.join(", ")));
                    return match of {
                        None => val(format!("{}{turbo}({})", self.port.item(ModuleDef::Function(f)).unwrap_or(last), join(&vals))),
                        Some(_) => {
                            let q = path.qualifier().map(|q| self.owner(&q)).unwrap_or_default();
                            if q == "Default" {
                                let t = self.show(&ty).unwrap_or_default();
                                return val(if t == "static &Target" { "Target.host()".into() } else { format!("{t}.default()") });
                            }
                            let own = if last == "from" { self.port.conversion(&self.port.ty(&f.assoc_fn_params(self.port.db)[0].ty().clone()).unwrap_or_default()) } else { crate::names::word(&last) };
                            val(format!("{q}.{own}{turbo}({})", join(&vals)))
                        }
                    };
                }
                return self.library_function(f, path, &last, vals, ty);
            }
            _ => {}
        }
        self.problem("callee", path);
        val(format!("{}({})", path.syntax().text().to_string().replace("::", "."), join(&vals)))
    }

    fn library_function(&mut self, f: Function, path: &ast::Path, last: &str, v: Vec<Val<'db>>, ty: Option<Type<'db>>) -> Val<'db> {
        let val = |s: String| Val { s, ty: ty.clone(), atom: true };
        let shown = self.show(&ty);
        // The type or the module that it belongs to.
        let of = match f.as_assoc_item(self.port.db).map(|a| a.container(self.port.db)) {
            Some(AssocItemContainer::Impl(i)) => self.kind(&i.self_ty(self.port.db)),
            Some(AssocItemContainer::Trait(t)) => t.name(self.port.db).as_str().to_string(),
            None => f.module(self.port.db).name(self.port.db).map(|n| n.as_str().to_string()).unwrap_or_default(),
        };
        let full = shown.clone().unwrap_or_default();
        let a = |i: usize| v[i].s.clone();
        let result = match (of.as_str(), last) {
            ("float", "from_bits") => format!("{full}.from_bits({})", a(0)),
            ("int", "from_le_bytes" | "from_be_bytes" | "from_ne_bytes") => format!("{full}.{last}({})", a(0)),
            ("Default", "default") if full == "static &Target" => "Target.host()".into(),
            (_, "default") if v.is_empty() && full.starts_with('(') => self.default_text(ty.as_ref().unwrap()),
            ("Default", "default") | (_, "new" | "default") if v.is_empty() => match self.kind(ty.as_ref().unwrap()).as_str() {
                "int" => "0".into(),
                "bool" => "false".into(),
                "str" => "\"\"".into(),
                "Option" => "Option.none".into(),
                _ if full == "()" => "()".into(),
                "RefCell" | "Cell" | "ours" => format!("{full}.default()"),
                "Rc" | "Arc" | "Box" => {
                    let inner = full.split_once('[').map(|x| x.1.trim_end_matches(']').to_string() + &"]".repeat(full.matches(']').count().saturating_sub(1))).unwrap_or_default();
                    let inner = if full.matches(']').count() > 1 { inner } else { inner.trim_end_matches(']').to_string() };
                    let ours = !inner.contains('[') && inner != "String";
                    format!("{full}.new({inner}.{}())", if ours { "default" } else { "new" })
                }
                _ if last == "default" && full.starts_with('(') => {
                    let f = self.port.library("core.default.make");
                    if crate::types::speakable(&full) { format!("{f}[{full}]()") } else { format!("{f}()") }
                }
                // The variable says the rest.
                _ if full.starts_with('[') => match full.trim_end_matches(']').rsplit_once("; ").and_then(|(e, n)| Some((e[1..].to_string(), n.parse::<usize>().ok()?))) {
                    Some((e, n)) if n <= 16 && crate::types::speakable(&e) => format!("[{}]", vec![format!("{}[{e}]()", self.port.library("core.default.make")); n].join(", ")),
                    _ => {
                        self.problem("default of an array", path);
                        "todo()".into()
                    }
                },
                _ if !crate::types::speakable(&full) || self.port.trees.get() && crate::body::borrows(&full) => format!("{}.new()", full.split('[').next().unwrap().trim_start_matches("static ")),
                _ => format!("{full}.new()"),
            },
            ("Vec" | "String" | "HashMap" | "HashSet" | "VecDeque", "with_capacity" | "with_capacity_and_hasher") => format!("{}.with_capacity({})", self.maker(&full), a(0)),
            ("String", "from") | ("From", "from") if full == "String" => match v[0].ty.as_ref().map(|t| self.kind(t)).as_deref() {
                Some("char") => format!("String.format(f\"{{{}}}\")", a(0)),
                Some("String") => a(0),
                _ => format!("String.from({})", a(0)),
            },
            ("Rc" | "Arc" | "Box" | "Cell" | "RefCell", "new") => format!("{}.new({})", self.maker(&full), a(0)),
            ("Rc" | "Arc" | "Box" | "From", "from") if full.starts_with("Rc[") || full.starts_with("Box[") => {
                let inner = self.owned_from(v[0].clone(), full.split_once('[').unwrap().1.strip_suffix(']').unwrap());
                format!("{full}.new({inner})")
            }
            ("From" | "int", "from") if ty.as_ref().is_some_and(|t| self.kind(t) == "ours") => format!("{full}.{}({})", self.port.conversion(&self.show(&v[0].ty).unwrap_or_default()), a(0)),
            ("From" | "int", "from") => format!("{full}.from({})", self.plain(v[0].clone()).s),
            ("char", "from") => format!("char.from({})", self.plain(v[0].clone()).s),
            ("char", "from_u32") => format!("char.try_from({})", a(0)),
            ("char", "from_digit") => format!("{}({}, {})", self.support("digit_char"), a(0), a(1)),
            ("Vec" | "HashMap" | "HashSet" | "BTreeMap" | "BTreeSet", "from") => format!("{}.from({})", self.maker(&full), a(0)),
            ("TryFrom" | "int", "try_from") => {
                let t = full.trim_start_matches("Result[").split(',').next().unwrap_or("").to_string();
                format!("{}({t}.try_from({}))", self.support("tried"), a(0))
            }
            ("mem", "take") if full.starts_with("Vec[") && crate::types::speakable(&full) => {
                self.port.uses.borrow_mut().insert("core.mem".into());
                format!("core.mem.replace({}, {full}.new())", a(0))
            }
            ("mem", "take" | "replace" | "swap") => {
                self.port.uses.borrow_mut().insert("core.mem".into());
                format!("core.mem.{last}({})", join(&v))
            }
            ("mem", "discriminant") => format!("{}({})", self.support("number_of"), a(0)),
            ("mem", "drop") => format!("{}({})", self.support("drop_it"), a(0)),
            ("ptr", "eq") => format!("{} == {}", a(0), a(1)),
            ("Rc", "ptr_eq") => format!("Rc.ptr_eq({}, {})", a(0), a(1)),
            ("Rc", "downgrade" | "get_mut" | "make_mut" | "strong_count") => format!("Rc.{last}({})", a(0)),
            ("Weak", "new") => format!("{full}.new()"),
            ("once" | "sources" | "iter", "once") => {
                let number = a(0).chars().all(|c| c.is_ascii_digit()).then(|| v[0].ty.as_ref().and_then(|t| self.port.ty(t))).flatten().map_or(String::new(), |t| format!("_{t}"));
                format!("core.iter.once({}{number})", a(0))
            }
            ("repeat_n" | "sources" | "iter", "repeat_n") => format!("core.iter.repeat_n({}, {})", a(0), a(1)),
            ("from_fn", "from_fn") => format!("core.iter.from_fn({})", a(0)),
            ("successors", "successors") => format!("core.iter.successors({}, {})", a(0), a(1)),
            (_, "empty") => format!("{}[{}]()", self.support("nothing"), self.item_type(ty.as_ref())),
            (_, "now") if full == "Instant" => "Instant.now()".into(),
            ("VecDeque", "from") => format!("{}.from({})", self.maker(&full), a(0)),
            ("String", "from_utf8_lossy") => format!("String.from_utf8_lossy({})", a(0)),
            ("String", "from_utf8") => format!("{}(String.from_utf8({}))", self.support("tried"), a(0)),
            (_, "from_utf8") if full.contains("str") => format!("{}(str.from_utf8({}))", self.support("tried"), a(0)),
            (_, "from_ref") => format!("{}({})", self.support("span_of"), a(0)),
            ("int", "from_str_radix") => format!("{}[{}]({}, {})", self.support("parse_radix"), full.trim_start_matches("Result[").split(',').next().unwrap(), a(0), a(1)),
            ("cmp", "min" | "max") => format!("{}.{last}({})", v[0].p(), a(1)),
            (_, "zip") => format!("{}.zip({})", v[0].p(), a(1)),
            ("RangeInclusive", "new") => format!("{full}.new({}, {})", a(0), a(1)),
            _ => {
                self.port.problem(format!("function of the library {of}::{last}"));
                format!("{of}.{last}({})", join(&v))
            }
        };
        val(result)
    }

    /// The default of a type, written out where Opoka has no word for it.
    fn default_text(&self, t: &Type<'db>) -> String {
        let shown = self.port.ty(t).unwrap_or("()".into());
        match self.kind(t).as_str() {
            _ if t.is_tuple() => format!("({})", t.tuple_fields(self.port.db).iter().map(|x| self.default_text(x)).collect::<Vec<_>>().join(", ")),
            "str" => "\"\"".into(),
            "slice" => "[].span()".into(),
            "int" => format!("0_{shown}"),
            "bool" => "false".into(),
            "Option" => "Option.none".into(),
            "String" | "Vec" | "HashMap" | "HashSet" | "BTreeMap" | "BTreeSet" => format!("{}.new()", self.maker(&shown)),
            _ => format!("{}[{shown}]()", self.port.library("core.default.make")),
        }
    }

    /// A type in front of the function that makes a value of it.
    fn maker(&self, t: &str) -> String {
        // What the borrows in it are, the place where the value goes knows better.
        if crate::types::speakable(t) && !(self.port.trees.get() && crate::body::borrows(t)) { t.to_string() } else { t.trim_start_matches("static ").split('[').next().unwrap().to_string() }
    }

    /// A text or a list as a value of its own.
    fn owned_from(&mut self, v: Val<'db>, wanted: &str) -> String {
        let k = v.ty.as_ref().map(|t| self.kind(t)).unwrap_or_default();
        match (k.as_str(), wanted) {
            ("str", "String") => format!("String.from({})", v.s),
            ("String", "String") if v.ty.as_ref().is_some_and(|t| t.is_reference()) => format!("{}.clone()", v.p()),
            ("slice", _) => format!("{}.to_vec()", v.p()),
            ("array", _) => format!("Vec.from({})", v.s),
            _ => v.s,
        }
    }
    pub fn item_type(&self, t: Option<&Type<'db>>) -> String {
        t.and_then(|t| t.clone().iterator_item(self.port.db)).and_then(|t| self.port.ty(&t)).unwrap_or("_".into())
    }

    // ---- methods ----

    pub fn method(&mut self, m: &ast::MethodCallExpr, ty: Option<Type<'db>>) -> Val<'db> {
        let recv = m.receiver().unwrap();
        let name = m.name_ref().map(|n| n.text().to_string()).unwrap_or_default();
        let args: Vec<ast::Expr> = Self::arguments_of(m);
        let f = self.port.sema.resolve_method_call(m);
        let of = self.type_of(&recv);
        // What a macro that writes gives can be asked for nothing.
        if let ast::Expr::MacroExpr(x) = &recv
            && matches!(name.as_str(), "unwrap" | "expect" | "ok")
            && x.macro_call().and_then(|c| c.path()).is_some_and(|p| matches!(p.syntax().text().to_string().as_str(), "write" | "writeln"))
        {
            let v = self.expr(&recv);
            return Val { ty: None, ..v };
        }
        let ours = f.is_some_and(|f| !self.is_library(f));
        if !ours {
            if let Some(v) = self.iteration(m, &recv, &name, &args, ty.clone()) {
                return v;
            }
            if let Some(v) = self.with_closure(&recv, &name, &args, ty.clone()) {
                return v;
            }
        }
        // Parts of lists that are changed.
        let changes = f.and_then(|f| f.self_param(self.port.db)).is_some_and(|p| p.access(self.port.db) == ra_ap_hir::Access::Exclusive);
        let (r, first) = self.inside(|s| match &recv {
            ast::Expr::IndexExpr(i) if changes && of.as_ref().is_some_and(|t| t.as_slice().is_some()) => Val { s: s.view(i, true), ty: of.clone(), atom: true },
            _ => s.expr(&recv),
        });
        for l in first {
            self.emit(l);
        }
        // `A.b.c()` would be a function of `A.b`.
        let r = if let ast::Expr::PathExpr(p) = &recv
            && matches!(p.path().and_then(|p| self.port.sema.resolve_path(&p)), Some(PathResolution::Def(ModuleDef::EnumVariant(_))))
        {
            self.stash(&r, "of")
        } else {
            r
        };
        let (vals, lines) = self.inside(|s| s.operands(&args));
        let r = if lines.is_empty() || r.s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '*')) { r } else { self.stash(&r, "of") };
        for l in lines {
            self.emit(l);
        }
        if ours {
            let n = vals.len();
            let vals = self.passed(f.unwrap(), vals, n);
            if name == "fmt" {
                return Val { s: format!("{}.show_in({})", r.p(), join(&vals)), ty: None, atom: true };
            }
            let p = r.s.strip_prefix('*').filter(|p| p.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))).map(str::to_string).unwrap_or_else(|| r.p());
            if name == "children" && self.port.trees.get() {
                return Val { s: format!("{}({p})", self.port.library("opc.tree.kids")), ty, atom: true };
            }
            let turbo = m.generic_arg_list().map(|l| l.generic_args().filter_map(|a| if let ast::GenericArg::TypeArg(t) = a { t.ty() } else { None }).map(|t| self.port.written(&t)).collect::<Vec<_>>()).filter(|v| !v.is_empty()).map_or(String::new(), |v| format!("[{}]", v.join(", ")));
            // How long an array is that comes back, only the caller knows.
            let sized = self.port.sema.source(f.unwrap()).is_some_and(|s| ast::HasGenericParams::generic_param_list(&s.value).is_some_and(|l| l.type_or_const_params().count() == 1 && l.type_or_const_params().all(|p| matches!(p, ast::TypeOrConstParam::Const(_)))));
            let turbo = match ty.as_ref().and_then(|t| t.as_array(self.port.db)) {
                Some((_, n)) if sized && turbo.is_empty() => format!("[{n}]"),
                _ => turbo,
            };
            return Val { s: format!("{p}.{}{turbo}({})", crate::names::word(&name), join(&vals)), ty, atom: true };
        }
        self.library_method(r, of, &name, vals, ty)
    }

    /// Methods whose closure is best written as the code around it.
    fn with_closure(&mut self, recv: &ast::Expr, name: &str, args: &[ast::Expr], ty: Option<Type<'db>>) -> Option<Val<'db>> {
        let of = self.type_of(recv)?;
        let kind = self.kind(&of);
        let val = |s: String, atom: bool| Val { s, ty: ty.clone(), atom };
        match (kind.as_str(), name) {
            ("bool", "then") => {
                let c = self.expr(recv);
                let c = self.plain(c);
                let (v, lines) = self.inside(|s| s.apply(&args[0], Vec::new()));
                if lines.is_empty() {
                    return Some(val(format!("{} ? Option.some({}) : Option.none", c.p(), v.s), false));
                }
                let name = self.fresh("some");
                self.emit(format!("var {name}: {} = Option.none;", self.show(&ty)?));
                self.emit(format!("if {} {{\n{}\n{name} = Option.some({});\n}}", c.s, lines.join("\n"), v.s));
                Some(val(name, true))
            }
            ("bool", "then_some") => {
                let c = self.expr(recv);
                let c = self.plain(c);
                let v = self.argument(&args[0]);
                Some(val(format!("{} ? Option.some({}) : Option.none", c.p(), v.s), false))
            }
            ("Option", "unwrap_or_else" | "map_or" | "map_or_else" | "ok_or_else" | "or_else" | "map" | "and_then" | "filter" | "is_some_and" | "is_none_or" | "unwrap_or" | "inspect")
            | ("Result", "map" | "map_err" | "and_then" | "unwrap_or_else" | "or_else" | "map_or" | "is_ok_and") => self.optional(recv, &kind, name, args, ty),
            _ => None,
        }
    }

    /// The methods of `Option` and `Result`, as a `match` or as what Opoka has.
    fn optional(&mut self, recv: &ast::Expr, kind: &str, name: &str, args: &[ast::Expr], ty: Option<Type<'db>>) -> Option<Val<'db>> {
        let val = |s: String, atom: bool| Val { s, ty: ty.clone(), atom };
        let of = self.type_of(recv)?;
        let inner = |i: usize| of.strip_references().as_adt_with_args().and_then(|a| a.1.get(i).cloned().flatten());
        let r = self.argument(recv);
        // One that can be copied is taken from behind its borrow.
        let r = if self.type_of(recv).is_some_and(|t| t.is_reference()) && r.ty.as_ref().is_none_or(|t| t.is_reference()) { self.plain(r) } else { r };
        if kind == "Result" && name == "unwrap_or_else"
            && let ast::Expr::ClosureExpr(c) = &args[0]
            && c.param_list().is_some_and(|l| l.params().all(|p| matches!(p.pat(), Some(ast::Pat::WildcardPat(_)))))
            && self.type_of(&c.body()?).is_some_and(|t| t.is_never())
        {
            let (v, mut lines) = self.inside(|s| s.apply(&args[0], vec![Val { s: "()".into(), ty: None, atom: true }]));
            lines.retain(|l| !l.starts_with("let _ ="));
            if lines.is_empty() {
                return Some(val(format!("{}.ok() orelse {}", r.p(), v.s), false));
            }
        }
        if kind == "Option" {
            match name {
                "unwrap_or" => {
                    let v = self.argument(&args[0]);
                    return Some(val(format!("{} orelse {}", r.p(), v.p()), false));
                }
                "unwrap_or_else" => {
                    let (v, lines) = self.inside(|s| s.apply(&args[0], Vec::new()));
                    if lines.is_empty() {
                        if v.ty.as_ref().is_some_and(|t| t.is_never()) || v.s.starts_with("trap(") {
                            return Some(val(format!("{} orelse {}", r.p(), v.s), false));
                        }
                        return Some(val(format!("{} orelse {}", r.p(), v.p()), false));
                    }
                }
                "is_some_and" | "is_none_or" | "filter" | "map" | "and_then" if self.is_plain_closure(&args[0]) => {
                    let f = self.argument(&args[0]);
                    return Some(val(format!("{}.{name}({})", r.p(), f.s), true));
                }
                "map_or" if self.is_plain_closure(&args[1]) => {
                    let d = self.argument(&args[0]);
                    let f = self.argument(&args[1]);
                    return Some(val(format!("{}.map({}) orelse {}", r.p(), f.s, d.p()), false));
                }
                _ => {}
            }
        }
        // A variable for the result, and a `match`.
        let shown = self.show(&ty)?;
        let nothing = shown == "()";
        let out = self.fresh("got");
        if !nothing {
            let shown = self.as_declared(shown);
            self.emit(format!("var {out}: {shown};"));
        }
        let some = self.fresh("x");
        let yes_ty = inner(0);
        let no = if kind == "Option" { "Option.none".to_string() } else { "Result.err".into() };
        let e = self.fresh("e");
        let set = |s: &mut Self, v: String| if nothing { if !v.is_empty() { s.emit(format!("{v};")) } } else { s.emit(format!("{out} = {v};")) };
        let yes = self.block(|s| {
            let x = Val { s: some.clone(), ty: yes_ty.clone(), atom: true };
            let y = Val { s: format!("&{some}"), ty: yes_ty.clone().map(|t| t.add_reference(s.port.db, ra_ap_hir::Mutability::Shared)), atom: false };
            match name {
                "map" => {
                    let v = s.apply(&args[0], vec![x]);
                    if v.ty.as_ref().is_some_and(|t| t.is_never()) {
                        s.emit(format!("{};", v.s));
                    } else {
                        let (word, yes) = if kind == "Option" { ("Option", "some") } else { ("Result", "ok") };
                        let given = if v.s.is_empty() { "()".to_string() } else { v.s.clone() };
                        set(s, if nothing { v.s } else { format!("{word}.{yes}({given})") });
                    }
                }
                "and_then" | "is_some_and" | "is_none_or" | "is_ok_and" => {
                    let v = s.apply(&args[0], vec![x]);
                    set(s, v.s)
                }
                "map_or" | "map_or_else" => {
                    let v = s.apply(&args[1], vec![x]);
                    set(s, v.s)
                }
                "filter" => {
                    let v = s.apply(&args[0], vec![y]);
                    set(s, format!("{} ? Option.some({some}) : Option.none", v.p()))
                }
                "inspect" => {
                    let v = s.apply(&args[0], vec![y]);
                    s.emit(format!("{};", v.s));
                    set(s, format!("Option.some({some})"))
                }
                "unwrap_or_else" => set(s, some.clone()),
                "or_else" | "ok_or_else" | "map_err" => set(s, if kind == "Option" && name == "or_else" { format!("Option.some({some})") } else { format!("Result.ok({some})") }),
                _ => {}
            }
        });
        let no_ty = inner(1);
        let other = self.block(|s| {
            let x = Val { s: e.clone(), ty: no_ty.clone(), atom: true };
            match (kind, name) {
                ("Option", "map" | "and_then" | "filter" | "inspect") => set(s, "Option.none".into()),
                ("Option", "is_some_and") | ("Result", "is_ok_and") => set(s, "false".into()),
                ("Option", "is_none_or") => set(s, "true".into()),
                (_, "map_or") => {
                    let v = s.argument(&args[0]);
                    set(s, v.s)
                }
                ("Option", "map_or_else" | "unwrap_or_else" | "or_else") => {
                    let v = s.apply(&args[0], Vec::new());
                    if v.ty.as_ref().is_some_and(|t| t.is_never()) { s.emit(format!("{};", v.s)) } else { set(s, v.s) }
                }
                ("Option", "ok_or_else") => {
                    let v = s.apply(&args[0], Vec::new());
                    set(s, format!("Result.err({})", v.s))
                }
                ("Result", "unwrap_or_else" | "or_else") => {
                    let v = s.apply(&args[0], vec![x]);
                    if v.ty.as_ref().is_some_and(|t| t.is_never()) { s.emit(format!("{};", v.s)) } else { set(s, v.s) }
                }
                ("Result", "map_err") => {
                    let v = s.apply(&args[0], vec![x]);
                    set(s, format!("Result.err({})", v.s))
                }
                ("Result", _) => set(s, format!("Result.err({e})")),
                _ => {}
            }
        });
        let yes_name = if kind == "Option" { "some" } else { "ok" };
        let word = if kind == "Option" { "Option" } else { "Result" };
        let used = |b: &str, n: &str| b.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == n);
        let some = if used(&yes, &some) { some } else { "_".into() };
        let no = if kind == "Option" { no } else { format!("{no}({})", if used(&other, &e) { e } else { "_".into() }) };
        self.emit(format!("match {} {{\n{word}.{yes_name}({some}) => {yes}\n{no} => {other}\n}}", r.s));
        Some(val(if nothing { String::new() } else { out }, true))
    }

    /// Whether a closure can stay one: what it gives must not come from what it has captured.
    pub fn is_plain_closure(&self, e: &ast::Expr) -> bool {
        let Some(t) = self.type_of(e) else { return false };
        let Some(c) = t.as_callable(self.port.db) else { return false };
        let gives = c.return_type();
        if gives.is_never() {
            return false;
        }
        match e {
            ast::Expr::ClosureExpr(k) => {
                let captured = t.as_closure().map(|k| k.captured_items(self.port.db)).unwrap_or_default();
                // A name that is taken apart cannot be given to a closure whole.
                let moved = captured.iter().any(|c| matches!(c.kind(), ra_ap_hir::CaptureKind::Move) && !c.captured_ty(self.port.db).is_copy(self.port.db));
                let _ = k;
                // What it gets borrows from something, and Opoka believes that this goes into what it changes.
                let changes = |c: &ra_ap_hir::ClosureCapture<'db>| matches!(c.kind(), ra_ap_hir::CaptureKind::MutableRef | ra_ap_hir::CaptureKind::UniqueSharedRef);
                let room = |t: &Type<'db>| self.port.borrows(t) || t.as_dyn_trait().is_some();
                let stores = captured.iter().any(|c| changes(c) && room(&c.local().ty(self.port.db).strip_references()))
                    && (captured.iter().any(|c| !changes(c) && (!matches!(c.kind(), ra_ap_hir::CaptureKind::Move) || self.port.borrows(&c.local().ty(self.port.db))))
                        || c.params().iter().any(|p| self.port.ty(p.ty()).is_none_or(|t| crate::body::borrows(&t) && crate::body::lasting(&t) != t)));
                !moved && !stores && (captured.is_empty() || !self.port.borrows(&gives) && !gives.is_unknown())
            }
            // One that has become a function borrows from what it gets first.
            ast::Expr::PathExpr(p) => !p.path().and_then(|p| self.local(&p.syntax().text().to_string())).is_some_and(|l| !l.given.is_empty() && (self.port.borrows(&gives) || self.port.ty(&gives).is_none())),
            _ => false,
        }
    }

    /// The value of a closure, or of a function, for these arguments, as the code around it.
    pub fn apply(&mut self, f: &ast::Expr, args: Vec<Val<'db>>) -> Val<'db> {
        match f {
            ast::Expr::ParenExpr(p) => self.apply(&p.expr().unwrap(), args),
            ast::Expr::ClosureExpr(c) => {
                let body = c.body().unwrap();
                let ret = self.type_of(f).and_then(|t| t.as_callable(self.port.db)).map(|c| c.return_type());
                for (p, a) in c.param_list().into_iter().flat_map(|l| l.params()).zip(args) {
                    self.bind(&p.pat().unwrap(), a);
                }
                // `return` and `?` in it leave the closure alone.
                let leaves = body.syntax().descendants().any(|d| {
                    (ast::ReturnExpr::can_cast(d.kind()) || ast::TryExpr::can_cast(d.kind())) && !d.ancestors().take_while(|a| a != body.syntax()).any(|a| ast::ClosureExpr::can_cast(a.kind()))
                });
                let nothing = ret.as_ref().is_none_or(|t| t.is_unit() || t.is_never());
                if leaves {
                    let mut out = String::new();
                    if !nothing {
                        let Some(t) = self.show(&ret) else {
                            self.problem("what a closure gives", f);
                            return Val { s: "todo()".into(), ty: ret, atom: true };
                        };
                        out = self.fresh("result");
                        self.emit(format!("var {out}: {t};"));
                    }
                    let dest = if nothing { Dest::Discard } else { Dest::Var(out.clone()) };
                    let (saved, own) = (self.leave.clone(), std::mem::replace(&mut self.ret, ret.clone()));
                    let d = dest.clone();
                    self.wrapped(None, dest, |s, label| {
                        s.leave = Leave::Label(d.clone(), label.to_string());
                        match &body {
                            ast::Expr::BlockExpr(b) => s.statements(b, &d),
                            e => s.into(e, &d),
                        }
                    });
                    self.leave = saved;
                    self.ret = own;
                    return Val { s: out, ty: ret, atom: true };
                }
                match &body {
                    ast::Expr::BlockExpr(b) if b.label().is_none() => {
                        let list = b.stmt_list().unwrap();
                        if let (None, Some(t)) = (list.statements().next(), list.tail_expr()) {
                            return self.argument(&t);
                        }
                        self.through_variable(&body, ret)
                    }
                    e => self.argument(e),
                }
            }
            ast::Expr::PathExpr(p) => {
                let path = p.path().unwrap();
                let ret = self.type_of(f).and_then(|t| t.as_callable(self.port.db)).map(|c| c.return_type());
                if let Some(l) = self.local(&path.syntax().text().to_string()) {
                    let all: Vec<String> = args.iter().map(|v| v.s.clone()).chain(l.given.iter().map(|g| g.0.clone())).collect();
                    let s = format!("{}({})", l.name, all.join(", "));
                    return Val { s, ty: ret, atom: true };
                }
                self.call_path(&path, args, ret)
            }
            e => {
                let ret = self.type_of(f).and_then(|t| t.as_callable(self.port.db)).map(|c| c.return_type());
                let v = self.expr(e);
                let s = v.s.trim_start_matches("&mut ").trim_start_matches(['&', '*']).to_string();
                Val { s: format!("{s}({})", join(&args)), ty: ret, atom: true }
            }
        }
    }
    /// Gives the names of a pattern to a value.
    pub fn bind(&mut self, p: &ast::Pat, v: Val<'db>) {
        if let ast::Pat::IdentPat(i) = p
            && i.pat().is_none() && i.mut_token().is_none()
            && v.s.chars().all(|c| c.is_alphanumeric() || c == '_')
            && !v.s.is_empty()
        {
            self.scopes.push((ast::HasName::name(i).unwrap().text().to_string(), crate::body::Local::new(v.s, false)));
            return;
        }
        if let ast::Pat::RefPat(r) = p
            && let Some(ast::Pat::IdentPat(i)) = r.pat()
            && v.s.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            self.scopes.push((ast::HasName::name(&i).unwrap().text().to_string(), crate::body::Local::new(v.s, true)));
            return;
        }
        self.take_apart(p, &v.s);
    }

    /// A method of the library.
    pub fn library_method(&mut self, r: Val<'db>, of: Option<Type<'db>>, name: &str, v: Vec<Val<'db>>, ty: Option<Type<'db>>) -> Val<'db> {
        let mut v = v;
        if of.as_ref().is_some_and(|t| matches!(self.kind(t).as_str(), "str" | "String")) && matches!(name, "starts_with" | "ends_with" | "strip_prefix" | "strip_suffix" | "find" | "rfind" | "contains" | "split" | "split_once" | "rsplit_once" | "splitn" | "trim_start_matches" | "trim_end_matches" | "trim_matches" | "replace" | "replacen" | "rsplit") {
            v = v.into_iter().map(|x| if x.ty.as_ref().is_some_and(|t| t.is_reference() && matches!(self.kind(t).as_str(), "str" | "String")) { self.as_text(x) } else { x }).collect();
        }
        let val = |s: String| Val { s, ty: ty.clone(), atom: true };
        let loose = |s: String| Val { s, ty: ty.clone(), atom: false };
        let kind = of.as_ref().map(|t| self.kind(t)).unwrap_or_default();
        let shown = self.show(&ty).unwrap_or_default();
        // A receiver is found through borrows.
        let p = r.s.strip_prefix('*').or(r.s.strip_prefix('&')).filter(|p| p.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))).map(str::to_string).unwrap_or_else(|| r.p());
        let a = |i: usize| v[i].s.clone();
        let is_ref = of.as_ref().is_some_and(|t| t.is_reference());
        if matches!(kind.as_str(), "str" | "String") && name == "get" && let Some(from) = v[0].s.strip_suffix("..usize.MAX") {
            return Val { s: format!("{}({}, {from})", self.support("text_from"), if kind == "String" { format!("{p}.as_str()") } else { r.s.clone() }), ty, atom: true };
        }
        // A range without an end goes to the end of what is asked.
        if matches!(kind.as_str(), "Vec" | "String" | "VecDeque" | "slice") && matches!(name, "drain" | "copy_within") && let Some(first) = v.first_mut() && let Some(from) = first.s.strip_suffix("usize.MAX") {
            first.s = format!("{from}{p}.len()");
        }
        let a = |i: usize| v[i].s.clone();
        let r = if is_ref && matches!(kind.as_str(), "Option" | "Result") && matches!(name, "unwrap" | "expect" | "unwrap_or" | "unwrap_or_default" | "or" | "ok_or" | "zip" | "flatten" | "ok" | "err" | "xor" | "copied" | "cloned") { self.plain(r) } else { r };
        match (kind.as_str(), name) {
            (_, "clone") if of.as_ref().is_some_and(|t| t.is_copy(self.port.db)) || !is_ref && ty.as_ref().is_some_and(|t| t.is_copy(self.port.db)) => {
                // A copy of a borrow, or of a number.
                if ty.as_ref().is_some_and(|t| t.is_reference()) || !is_ref { r } else if ty.as_ref().is_some_and(|t| t.is_copy(self.port.db)) { loose(format!("*{p}")) } else { val(format!("{p}.clone()")) }
            }
            ("str" | "String" | "char" | "int" | "float" | "bool" | "ours" | "Rc" | "", "to_string") | ("str" | "String", "to_owned") => match kind.as_str() {
                "str" => {
                    let t = self.as_text(r);
                    val(format!("String.from({})", t.s))
                }
                "String" => val(format!("{p}.clone()")),
                "ours" => val(format!("{p}.shown()")),
                "Rc" | "" => val(format!("String.format(f\"{{{p}}}\")")),
                _ => {
                    let x = self.plain(r);
                    val(format!("String.format(f\"{{{}}}\")", x.s))
                }
            },
            // What wants something made of its argument has got that.
            (_, "into") if of.as_ref().is_some_and(|t| t.as_type_param(self.port.db).is_some()) => r,
            (_, "into") => {
                if shown.starts_with("Rc[") || shown.starts_with("Box[") {
                    let inner = shown.split_once('[').unwrap().1.strip_suffix(']').unwrap().to_string();
                    let s = self.owned_from(r, &inner);
                    return val(format!("{shown}.new({s})"));
                }
                if shown.starts_with("Option[") && kind != "Option" {
                    return val(format!("Option.some({})", r.s));
                }
                if shown == "String" {
                    let s = self.owned_from(r, "String");
                    return val(s);
                }
                if self.show(&of) == Some(shown.clone()) {
                    return r;
                }
                if kind == "int" || kind == "char" {
                    let x = self.plain(r);
                    return val(format!("{shown}.from({})", x.s));
                }
                if kind == "slice" || kind == "array" {
                    let s = self.owned_from(r, &shown);
                    return val(s);
                }
                if ty.as_ref().is_some_and(|t| self.kind(t) == "ours") {
                    return val(format!("{shown}.{}({})", self.port.conversion(&self.show(&of).unwrap_or_default()), r.s));
                }
                val(format!("{shown}.from({})", r.s))
            }
            ("Option", "unwrap" | "expect") => {
                let why = if name == "unwrap" { "\"a value is expected\"".to_string() } else { a(0) };
                val(format!("({} orelse trap({why}))", r.p()))
            }
            ("Result", "unwrap" | "expect") => {
                let why = if name == "unwrap" { "\"no failure is expected\"".to_string() } else { a(0) };
                val(format!("({}.get() catch _ => trap({why}))", r.p()))
            }
            ("Result", "unwrap_or") => loose(format!("{}.ok() orelse {}", r.p(), v[0].p())),
            ("Result", "unwrap_or_default") => val(format!("{}.ok().unwrap_or_default()", r.p())),
            ("Option", "ok_or") => val(format!("{}({}, {})", self.support("ok_or"), r.s, a(0))),
            ("Option", "or") => val(format!("{}({}, {})", self.support("or_other"), r.s, a(0))),
            ("Option", "xor" | "zip" | "flatten" | "insert") | ("Result", "err" | "transpose" | "flatten") | ("Option", "transpose") => {
                let all: Vec<String> = std::iter::once(r.s.clone()).chain(v.iter().map(|v| v.s.clone())).collect();
                val(format!("{}({})", self.support(&format!("{}_{name}", kind.to_lowercase())), all.join(", ")))
            }
            ("Option", "as_deref" | "as_deref_mut") => {
                let inner = of.as_ref().and_then(|t| t.strip_references().as_adt_with_args()).and_then(|a| a.1.first().cloned().flatten()).map(|t| self.kind(&t)).unwrap_or_default();
                val(format!("{}(&{p})", self.support(if inner == "String" { "text_in" } else if inner == "Vec" { "list_in" } else if inner == "Rc" { "inside_rc" } else { "inside" })))
            }
            ("Ref", "clone") if !ty.as_ref().is_some_and(|t| self.kind(t) == "Ref") => val(format!("(*{p}).clone()")),
            ("Vec" | "slice", "copy_within") => val(format!("{}({p}.span_mut(), {})", self.support("copy_within"), join(&v))),
            ("Option", "get_or_insert") => val(format!("{}(&mut {p}, {})", self.support("get_or_insert"), a(0))),
            ("Vec", "pop_if") => val(format!("{}(&mut {p}, {})", self.support("pop_if"), a(0))),
            (_, "into_owned") => r,
            ("Option", "iter_mut") => val(format!("{p}.as_mut().into_iter()")),
            ("Vec", "try_into") => {
                let of = self.gives.clone().filter(|t| t.starts_with('[') && t.contains("; ")).and_then(|t| t[1..t.len() - 1].rsplit_once("; ").map(|(e, n)| format!("[{e}, {n}]"))).unwrap_or_default();
                val(format!("{}{of}({})", self.support("into_array"), r.s))
            }
            ("char", "is_control") => val(format!("{}({p})", self.support("is_control"))),
            // The count has the type of the number here.
            ("int", "checked_shl" | "checked_shr" | "wrapping_shl" | "wrapping_shr") if of.as_ref().and_then(|t| self.port.ty(t)).is_some_and(|t| t.ends_with("64") || t.ends_with("128") || t.ends_with("size")) => {
                let t = of.as_ref().and_then(|t| self.port.ty(&t.strip_references())).unwrap();
                val(format!("{p}.{name}({t}.from({}))", a(0)))
            }
            ("Rc" | "Arc" | "Box", "as_ref") | ("Ref", "clone") => loose(format!("&*{p}")),
            ("String", "as_ref") => val(format!("{p}.as_str()")),
            ("String", "into_boxed_str") | ("Vec", "into_boxed_slice") => r,
            ("Vec" | "slice" | "array", "extend_from_slice") => val(format!("{p}.extend({})", a(0))),
            (_, "sort_unstable") => val(format!("{p}.sort()")),
            (_, "sort_unstable_by_key" | "sort_by_cached_key") => val(format!("{p}.sort_by_key({})", a(0))),
            (_, "sort_unstable_by") => val(format!("{p}.sort_by({})", a(0))),
            ("slice", "to_owned" | "into_vec") | ("Vec", "to_vec") => val(format!("{p}.span().to_vec()")).fix(kind == "slice", &p),
            ("slice" | "Vec" | "array", "split_first" | "split_last" | "rsplitn") => val(format!("{}({p}{})", self.support(name), if kind == "slice" { "" } else { ".span()" })),
            ("OnceCell", "get_or_init") => val(format!("{p}.get_or_init({})", a(0))),
            ("str" | "String", "trim_matches" | "trim_start_matches" | "trim_end_matches" | "rsplit" | "split_terminator" | "matches" | "match_indices" | "rmatch_indices" | "split_inclusive" | "chars_rev") => {
                let t = self.as_text(r);
                val(format!("{}({}, {})", self.support(name), t.s, v.iter().map(|v| v.s.clone()).collect::<Vec<_>>().join(", ")))
            }
            ("str" | "String", "parse") => {
                let t = shown.trim_start_matches("Result[").split(',').next().unwrap_or("").to_string();
                let x = self.as_text(r);
                val(format!("{}[{t}]({})", self.support("parsed"), x.s))
            }
            ("int", "cmp") | ("char" | "bool", "cmp") => {
                let x = self.plain(r);
                val(format!("{}.cmp({})", x.p(), a(0)))
            }
            ("int", "is_multiple_of") => {
                let x = self.plain(r);
                loose(format!("{} % {} == 0", x.p(), v[0].p()))
            }
            ("int", "reverse_bits") | ("float", "round_ties_even") => {
                let name = if shown == "f32" { "round_ties_even_f32" } else { name };
                let x = self.plain(r);
                val(format!("{}({}{})", self.support(name), x.s, v.iter().map(|v| format!(", {}", v.s)).collect::<String>()))
            }
            ("array", "map") => {
                val(format!("{}({p}.iter().copied().map({}))", self.support("listed"), a(0)))
            }
            ("char", "encode_utf8") => {
                let x = self.plain(r);
                let own = self.fresh("letter");
                self.emit(format!("let {own}: String = String.format(f\"{{{}}}\");", x.s));
                val(format!("{own}.as_str()"))
            }
            (_, "fmt") => Val { s: format!("{p}.show_in({})", join(&v)), ty: None, atom: true },
            ("Vec" | "array", "as_slice") => val(format!("{p}.span()")),
            ("slice" | "str", "as_slice") => r,
            ("Vec", "splice") => {
                let made = match v[1].ty.as_ref().map(|t| self.kind(t)).as_deref() {
                    Some("Vec") => v[1].s.clone(),
                    Some("array") => format!("Vec.from({})", v[1].s),
                    _ => format!("{}({}.into_iter())", self.support("listed"), v[1].p()),
                };
                val(format!("{}({}, {}, {made})", self.support("splice"), if is_ref { p } else { format!("&mut {p}") }, a(0)))
            }
            ("str" | "String", "replacen") => {
                let t = self.as_text(r);
                let vs: Vec<String> = v.iter().map(|v| if v.ty.as_ref().is_some_and(|t| t.is_char()) { format!("String.format(f\"{{{}}}\").as_str()", v.s) } else { v.s.clone() }).collect();
                val(format!("{}({}, {})", self.support("replacen"), t.s, vs.join(", ")))
            }
            ("String", "extend") => {
                let one = v[0].ty.as_ref().and_then(|t| self.element(t)).map(|t| self.kind(&t)).unwrap_or_default();
                let x = self.fresh("x");
                self.emit(format!("for {x} in {} {{\n{p}.{};\n}}", v[0].s, match one.as_str() {
                    "char" => format!("push({x})"),
                    "String" => format!("push_str({x}.as_str())"),
                    _ => format!("push_str({x})"),
                }));
                Val { s: String::new(), ty: ty.clone(), atom: true }
            }
            ("Option", "unwrap_or_default") if ty.as_ref().is_some_and(|t| t.is_reference()) => {
                let of = ty.as_ref().unwrap();
                loose(format!("{} orelse {}", r.p(), if of.strip_references().is_str() { "\"\"" } else { "[].span()" }))
            }
            ("Option", "unzip") => val(format!("{}({})", self.support("option_unzip"), r.s)),
            ("Vec" | "HashSet" | "BTreeSet" | "VecDeque", "extend") => {
                // Things that are copied out of where they are.
                let own = of.as_ref().and_then(|t| t.strip_references().as_adt_with_args()).and_then(|a| a.1.first().cloned().flatten());
                let given = v[0].ty.as_ref().and_then(|t| self.element(t));
                let lent = v[0].ty.as_ref().is_some_and(|t| t.is_reference());
                if v[0].ty.as_ref().is_some_and(|t| self.kind(t) == "Option") {
                    let of = v[0].ty.as_ref().and_then(|t| t.strip_references().as_adt_with_args()).and_then(|a| a.1.first().cloned().flatten());
                    let copied = own.as_ref().zip(of.as_ref()).is_some_and(|(a, b)| b.is_reference() && !a.is_reference());
                    return val(format!("{p}.extend({}.into_iter(){})", v[0].p(), if copied { ".copied()" } else { "" }));
                }
                let moved = !lent && v[0].ty.as_ref().is_some_and(|t| matches!(self.kind(t).as_str(), "HashSet" | "BTreeSet" | "VecDeque" | "BinaryHeap"));
                let mut s = if moved { format!("{}.into_iter()", v[0].p()) } else if lent { format!("{}.iter()", v[0].s.strip_prefix('&').map(str::to_string).unwrap_or(v[0].p())) } else { v[0].s.clone() };
                if let (Some(a), Some(b)) = (&own, &given)
                    && self.port.ty(a) != self.port.ty(b)
                {
                    s += if a.is_copy(self.port.db) { ".copied()" } else { ".cloned()" };
                }
                val(format!("{p}.extend({s})"))
            }
            ("String", "write_str") => val(format!("{p}.push_str({})", a(0))),
            ("String", "write_char") => val(format!("{p}.push({})", a(0))),
            ("slice" | "Vec" | "array", "copy_from_slice" | "clone_from_slice") => val(format!("{}.copy_from({})", if kind == "Vec" && !p.contains('[') { format!("{p}.span_mut()") } else { p }, a(0))),
            ("Vec" | "slice" | "array", "concat") if of.as_ref().and_then(|t| self.element(&t.strip_references())).is_some_and(|t| self.kind(&t) == "Vec") => val(format!("{}({}{})", self.support("concat_lists"), p, if kind == "slice" { "" } else { ".span()" })),
            ("Vec" | "slice" | "array", "concat") if of.is_some() && !of.as_ref().is_some_and(|t| t.strip_references().as_adt_with_args().and_then(|a| a.1.first().cloned().flatten()).or_else(|| t.strip_references().as_array(self.port.db).map(|a| a.0)).or_else(|| t.strip_references().as_slice()).is_some_and(|t| matches!(self.kind(&t).as_str(), "str" | "String"))) => val(format!("{}({}{})", self.support("concat"), p, if kind == "slice" { "" } else { ".span()" })),
            ("Vec" | "slice" | "array", "get") if v[0].ty.as_ref().is_some_and(|t| self.kind(t).starts_with("Range")) => {
                let whole = if kind == "slice" { p } else { format!("{p}.span()") };
                val(match a(0).strip_suffix("..usize.MAX") {
                    Some(from) => format!("{}({whole}, {from})", self.support("part_from")),
                    None => format!("{}({whole}, {})", self.support("part"), a(0)),
                })
            }
            ("Vec" | "slice" | "array", "concat") => val(format!("{p}.join(\"\")")),
            ("char", "is_alphanumeric" | "is_alphabetic") => {
                let x = self.plain(r);
                val(format!("{}({})", self.port.library(&format!("unicode.{name}")), x.s))
            }
            ("int", "is_ascii_hexdigit") => {
                let x = self.plain(r);
                val(format!("char.from({}).is_ascii_hexdigit()", x.s))
            }
            ("int" | "char" | "float", _) => {
                let mut x = self.plain(r);
                // A literal says its type when it is asked something.
                if x.s.chars().all(|c| c.is_ascii_digit()) && let Some(t) = of.as_ref().and_then(|t| self.port.ty(&t.strip_references())) {
                    x.s = format!("{}_{t}", x.s);
                }
                val(format!("{}.{name}({})", x.p(), join(&v)))
            }
            ("Formatter", "write_str") => Val { s: format!("{p}.push_str({})", a(0)), ty: None, atom: true },
            ("Formatter", "write_char") => Val { s: format!("{p}.push({})", a(0)), ty: None, atom: true },
            ("Path" | "PathBuf", _) => {
                self.port.problem(format!("path {name}"));
                val(format!("{p}.{name}({})", join(&v)))
            }
            ("RangeInclusive", "start" | "end") => val(format!("&{p}.{name}")),
            _ => val(format!("{p}.{}({})", crate::names::word(name), join(&v))),
        }
    }

    // ---- macros ----

    /// What a macro becomes, also through those in it.
    fn expansion(&self, m: &ast::MacroCall) -> Option<SyntaxNode> {
        self.port.sema.expand_macro_call(m).map(|n| n.value)
    }
    fn find<N: AstNode>(&self, n: &SyntaxNode) -> Option<N> {
        for d in n.descendants() {
            if let Some(x) = N::cast(d.clone()) {
                return Some(x);
            }
            if let Some(m) = ast::MacroCall::cast(d)
                && let Some(inner) = self.expansion(&m)
                && let Some(x) = self.find::<N>(&inner)
            {
                return Some(x);
            }
        }
        None
    }
    fn name_of(m: &ast::MacroCall) -> String {
        m.path().and_then(|p| p.segment()).and_then(|s| s.name_ref()).map(|n| n.text().to_string()).unwrap_or_default()
    }

    /// Macros that are statements. False if this one is not.
    pub fn macro_statement(&mut self, m: &ast::MacroCall, dest: &Dest) -> bool {
        let name = Self::name_of(m);
        match name.as_str() {
            "format" | "vec" | "matches" | "concat" | "include_str" | "env" | "cfg" | "include_bytes" | "format_args" | "stringify" => false,
            "debug_assert" | "debug_assert_eq" | "debug_assert_ne" => true,
            "panic" | "unreachable" | "todo" | "unimplemented" | "write" | "writeln" | "assert" | "assert_eq" | "assert_ne" | "println" | "eprintln" | "print" => {
                let v = self.macro_(m, None);
                if !v.s.is_empty() {
                    self.emit(format!("{};", v.s));
                }
                if matches!(name.as_str(), "write" | "writeln") && matches!(dest, Dest::Return) {
                    self.leave_with(None);
                }
                true
            }
            _ => {
                let Some(n) = self.expansion(m) else {
                    self.problem("macro", m);
                    return true;
                };
                if let Some(e) = ast::Expr::cast(n.clone()) {
                    self.into(&e, dest);
                    return true;
                }
                if let Some(s) = ast::MacroStmts::cast(n) {
                    for x in s.statements() {
                        if let ast::Stmt::ExprStmt(e) = &x {
                            self.into(&e.expr().unwrap(), &Dest::Discard);
                        } else {
                            self.problem("statement of a macro", &x);
                        }
                    }
                    if let Some(e) = s.expr() {
                        self.into(&e, dest);
                    }
                    return true;
                }
                false
            }
        }
    }

    pub fn macro_(&mut self, m: &ast::MacroCall, ty: Option<Type<'db>>) -> Val<'db> {
        let name = Self::name_of(m);
        let val = |s: String, atom: bool| Val { s, ty: ty.clone(), atom };
        let Some(n) = self.expansion(m) else {
            self.problem("macro", m);
            return val("todo()".into(), true);
        };
        match name.as_str() {
            "format" => {
                let Some(f) = self.find::<ast::FormatArgsExpr>(&n) else { return val("String.new()".into(), true) };
                let t = self.text(&f, "");
                val(if t.starts_with("f\"") { format!("String.format({t})") } else { format!("String.from({t})") }, true)
            }
            "write" | "writeln" => {
                let Some(f) = self.find::<ast::FormatArgsExpr>(&n) else {
                    self.problem("text", m);
                    return val(String::new(), true);
                };
                let call = self.find::<ast::MethodCallExpr>(&n);
                // The new line of `writeln!` is in the text already.
                let t = self.text(&f, "");
                let to = call.and_then(|c| c.receiver()).map(|r| self.expr(&r).p()).unwrap_or_default();
                let to = to.trim_start_matches("(&mut ").trim_end_matches(')').trim_start_matches('*').to_string();
                Val { s: format!("{to}.write({t})"), ty: None, atom: true }
            }
            "println" | "eprintln" | "print" => {
                let t = self.find::<ast::FormatArgsExpr>(&n).map(|f| self.text(&f, "")).unwrap_or("\"\"".into());
                self.port.uses.borrow_mut().insert("std.io".into());
                Val { s: format!("io.{name}({t})"), ty: None, atom: true }
            }
            "panic" | "unreachable" | "todo" | "unimplemented" => {
                // Only a literal can be said there, so names stay names.
                let t = self.find::<ast::FormatArgsExpr>(&n).and_then(|f| match f.template() {
                    Some(ast::Expr::Literal(l)) => match l.kind() {
                        ast::LiteralKind::String(s) => s.value().ok().map(|v| quoted(&v)),
                        _ => None,
                    },
                    _ => None,
                });
                let t = t.unwrap_or_else(|| self.find::<ast::Literal>(&n).map(|l| l.syntax().text().to_string()).unwrap_or(format!("\"{name}\"")));
                let never = self.port.sema.scope(m.syntax()).is_some().then(|| ty.clone()).flatten();
                Val { s: format!("trap({t})"), ty: never, atom: true }
            }
            "assert" => {
                let c = self.find::<ast::IfExpr>(&n).and_then(|i| i.condition());
                let c = match c {
                    Some(ast::Expr::PrefixExpr(p)) => p.expr(),
                    Some(_) => None,
                    None => self.find::<ast::Expr>(&n),
                };
                let Some(c) = c else {
                    self.problem("assert", m);
                    return val(String::new(), true);
                };
                let v = self.expr(&c);
                Val { s: format!("assert({})", v.s), ty: None, atom: true }
            }
            "assert_eq" | "assert_ne" => {
                let Some(ast::Expr::TupleExpr(t)) = self.find::<ast::MatchExpr>(&n).and_then(|m| m.expr()) else { return val(String::new(), true) };
                let v: Vec<String> = t.fields().map(|e| if let ast::Expr::RefExpr(r) = &e { self.expr(&r.expr().unwrap()).p() } else { self.expr(&e).p() }).collect();
                Val { s: format!("assert({} {} {})", v[0], if name == "assert_eq" { "==" } else { "!=" }, v[1]), ty: None, atom: true }
            }
            "matches" => {
                let Some(x) = self.find::<ast::MatchExpr>(&n) else { return val("todo()".into(), true) };
                let v = self.expr(&x.expr().unwrap());
                let arm = x.match_arm_list().unwrap().arms().next().unwrap();
                let guard = arm.guard().and_then(|g| g.condition());
                let names = arm.pat().unwrap().syntax().descendants().filter_map(ast::IdentPat::cast).any(|i| self.port.sema.resolve_bind_pat_to_const(&i).is_none());
                if guard.is_none() && !names {
                    let p = self.pat(&arm.pat().unwrap(), false);
                    if p.guards.is_empty() {
                        return val(format!("{} is {}", v.p(), p.text), false);
                    }
                }
                let out = self.fresh("fits");
                self.emit(format!("var {out}: bool = false;"));
                let (head, guards, body) = self.arm(&arm.pat().unwrap(), |s| {
                    let c = guard.as_ref().map(|g| s.expr(g).s).unwrap_or("true".into());
                    s.emit(format!("{out} = {c};"));
                });
                let g = if guards.is_empty() { String::new() } else { format!(" if {}", guards.join(" and ")) };
                self.emit(format!("match {} {{\n{head}{g} => {body}\n_ => {{\n}}\n}}", v.s));
                val(out, true)
            }
            "vec" => {
                let shown = self.show(&ty).unwrap_or("Vec[_]".into());
                if let Some(a) = self.find::<ast::ArrayExpr>(&n) {
                    let ast::Expr::ArrayExpr(a) = ast::Expr::ArrayExpr(a) else { unreachable!() };
                    if let ast::ArrayExprKind::ElementList(l) = a.kind() {
                        let parts = self.operands(&l.collect::<Vec<_>>());
                        if parts.is_empty() {
                            return val(format!("{}.new()", self.maker(&shown)), true);
                        }
                        return val(format!("{}.from([{}])", self.maker(&shown), join(&parts)), true);
                    }
                }
                if let Some(c) = self.find::<ast::CallExpr>(&n) {
                    let args = Self::arguments_of(&c);
                    if args.len() == 2 {
                        let v = self.operands(&args);
                        return val(format!("{}.filled({}, {})", self.maker(&shown), v[1].s, v[0].s), true);
                    }
                }
                val(format!("{shown}.new()"), true)
            }
            "concat" | "stringify" | "env" => match self.find::<ast::Literal>(&n) {
                Some(l) => {
                    let s = self.literal(&l, None);
                    val(s, true)
                }
                None => {
                    self.problem("macro", m);
                    val("\"\"".into(), true)
                }
            },
            "include_str" => {
                // The path is relative to the root of the crate's sources, in one piece or in several.
                let path: String = m.token_tree().into_iter().flat_map(|t| t.syntax().descendants_with_tokens()).filter_map(|t| t.into_token()).filter_map(ast::String::cast).filter_map(|s| s.value().ok().map(|v| v.to_string())).collect();
                let krate = self.port.here.borrow().replace('_', "-");
                let from = std::path::PathBuf::from(format!("../crates/opoka-{krate}/src")).join(&path);
                let to = format!("data/{}", path.trim_start_matches("../"));
                if !from.exists() {
                    self.port.problem(format!("include {path}"));
                }
                self.port.inputs.borrow_mut().insert(to.clone(), from);
                self.port.uses.borrow_mut().insert("core.build as inputs".into());
                val(format!("{}(inputs.embed({}))", self.port.library("opc.support.text_of"), quoted(&to)), true)
            }
            "cfg" => val("true".into(), true),
            _ => {
                if let Some(e) = ast::Expr::cast(n.clone()) {
                    return self.expr(&e);
                }
                if let Some(e) = ast::MacroStmts::cast(n).and_then(|s| s.expr()) {
                    return self.expr(&e);
                }
                self.problem("macro", m);
                val("todo()".into(), true)
            }
        }
    }
}

impl Val<'_> {
    fn fix(mut self, slice: bool, p: &str) -> Self {
        if slice {
            self.s = format!("{p}.to_vec()");
        }
        self
    }
}

pub fn join(v: &[Val]) -> String {
    v.iter().map(|v| v.s.clone()).collect::<Vec<_>>().join(", ")
}
