//! Patterns.
use crate::body::{escaped, Body, Val};
use ra_ap_hir::{HasVisibility, ModuleDef, PathResolution, Variant};
use ra_ap_syntax::ast::{self, AstNode, HasName, RangeItem};

/// A pattern, the conditions that it cannot say, and what is done first if it matches.
#[derive(Default)]
pub struct Pt {
    pub text: String,
    pub guards: Vec<String>,
    pub after: Vec<String>,
}

fn pt(text: impl Into<String>) -> Pt {
    Pt { text: text.into(), ..Default::default() }
}

impl<'p, 'db> Body<'p, 'db> {
    /// A constant in a pattern: its name, or its value if that is calculated.
    fn constant(&self, d: ModuleDef) -> String {
        if let ModuleDef::Const(c) = d
            && self.port.sema.source(c).is_some_and(|s| !matches!(s.value.body(), Some(ast::Expr::Literal(_))))
            && let Ok(v) = c.eval(self.port.db)
        {
            let text = v.render(self.port.db, ra_ap_hir::DisplayTarget::from_crate(self.port.db, c.module(self.port.db).krate(self.port.db).into()));
            if text.chars().all(|c| c.is_ascii_digit()) {
                return text;
            }
        }
        self.port.item(d).unwrap_or_default()
    }

    pub fn pat(&mut self, p: &ast::Pat, behind: bool) -> Pt {
        match p {
            ast::Pat::ParenPat(p) => self.pat(&p.pat().unwrap(), behind),
            ast::Pat::WildcardPat(_) => pt("_"),
            ast::Pat::RefPat(r) => self.pat(&r.pat().unwrap(), true),
            ast::Pat::LiteralPat(l) => {
                let minus = l.minus_token().is_some();
                let ty = self.port.sema.type_of_pat(p).map(|t| t.original);
                let t = self.literal(&l.literal().unwrap(), ty.as_ref());
                pt(format!("{}{t}", if minus { "-" } else { "" }))
            }
            ast::Pat::IdentPat(i) => {
                if let Some(d) = self.port.sema.resolve_bind_pat_to_const(i) {
                    return pt(match d {
                        ModuleDef::EnumVariant(v) => self.variant(v),
                        ModuleDef::Const(_) | ModuleDef::Static(_) => self.constant(d),
                        _ => {
                            self.problem("name in a pattern", p);
                            "_".into()
                        }
                    });
                }
                let raw = i.name().unwrap().text().to_string();
                if i.ref_token().is_some() {
                    self.problem("ref in a pattern", p);
                }
                let mut out = Pt::default();
                // A name that a variant of the value's type has too would be that variant.
                if let Some(ra_ap_hir::Adt::Enum(e)) = self.port.sema.type_of_binding_in_pat(i).and_then(|t| t.strip_references().as_adt())
                    && e.variants(self.port.db).iter().any(|v| crate::names::snake(v.name(self.port.db).as_str()) == raw)
                {
                    self.used.insert(raw.clone());
                }
                if i.mut_token().is_some() {
                    let first = self.fresh(&format!("{raw}_"));
                    let own = self.declare(&raw, false);
                    let ty = self.port.sema.type_of_binding_in_pat(i).and_then(|t| self.port.ty(&t)).map_or(String::new(), |t| format!(": {t}"));
                    out.after.push(format!("var {own}{ty} = {}{first};", if behind { "*" } else { "" }));
                    out.text = first;
                } else {
                    out.text = self.declare(&raw, behind);
                }
                if let Some(sub) = i.pat() {
                    // `x @ p` is `x` with a question.
                    let s = self.pat(&sub, behind);
                    if !s.after.is_empty() {
                        self.problem("names behind @", p);
                    }
                    out.guards.push(format!("{} is {}", out.text, s.text));
                    out.guards.extend(s.guards);
                }
                out
            }
            ast::Pat::TuplePat(t) => {
                let fields: Vec<ast::Pat> = t.fields().collect();
                let count = self.port.sema.type_of_pat(p).map(|t| t.original.strip_references()).map_or(fields.len(), |t| t.tuple_fields(self.port.db).len());
                let parts = self.several(&fields, count, behind);
                Pt { text: format!("({})", parts.text), ..parts }
            }
            ast::Pat::TupleStructPat(t) => {
                let fields: Vec<ast::Pat> = t.fields().collect();
                match self.port.sema.resolve_path(&t.path().unwrap()) {
                    Some(PathResolution::Def(ModuleDef::EnumVariant(v))) => {
                        let name = self.variant(v);
                        let count = v.fields(self.port.db).len();
                        let parts = self.several(&fields, count, behind);
                        Pt { text: format!("{name}({})", parts.text), ..parts }
                    }
                    Some(PathResolution::Def(ModuleDef::Adt(a))) => {
                        let name = self.port.item(a).or_else(|| self.port.known(a.name(self.port.db).as_str())).unwrap_or_default();
                        let mut out = Pt::default();
                        let mut all = Vec::new();
                        for (i, f) in fields.iter().enumerate() {
                            let s = self.pat(f, behind);
                            all.push(format!("n{i}: {}", s.text));
                            out.guards.extend(s.guards);
                            out.after.extend(s.after);
                        }
                        out.text = format!("{name}({})", all.join(", "));
                        out
                    }
                    _ => {
                        self.problem("pattern", p);
                        pt("_")
                    }
                }
            }
            ast::Pat::RecordPat(r) => {
                let (name, v): (String, Variant) = match self.port.sema.resolve_path(&r.path().unwrap()) {
                    Some(PathResolution::Def(ModuleDef::EnumVariant(v))) => (self.variant(v), v.into()),
                    Some(PathResolution::Def(ModuleDef::Adt(ra_ap_hir::Adt::Struct(s)))) => (self.port.item(s).unwrap_or_default(), s.into()),
                    Some(PathResolution::SelfType(i)) if i.self_ty(self.port.db).as_adt().is_some() => {
                        let Some(ra_ap_hir::Adt::Struct(s)) = i.self_ty(self.port.db).as_adt() else { unreachable!() };
                        (self.port.item(s).unwrap_or_default(), s.into())
                    }
                    _ => {
                        self.problem("pattern", p);
                        return pt("_");
                    }
                };
                let list = r.record_pat_field_list().unwrap();
                let mut out = Pt::default();
                let mut given = Vec::new();
                for f in list.fields() {
                    let own = f.field_name().map(|n| crate::names::word(&n.text())).unwrap_or_default();
                    let s = self.pat(&f.pat().unwrap(), behind);
                    given.push((own, s.text));
                    out.guards.extend(s.guards);
                    out.after.extend(s.after);
                }
                let fields = v.fields(self.port.db);
                let mut parts: Vec<String> = fields.iter().filter_map(|f| {
                    let n = self.port.field(*f);
                    given.iter().find(|g| g.0 == n).map(|g| if g.0 == g.1 { n.clone() } else { format!("{n}: {}", g.1) })
                }).collect();
                if parts.len() < fields.len() {
                    parts.push("..".into());
                }
                let _ = fields.first().map(|f| f.visibility(self.port.db));
                out.text = if parts.is_empty() { name } else { format!("{name}({})", parts.join(", ")) };
                out
            }
            ast::Pat::PathPat(q) => match self.port.sema.resolve_path(&q.path().unwrap()) {
                Some(PathResolution::Def(ModuleDef::EnumVariant(v))) => pt(self.variant(v)),
                Some(PathResolution::Def(d @ ModuleDef::Const(_))) => match self.port.item(d) {
                    Some(_) => pt(self.constant(d)),
                    None => {
                        let path = q.path().unwrap();
                        let owner = path.qualifier().map(|q| self.owner(&q)).unwrap_or_default();
                        pt(format!("{owner}.{}", path.segment().unwrap().syntax().text()))
                    }
                },
                _ => {
                    self.problem("pattern", p);
                    pt("_")
                }
            },
            ast::Pat::OrPat(o) => {
                let mut out = Pt::default();
                let mut all = Vec::new();
                for x in o.pats() {
                    let s = self.pat(&x, behind);
                    if !s.guards.is_empty() {
                        self.problem("condition in |", p);
                    }
                    all.push(s.text);
                    if out.after.is_empty() {
                        out.after = s.after;
                    }
                }
                out.text = all.join(" | ");
                out
            }
            ast::Pat::RangePat(r) => {
                let end = |s: &mut Self, p: Option<ast::Pat>| p.map(|p| s.pat(&p, false).text);
                let (lo, hi) = (end(self, r.start()), end(self, r.end()));
                let closed = r.syntax().children_with_tokens().any(|t| t.kind() == ra_ap_syntax::SyntaxKind::DOT2EQ);
                match (lo, hi) {
                    (Some(a), Some(b)) => pt(format!("{a}{}{b}", if closed { "..=" } else { ".." })),
                    (Some(a), None) => {
                        let x = self.fresh("x");
                        Pt { text: x.clone(), guards: vec![format!("{x} >= {a}")], after: vec![] }
                    }
                    (None, Some(b)) => {
                        let x = self.fresh("x");
                        Pt { text: x.clone(), guards: vec![format!("{x} {} {b}", if closed { "<=" } else { "<" })], after: vec![] }
                    }
                    _ => pt("_"),
                }
            }
            ast::Pat::SlicePat(s) => self.slice(s, behind),
            ast::Pat::MacroPat(m) => {
                self.problem("macro in a pattern", m);
                pt("_")
            }
            ast::Pat::RestPat(_) => pt(".."),
            other => {
                self.problem("pattern", other);
                pt("_")
            }
        }
    }

    /// Patterns next to each other. `..` stands for all that are not there.
    fn several(&mut self, fields: &[ast::Pat], count: usize, behind: bool) -> Pt {
        let mut out = Pt::default();
        let mut parts = Vec::new();
        for f in fields {
            if matches!(f, ast::Pat::RestPat(_)) {
                for _ in fields.len()..count + 1 {
                    parts.push("_".to_string());
                }
                continue;
            }
            let s = self.pat(f, behind);
            parts.push(s.text);
            out.guards.extend(s.guards);
            out.after.extend(s.after);
        }
        out.text = parts.join(", ");
        out
    }

    /// `[a, b, ..]`: a name for the whole, and questions about its length and its elements.
    fn slice(&mut self, s: &ast::SlicePat, _behind: bool) -> Pt {
        let whole = self.fresh("list");
        let pats: Vec<ast::Pat> = s.pats().collect();
        let rest = pats.iter().position(|p| matches!(p, ast::Pat::RestPat(_)) || matches!(p, ast::Pat::IdentPat(i) if matches!(i.pat(), Some(ast::Pat::RestPat(_)))));
        let mut out = pt(whole.clone());
        let n = pats.len();
        let of = self.port.sema.type_of_pat(&ast::Pat::SlicePat(s.clone())).map(|t| t.original.strip_references());
        // An array has the length that its type says.
        let sized = of.as_ref().is_some_and(|t| t.is_array());
        let element = of.as_ref().and_then(|t| t.as_array(self.port.db).map(|t| t.0).or_else(|| t.as_slice())).and_then(|t| self.port.ty(&t));
        match rest {
            _ if sized => {}
            None => out.guards.push(format!("{whole}.len() == {n}")),
            Some(_) if n > 1 => out.guards.push(format!("{whole}.len() >= {}", n - 1)),
            Some(_) => {}
        }
        let owned = self.port.sema.type_of_pat(&ast::Pat::SlicePat(s.clone())).is_some_and(|t| t.original.is_array());
        for (i, p) in pats.iter().enumerate() {
            let at = match rest {
                Some(r) if i > r => format!("{whole}[{whole}.len() - {}]", n - i),
                _ => format!("{whole}[{i}]"),
            };
            match p {
                ast::Pat::RestPat(_) | ast::Pat::WildcardPat(_) => {}
                ast::Pat::IdentPat(x) if matches!(x.pat(), Some(ast::Pat::RestPat(_))) => {
                    let own = self.declare(&x.name().unwrap().text(), false);
                    out.after.push(format!("let {own} = {whole}[{i}..{whole}.len() - {}];", n - 1 - i));
                }
                ast::Pat::IdentPat(x) if x.pat().is_none() && self.port.sema.resolve_bind_pat_to_const(x).is_none() => {
                    let own = self.declare(&x.name().unwrap().text(), false);
                    let bound = self.port.sema.type_of_binding_in_pat(x);
                    let lent = if sized { bound.is_some_and(|t| t.is_reference() && self.port.ty(&t) != element) } else { !owned && bound.is_none_or(|t| t.is_reference()) };
                    out.after.push(format!("let {own} = {}{at};", if lent { "&" } else { "" }));
                }
                p => {
                    // `is` gives no names. They are taken out once more in the arm.
                    let had: std::collections::HashSet<String> = self.scopes.iter().map(|x| x.1.name.clone()).collect();
                    let s = self.pat(p, false);
                    let names: Vec<String> = self.scopes.iter().map(|x| x.1.name.clone()).filter(|n| !had.contains(n)).collect();
                    let each = |t: &str, f: &dyn Fn(&str) -> String| {
                        let mut out = String::new();
                        let mut w = String::new();
                        for c in t.chars().chain([' ']) {
                            if c.is_alphanumeric() || c == '_' { w.push(c) } else {
                                out += &if names.contains(&w) { f(&w) } else { w.clone() };
                                w.clear();
                                out.push(c);
                            }
                        }
                        out.trim_end().to_string()
                    };
                    let open = each(&s.text, &|_| "_".into());
                    // A struct of which nothing is asked is always one.
                    let always = !open.replace("..", "").contains('.') && open.split_once('(').is_some_and(|(_, x)| x.trim_end_matches(')').split(", ").all(|f| f == "_" || f == ".." || f.ends_with(": _")));
                    let asks = open.contains(|c: char| c.is_alphanumeric()) && !always;
                    if asks {
                        out.guards.push(format!("{at} is {open}"));
                    }
                    if !names.is_empty() {
                        let inner = each(&s.text, &|w| format!("{w}_in"));
                        // Rust copies what is not lent.
                        let copied: Vec<String> = p.syntax().descendants().filter_map(ast::IdentPat::cast).filter(|i| self.port.sema.type_of_binding_in_pat(i).is_some_and(|t| !t.is_reference())).filter_map(|i| self.local(&i.name()?.text()).map(|l| l.name.clone())).collect();
                        let given: Vec<String> = names.iter().map(|n| format!("{}{n}_in", if !owned && copied.contains(n) { "*" } else { "" })).collect();
                        let list = |v: &[String]| if v.len() == 1 { v[0].clone() } else { format!("({})", v.join(", ")) };
                        let rest = if asks { "\n_ => trap(\"it was asked before\")," } else { "" };
                        out.after.push(format!("let {} = match {}{at} {{\n{inner} => {},{rest}\n}};", list(&names), if owned { "" } else { "&" }, list(&given)));
                    }
                    out.guards.extend(s.guards);
                    out.after.extend(s.after);
                }
            }
        }
        out
    }

    /// `let PATTERN = value`, where the pattern matches everything.
    pub fn take_apart(&mut self, p: &ast::Pat, value: &str) {
        self.take_typed(p, value, String::new())
    }
    /// The same, with a type for a value that does not say its own.
    pub fn take_typed(&mut self, p: &ast::Pat, value: &str, ty: String) {
        // A borrow of something that has just been made: that needs a name.
        if let Some(inner) = value.strip_prefix('&').filter(|v| v.contains('(') && !v.starts_with("mut ") && !v.starts_with('*') && !v.starts_with('&') && v.ends_with(')')) {
            let own = self.fresh("kept");
            self.emit(format!("let {own} = {inner};"));
            return self.take_typed(p, &format!("&{own}"), ty);
        }
        match p {
            ast::Pat::ParenPat(p) => return self.take_typed(&p.pat().unwrap(), value, ty),
            ast::Pat::WildcardPat(_) => return,
            ast::Pat::IdentPat(i) if i.pat().is_none() && self.port.sema.resolve_bind_pat_to_const(i).is_none() => {
                let ty = self.port.sema.type_of_binding_in_pat(i).and_then(|t| self.port.ty(&t)).map_or(String::new(), |t| self.annotation(&t, value));
                let own = self.declare(&i.name().unwrap().text(), false);
                let word = if i.mut_token().is_some() { "var" } else { "let" };
                return self.emit(format!("{word} {own}{ty} = {value};"));
            }
            _ => {}
        }
        self.pattern = Some(Default::default());
        let s = self.pat(p, false);
        self.pattern = None;
        if !s.guards.is_empty() {
            self.problem("let with a condition", p);
        }
        if !s.text.contains(|c: char| c.is_alphanumeric()) {
            return self.emit(format!("let _ = {value};"));
        }
        self.emit(format!("let {}{ty} = {value};", s.text));
        for a in s.after {
            self.emit(a);
        }
    }

    /// The parts of a text with places in it, as an f-string.
    pub fn text(&mut self, f: &ast::FormatArgsExpr, end: &str) -> String {
        let Some(ast::Expr::Literal(l)) = f.template() else {
            self.problem("text of a macro", f);
            return "\"\"".into();
        };
        let ast::LiteralKind::String(s) = l.kind() else { return "\"\"".into() };
        let template = s.value().map(|v| v.to_string()).unwrap_or_default() + end;
        let args: Vec<ast::FormatArgsArg> = f.args().collect();
        let exprs: Vec<ast::Expr> = args.iter().map(|a| a.expr().unwrap()).collect();
        // Those that stand in a place, in this order.
        let mut values: Vec<Val<'db>> = Vec::new();
        for e in &exprs {
            let v = self.expr(e);
            values.push(v);
        }
        let named = |n: &str| args.iter().position(|a| HasName::name(a).is_some_and(|x| x.text() == n));
        let (mut out, mut rest, mut next, mut places) = (String::new(), template.as_str(), 0, false);
        while let Some(at) = rest.find(['{', '}']) {
            out += &escaped(&rest[..at]);
            let here = &rest[at..];
            if here.starts_with("{{") || here.starts_with("}}") {
                out += &here[..2];
                rest = &here[2..];
                continue;
            }
            let stop = here.find('}').unwrap();
            let (name, spec) = here[1..stop].split_once(':').unwrap_or((&here[1..stop], ""));
            let v = if name.is_empty() {
                next += 1;
                values[next - 1].clone()
            } else if let Ok(k) = name.parse::<usize>() {
                values[k].clone()
            } else if let Some(k) = named(name) {
                values[k].clone()
            } else {
                match self.local(name) {
                    Some(l) => Val { s: l.name.clone(), ty: if name == "self" { self.me.clone() } else { self.type_in(f, name) }, atom: true },
                    None if name == "self" => Val { s: "self".into(), ty: self.me.clone(), atom: true },
                    None if let Some(c) = self.constant_in(f, name) => Val { s: c, ty: None, atom: true },
                    None => {
                        self.problem(&format!("name {name} in a text"), f);
                        Val { s: "\"\"".into(), ty: None, atom: true }
                    }
                }
            };
            out += &self.place(v, spec);
            places = true;
            rest = &here[stop + 1..];
        }
        out += &escaped(rest);
        if places { format!("f\"{out}\"") } else { format!("\"{}\"", out.replace("{{", "{").replace("}}", "}")) }
    }
    fn constant_in(&self, f: &ast::FormatArgsExpr, name: &str) -> Option<String> {
        let mut found = None;
        self.port.sema.scope(f.syntax())?.process_all_names(&mut |n, d| {
            if let ra_ap_hir::ScopeDef::ModuleDef(d @ (ra_ap_hir::ModuleDef::Const(_) | ra_ap_hir::ModuleDef::Static(_))) = d
                && n.as_str() == name
            {
                found = self.port.item(d);
            }
        });
        found
    }
    fn type_in(&self, f: &ast::FormatArgsExpr, name: &str) -> Option<ra_ap_hir::Type<'db>> {
        // The variable that has this name where the text stands.
        let scope = self.port.sema.scope(f.syntax())?;
        let mut found = None;
        scope.process_all_names(&mut |n, d| {
            if let ra_ap_hir::ScopeDef::Local(l) = d
                && n.as_str() == name && found.is_none()
            {
                found = Some(l.ty(self.port.db));
            }
        });
        found
    }
    pub fn place(&mut self, v: Val<'db>, spec: &str) -> String {
        let mut v = v;
        let debug = spec.ends_with('?');
        let spec = spec.trim_end_matches('?');
        if debug {
            let t = v.ty.as_ref().map(|t| t.strip_references());
            if t.as_ref().is_some_and(|t| t.is_str() || self.is_string(t)) {
                let x = self.as_text(v);
                self.port.library("opc.support.quoted");
                v = Val { s: format!("support.quoted({})", x.s), ty: None, atom: true };
            } else if t.as_ref().is_some_and(|t| t.is_float()) {
                let small = t.as_ref().and_then(|t| self.port.ty(t)).as_deref() == Some("f32");
                let f = self.port.library(if small { "opc.support.float_text_f32" } else { "opc.support.float_text" });
                let x = self.plain(v);
                v = Val { s: format!("{f}({})", x.s), ty: None, atom: true };
            } else if t.as_ref().is_some_and(|t| t.is_char()) {
                self.port.library("opc.support.quoted_char");
                let x = self.plain(v);
                v = Val { s: format!("support.quoted_char({})", x.s), ty: None, atom: true };
            }
        }
        // What a box holds is shown as if it were not in one.
        let held = v.ty.clone().map(|mut t| {
            while matches!(self.kind(&t).as_str(), "Box" | "Rc" | "Arc") && let Some(i) = t.strip_references().as_adt_with_args().and_then(|a| a.1.first().cloned().flatten()) {
                t = i;
            }
            t
        });
        if held.as_ref().is_some_and(|t| self.kind(t) == "ours") {
            if debug && !held.as_ref().and_then(|t| t.strip_references().as_adt()).is_some_and(|a| self.port.is_choice(a)) {
                self.port.problem(format!("for debugging: {}", v.ty.as_ref().and_then(|t| self.port.ty(t)).unwrap_or_default()));
            }
            let p = v.s.trim_start_matches(['*', '&']).to_string();
            let p = if p.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.')) { p } else { v.p() };
            v = Val { s: format!("{p}.shown()"), ty: None, atom: true };
        }
        if v.s.starts_with('&') {
            v.s = v.s[1..].trim_start_matches("mut ").to_string();
            v.ty = None;
        }
        if v.s.contains(['{', '}', '\n']) || v.s.contains("f\"") {
            v = self.stash(&v, "shown");
        }
        let spec = match spec {
            "" => String::new(),
            "#x" => {
                return format!("0x{{{}:x}}", v.s);
            }
            // Signs and capital digits are added to the text.
            "+" => {
                let v = self.plain(v);
                let own = self.stash(&Val { s: format!("{}({})", self.port.library("opc.support.with_sign"), v.s), ty: None, atom: true }, "shown");
                return format!("{{{}}}", own.s);
            }
            s if s.ends_with('X') => {
                let own = self.stash(&Val { s: format!("String.format(f\"{{{}:{}x}}\").to_ascii_uppercase()", v.s, &s[..s.len() - 1]), ty: None, atom: true }, "shown");
                return format!("{{{}}}", own.s);
            }
            s if s.contains('$') || s.contains('<') || s.contains('>') || s.contains('+') || s.contains('X') => {
                self.port.problem(format!("format {s}"));
                String::new()
            }
            s => format!(":{s}"),
        };
        format!("{{{}{spec}}}", v.s)
    }
}
