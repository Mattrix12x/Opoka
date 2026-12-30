//! Bodies of functions. What is an expression in Rust and a statement in Opoka is written before the statement that needs it.
use crate::names::word;
use crate::Port;
use ra_ap_hir::{HasCrate, ModuleDef, PathResolution, Type, Variant};
use ra_ap_syntax::ast::{self, AstNode, AstToken, BinaryOp, HasArgList, HasGenericArgs, HasLoopBody, HasName, RangeItem, UnaryOp};
use std::collections::{HashMap, HashSet};

/// An expression, as text.
#[derive(Clone)]
pub struct Val<'db> {
    pub s: String,
    pub ty: Option<Type<'db>>,
    /// Whether it can stand anywhere without parentheses.
    pub atom: bool,
}

impl Val<'_> {
    pub fn p(&self) -> String {
        if self.atom { self.s.clone() } else { format!("({})", self.s) }
    }
}

/// Where a value goes.
#[derive(Clone, Debug)]
pub enum Dest {
    Discard,
    Var(String),
    Return,
}

#[derive(Clone)]
pub struct Local {
    pub name: String,
    /// Here it is a borrow of what it is in Rust.
    pub behind: bool,
    /// What the function gets first that was a closure: what the closure had captured, and the names in that.
    pub given: Vec<(String, String)>,
    /// The parameters for that: the type, whether something can be stored in it, and whether it and what is behind it borrow.
    pub takes: Vec<(String, bool, bool, bool)>,
}

impl Local {
    pub fn new(name: String, behind: bool) -> Local {
        Local { name, behind, given: Vec::new(), takes: Vec::new() }
    }
}

pub struct Loop {
    /// Its name in Rust, if it has one.
    pub of: Option<String>,
    pub label: String,
    /// Whether somebody leaves it by its name.
    pub used: bool,
    /// It is only there to be left.
    pub wrapper: bool,
    pub dest: Dest,
}

/// How a `return` is written.
#[derive(Clone)]
pub enum Leave {
    Function,
    /// Out of what was a closure: the value goes there, and the loop with this label ends.
    Label(Dest, String),
}

pub struct Body<'p, 'db> {
    pub port: &'p Port<'db>,
    pub out: Vec<String>,
    pub scopes: Vec<(String, Local)>,
    pub used: HashSet<String>,
    pub loops: Vec<Loop>,
    pub leave: Leave,
    pub ret: Option<Type<'db>>,
    pub constant: bool,
    /// The function writes text, and gives nothing.
    pub is_text: bool,
    pub collects: bool,
    pub changing_self: bool,
    /// Names in the pattern that is read, for `|`.
    pub pattern: Option<HashMap<String, String>>,
    /// Parameters that were iterators, and are lists here.
    pub lists: Vec<String>,
    /// The type of the result as it is written, which says what is `static`.
    pub gives: Option<String>,
    /// What an `impl Iterator` gives that is the result.
    pub item: Option<String>,
    /// Fields that a closure has by themselves, by how they are written in Rust.
    pub aliases: Vec<(String, Local)>,
    /// Types that are declared where the values around go.
    pub expected: Vec<String>,
    /// The types that variables have been given, by their names here.
    pub types: HashMap<String, String>,
    /// The type of `self`.
    pub me: Option<Type<'db>>,
    /// Values that have a name already, by the calls that made them.
    pub held: Vec<(ra_ap_syntax::SyntaxNode, Val<'db>)>,
    /// What the callables among the parameters take and give.
    pub callables: HashMap<String, String>,
}

/// A type without what it says about how long borrows last.
pub fn loose(t: &str) -> String {
    t.replace("static ", "").replace("&&", "& &").replace("&&", "& &")
}

pub fn borrows(t: &str) -> bool {
    t.contains('&') || t.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| matches!(w, "str" | "Span" | "SpanMut"))
}

/// What several ways to a value say together: only what is `static` in all of them is.
fn agreed(all: Vec<Option<String>>) -> Option<String> {
    let mut all = all.into_iter();
    let first = all.next()??;
    for x in all {
        let x = x?;
        if x != first {
            // Part by part, if it is a tuple of two or more.
            let split = |t: &str| t.strip_prefix('(').and_then(|t| t.strip_suffix(')')).map(|t| t.split(", ").map(String::from).collect::<Vec<_>>());
            let (Some(a), Some(b)) = (split(&first), split(&x)) else { return None };
            if a.len() != b.len() || a.iter().zip(&b).any(|(a, b)| loose(a) != loose(b)) {
                return None;
            }
            let parts: Vec<String> = a.into_iter().zip(b).map(|(a, b)| if a == b { a } else { loose(&a) }).collect();
            return Some(format!("({})", parts.join(", ")));
        }
    }
    Some(first)
}

/// The part of a type that is this one, with what the type says about it.
fn part_of(whole: &str, part: &str) -> Option<String> {
    let edge = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    (0..whole.len()).filter(|i| whole.is_char_boundary(*i) && edge(whole[..*i].chars().last())).find_map(|i| {
        let mut end = None;
        for (k, c) in whole[i..].char_indices() {
            let text = &whole[i..i + k + c.len_utf8()];
            if text.len() >= part.len() && loose(text) == part {
                end = Some(text);
                break;
            }
        }
        end.filter(|t| edge(whole[i + t.len()..].chars().next()) && t.contains("static ")).map(str::to_string)
    })
}

/// A type whose borrows are all there for ever.
pub fn lasting(t: &str) -> String {
    let mut out = String::new();
    let b: Vec<char> = loose(t).chars().collect();
    let text: String = b.iter().collect();
    for (i, c) in text.char_indices() {
        let starts = i == 0 || !text[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let rest = &text[i..];
        let word = |w: &str| rest.starts_with(w) && !rest[w.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_');
        if starts && (word("str") || rest.starts_with("Span[")) || c == '&' {
            out += "static ";
        }
        out.push(c);
    }
    out
}

impl<'p, 'db> Body<'p, 'db> {
    pub fn new(port: &'p Port<'db>) -> Self {
        Body { port, out: Vec::new(), scopes: Vec::new(), used: HashSet::new(), loops: Vec::new(), leave: Leave::Function, ret: None, constant: false, is_text: false, collects: false, changing_self: false, pattern: None, lists: Vec::new(), gives: None, item: None, aliases: Vec::new(), expected: Vec::new(), types: HashMap::new(), me: None, callables: HashMap::new(), held: Vec::new() }
    }
    pub fn problem(&self, what: &str, n: &impl AstNode) {
        let t = n.syntax().text().to_string();
        let line: String = t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(110).collect();
        self.port.problem(format!("{what}: {line}"));
    }
    pub fn emit(&mut self, s: impl Into<String>) {
        self.out.push(s.into());
    }
    /// A name that nothing in this function has.
    pub fn fresh(&mut self, base: &str) -> String {
        let base = word(base);
        let base = if base.chars().next().is_some_and(|c| c.is_ascii_uppercase()) { base.to_lowercase() } else { base };
        let mut name = base.clone();
        let mut n = 2;
        while self.port.names.all.contains(&name) || !self.used.insert(name.clone()) {
            name = format!("{base}{n}");
            n += 1;
        }
        name
    }
    pub fn declare(&mut self, name: &str, behind: bool) -> String {
        if let Some(p) = &self.pattern
            && let Some(own) = p.get(name)
        {
            return own.clone();
        }
        let own = self.fresh(name);
        if let Some(p) = &mut self.pattern {
            p.insert(name.to_string(), own.clone());
        }
        self.scopes.push((name.to_string(), Local::new(own.clone(), behind)));
        own
    }
    pub fn local(&self, name: &str) -> Option<&Local> {
        self.scopes.iter().rev().find(|x| x.0 == name).map(|x| &x.1)
    }
    /// What `f` writes, as statements of its own.
    pub fn inside<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> (T, Vec<String>) {
        let out = std::mem::take(&mut self.out);
        let scopes = self.scopes.len();
        let t = f(self);
        self.scopes.truncate(scopes);
        (t, std::mem::replace(&mut self.out, out))
    }
    /// A type that was inferred, with what is `static` in it if the place where its values go says that.
    pub fn as_declared(&self, t: String) -> String {
        if !borrows(&t) {
            return t;
        }
        let own = loose(&t);
        let places = || self.expected.iter().rev().chain(&self.gives);
        if let Some(e) = places().find(|e| loose(e) == own) {
            return e.clone();
        }
        // It may be a part of what is wanted.
        if own == "str" || own.starts_with("Span[") {
            return t;
        }
        if !own.starts_with('&')
            && let Some(p) = places().find_map(|e| part_of(e, &own))
        {
            return p;
        }
        if let Some(inner) = t.strip_prefix('&').filter(|x| !x.starts_with("mut ") && !x.starts_with(' ')) {
            return format!("&{}", self.as_declared(inner.to_string()));
        }
        // Or something is wanted that is made of the same.
        for head in ["Option[", "Vec["] {
            if let Some(inner) = t.strip_prefix(head).and_then(|x| x.strip_suffix(']')) {
                return format!("{head}{}]", self.as_declared(inner.to_string()));
            }
        }
        t
    }
    /// The type of an expression as declarations say it, which know what is `static`. None if they say nothing.
    pub fn declared(&self, e: &ast::Expr) -> Option<String> {
        let ours = |f: ra_ap_hir::Function| -> Option<String> {
            let node = self.port.sema.source(f)?.value;
            if !self.port.is_written(f) {
                return None;
            }
            node.ret_type()?.ty().map(|t| self.port.written(&t))
        };
        match e {
            ast::Expr::ParenExpr(p) => self.declared(&p.expr()?),
            ast::Expr::Literal(l) => matches!(l.kind(), ast::LiteralKind::String(_)).then(|| "static str".into()),
            ast::Expr::FieldExpr(f) => match self.port.sema.resolve_field(f)?.either(Some, |_| None) {
                Some(x) => self.port.field_type(x),
                None => None,
            },
            ast::Expr::PathExpr(p) => {
                let path = p.path()?;
                if let Some(l) = self.local(&path.syntax().text().to_string()) {
                    return self.types.get(&l.name).filter(|_| !l.behind).cloned();
                }
                match self.port.sema.resolve_path(&path)? {
                    PathResolution::Def(ModuleDef::Const(c)) => self.port.sema.source(c)?.value.ty().map(|t| self.port.lasting_type(&t)),
                    PathResolution::Def(ModuleDef::Static(c)) => self.port.sema.source(c)?.value.ty().map(|t| self.port.lasting_type(&t)),
                    _ => None,
                }
            }
            ast::Expr::MethodCallExpr(m) => match m.name_ref()?.text().to_string().as_str() {
                // What a closure makes of what is in an `Option`.
                "map" if self.type_of(e).is_some_and(|t| self.kind(&t) == "Option") => match m.arg_list()?.args().next()? {
                    ast::Expr::ClosureExpr(c) => Some(format!("Option[{}]", self.declared(&c.body()?)?)),
                    _ => None,
                },
                _ => ours(self.port.sema.resolve_method_call(m)?),
            },
            ast::Expr::CallExpr(c) => {
                let ast::Expr::PathExpr(p) = c.expr()? else { return None };
                match self.port.sema.resolve_path(&p.path()?)? {
                    PathResolution::Def(ModuleDef::Function(f)) => ours(f),
                    PathResolution::Def(ModuleDef::EnumVariant(v)) if v.name(self.port.db).as_str() == "Some" => Some(format!("Option[{}]", self.declared(&c.arg_list()?.args().next()?)?)),
                    _ => None,
                }
            }
            ast::Expr::TupleExpr(t) => {
                let parts: Vec<String> = t.fields().map(|f| self.declared(&f).or_else(|| self.type_of(&f).and_then(|t| self.port.ty(&t)))).collect::<Option<_>>()?;
                Some(format!("({})", parts.join(", ")))
            }
            ast::Expr::RefExpr(r) => match r.expr()? {
                ast::Expr::ArrayExpr(a) if self.is_fixed(&ast::Expr::ArrayExpr(a.clone())) => {
                    let t = self.type_of(&ast::Expr::ArrayExpr(a))?.as_array(self.port.db)?.0;
                    Some(lasting(&format!("Span[{}]", self.port.ty(&t)?)))
                }
                _ => None,
            },
            ast::Expr::BlockExpr(b) => self.declared(&b.stmt_list()?.tail_expr()?),
            ast::Expr::IfExpr(i) => {
                let a = self.declared(&ast::Expr::BlockExpr(i.then_branch()?));
                let b = match i.else_branch()? {
                    ast::ElseBranch::Block(b) => self.declared(&ast::Expr::BlockExpr(b)),
                    ast::ElseBranch::IfExpr(i) => self.declared(&ast::Expr::IfExpr(i)),
                };
                agreed(vec![a, b])
            }
            ast::Expr::MatchExpr(m) => {
                let all: Vec<Option<String>> = m.match_arm_list()?.arms().filter_map(|a| a.expr()).filter(|e| !self.type_of(e).is_some_and(|t| t.is_never()) && e.syntax().text() != "None").map(|e| self.declared(&e)).collect();
                agreed(all)
            }
            _ => None,
        }
    }
    /// A type that was inferred for an expression, with what its declarations say.
    pub fn says(&self, e: &ast::Expr, t: String) -> String {
        if !borrows(&t) {
            return t;
        }
        match self.declared(e) {
            Some(d) if loose(&d) == loose(&t) && d.contains("static ") => d,
            _ => self.as_declared(t),
        }
    }

    /// The type of a variable, unless its value says it better: what was inferred does not know what is `static`.
    pub fn annotation(&self, t: &str, value: &str) -> String {
        // What an iterator is, nobody has to say.
        if ["IntoIter[", "Items[", "Peekable[", "Chars", "CharIndices"].iter().any(|x| t.starts_with(x)) && !value.is_empty() {
            return String::new();
        }
        let vague = value.contains("[].span()") || ["Option.", "Result.", "[", "(", "Vec.", "HashMap.", "HashSet.", "BTreeMap.", "BTreeSet.", "VecDeque.", "Rc.", "RefCell.", "OnceCell.", "Cell.", "Box."].iter().any(|x| value.starts_with(x)) || value.is_empty() || value.ends_with(".collect()");
        // What literals say themselves is better, unless there are numbers.
        let numbers = t.split(|c: char| !c.is_alphanumeric()).any(|w| matches!(w, "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "f32" | "f64"));
        let vague = vague && !(value.starts_with(['[', '(']) && !numbers && value != "[]");
        let vague = vague || ["Vec.new()", "HashMap.new()", "HashSet.new()", "BTreeMap.new()", "BTreeSet.new()"].iter().any(|x| value.contains(&format!(" {x}")) || value.contains(&format!("({x}")));
        if borrows(t) && !vague { String::new() } else { format!(": {}", self.as_declared(t.to_string())) }
    }

    pub fn block(&mut self, f: impl FnOnce(&mut Self)) -> String {
        let (_, lines) = self.inside(f);
        format!("{{\n{}\n}}", lines.join("\n"))
    }
    /// A value in a variable of its own.
    pub fn stash(&mut self, v: &Val<'db>, base: &str) -> Val<'db> {
        let name = self.fresh(base);
        let ty = v.ty.as_ref().and_then(|t| self.port.ty(t)).map_or(String::new(), |t| self.annotation(&t, &v.s));
        self.emit(format!("let {name}{ty} = {};", v.s));
        Val { s: name, ty: v.ty.clone(), atom: true }
    }

    // ---- functions ----

    pub fn parameter(&mut self, pat: &ast::Pat, text: &str, i: usize, start: &mut Vec<String>) -> String {
        match pat {
            ast::Pat::IdentPat(p) if p.pat().is_none() => {
                let raw = p.name().unwrap().text().to_string();
                // A view that a closure changes has to be a variable.
                let shared = text.starts_with("SpanMut[") && pat.syntax().ancestors().find_map(ast::Fn::cast).is_some_and(|f| f.syntax().descendants().any(|d| ast::ClosureExpr::can_cast(d.kind())));
                if p.mut_token().is_some() || shared {
                    let own = self.fresh(&format!("{raw}_"));
                    let name = self.declare(&raw, false);
                    start.push(format!("var {name}: {text} = {own};"));
                    own
                } else {
                    self.declare(&raw, false)
                }
            }
            ast::Pat::WildcardPat(_) => self.fresh(&format!("unused{i}")),
            ast::Pat::RefPat(_) if {
                let mut p = pat.clone();
                while let ast::Pat::RefPat(r) = &p {
                    p = r.pat().unwrap();
                }
                matches!(p, ast::Pat::IdentPat(ref i) if i.pat().is_none())
            } => {
                let (mut p, mut depth) = (pat.clone(), 0);
                while let ast::Pat::RefPat(r) = &p {
                    p = r.pat().unwrap();
                    depth += 1;
                }
                let ast::Pat::IdentPat(x) = p else { unreachable!() };
                let raw = x.name().unwrap().text().to_string();
                let own = self.fresh(&format!("{raw}_"));
                let name = self.declare(&raw, false);
                start.push(format!("let {name} = {}{own};", "*".repeat(depth)));
                own
            }
            other => {
                let own = self.fresh(&format!("p{i}"));
                let (_, lines) = {
                    let out = std::mem::take(&mut self.out);
                    self.take_apart(other, &own);
                    ((), std::mem::replace(&mut self.out, out))
                };
                start.extend(lines);
                own
            }
        }
    }

    pub fn function(&mut self, body: &ast::BlockExpr, start: Vec<String>) -> String {
        self.out.extend(start);
        if self.changing_self {
            let name = self.fresh("me");
            self.emit(format!("var {name} = self;"));
            self.scopes.push(("self".into(), Local::new(name, false)));
        }
        let unit = self.is_text || self.ret.as_ref().is_none_or(|t| t.is_unit());
        self.statements(body, &if unit { Dest::Discard } else { Dest::Return });
        self.out.join("\n") + "\n"
    }

    /// The statements of a block, whose value goes to `dest`.
    pub fn statements(&mut self, b: &ast::BlockExpr, dest: &Dest) {
        let Some(list) = b.stmt_list() else { return };
        for s in list.statements() {
            self.statement(&s);
        }
        if let Some(t) = list.tail_expr() {
            self.into(&t, dest);
        }
    }

    fn statement(&mut self, s: &ast::Stmt) {
        match s {
            ast::Stmt::ExprStmt(e) => {
                if let Some(e) = e.expr() {
                    self.into(&e, &Dest::Discard);
                }
            }
            ast::Stmt::LetStmt(l) => self.let_(l),
            // They are written beside the function.
            ast::Stmt::Item(_) => {}
        }
    }

    fn let_(&mut self, l: &ast::LetStmt) {
        let pat = l.pat().unwrap();
        let written = l.ty().map(|t| self.port.written(&t)).filter(|t| !t.contains('_') || t.contains("__"));
        let Some(init) = l.initializer() else {
            let ast::Pat::IdentPat(p) = &pat else { return self.problem("let without a value", l) };
            let t = written.or_else(|| self.port.sema.type_of_binding_in_pat(p).and_then(|t| self.port.ty(&t))).unwrap_or_default();
            let name = self.declare(&p.name().unwrap().text(), false);
            return self.emit(format!("var {name}: {t};"));
        };
        if let Some(other) = l.let_else().and_then(|e| e.block_expr()) {
            return self.let_else(&pat, &init, &other);
        }
        if let (ast::Pat::IdentPat(p), ast::Expr::ClosureExpr(c)) = (&pat, &init)
            && self.needs_function(c)
        {
            return self.helper(&p.name().unwrap().text(), c);
        }
        match &pat {
            // The elements of an array are taken out one after the other.
            ast::Pat::SlicePat(s)
                if self.type_of(&init).is_some_and(|t| t.is_array()) && s.pats().all(|p| matches!(p, ast::Pat::IdentPat(_) | ast::Pat::WildcardPat(_))) =>
            {
                let v = self.argument(&init);
                let from = self.fresh("parts");
                self.emit(format!("var {from} = {}.into_iter();", v.p()));
                for p in s.pats() {
                    let own = if let ast::Pat::IdentPat(p) = &p { self.declare(&p.name().unwrap().text(), false) } else { "_".into() };
                    self.emit(format!("let {own} = {from}.next() orelse trap(\"an array has as many as its type says\");"));
                }
            }
            ast::Pat::IdentPat(p) if p.pat().is_none() && p.ref_token().is_none() => {
                let raw = p.name().unwrap().text().to_string();
                let said = written.is_some();
                let ty = written.or_else(|| self.port.sema.type_of_binding_in_pat(p).and_then(|t| self.port.ty(&t)));
                let mutable = p.mut_token().is_some();
                let ty = if said { ty } else { ty.map(|t| self.says(&init, t)) };
                if Self::is_statement(&init) && ty.is_some() && !self.short_choice(&init) {
                    let own = self.fresh(&raw);
                    if let Some(m) = self.value_match(&init) {
                        self.emit(format!("{} {own}: {} = {m};", if mutable { "var" } else { "let" }, ty.unwrap()));
                    } else {
                        self.emit(format!("var {own}: {};", ty.unwrap()));
                        self.into(&init, &Dest::Var(own.clone()));
                    }
                    self.scopes.push((raw, Local::new(own, false)));
                    return;
                }
                let depth = self.expected.len();
                if said {
                    self.expected.extend(ty.clone());
                }
                let v = self.argument(&init);
                self.expected.truncate(depth);
                let own = self.fresh(&raw);
                self.scopes.push((raw, Local::new(own.clone(), false)));
                if let Some(t) = ty.clone().filter(|t| said || self.declared(&init).as_ref() == Some(t)) {
                    self.types.insert(own.clone(), t);
                }
                let listed = v.s.starts_with("support.listed(") && ty.as_ref().is_some_and(|t| borrows(t) && !t.contains("static "));
                let ty = if said && !listed { format!(": {}", ty.unwrap()) } else { ty.map_or(String::new(), |t| self.annotation(&t, &v.s)) };
                self.emit(format!("{} {own}{ty} = {};", if mutable { "var" } else { "let" }, v.s));
            }
            ast::Pat::WildcardPat(_) => {
                let v = self.argument(&init);
                if v.ty.as_ref().is_some_and(|t| t.is_unit()) || v.s.is_empty() {
                    if !v.s.is_empty() {
                        self.emit(format!("{};", v.s));
                    }
                } else {
                    self.emit(format!("let _ = {};", v.s));
                }
            }
            _ => {
                let v = self.argument(&init);
                let ty = v.ty.as_ref().filter(|_| v.s.starts_with(['(', '['])).and_then(|t| self.port.ty(t)).map_or(String::new(), |t| self.annotation(&t, &v.s));
                self.take_typed(&pat, &v.s, ty);
            }
        }
    }

    /// Whether a closure has to become a function: what it gives comes from what it has captured, or it stores what it gets
    /// there.
    fn needs_function(&self, c: &ast::ClosureExpr) -> bool {
        if c.param_list().into_iter().flat_map(|l| l.params()).any(|p| p.ty().is_some_and(|t| self.port.changing_closure(&t).is_some())) {
            return true;
        }
        let Some(t) = self.type_of(&ast::Expr::ClosureExpr(c.clone())) else { return false };
        // Nobody can see that it does not store one of its parameters behind another.
        let into = |t: &Type<'db>| t.as_reference().is_some_and(|(i, m)| m.is_mut() && self.port.borrows(&i));
        if let Some(call) = t.as_callable(self.port.db)
            && call.params().iter().any(|p| into(p.ty()))
            && call.params().iter().filter(|p| self.port.borrows(p.ty())).count() > 1
        {
            return true;
        }
        let captured = t.as_closure().map(|k| k.captured_items(self.port.db)).unwrap_or_default();
        let Some(call) = t.as_callable(self.port.db) else { return false };
        if captured.is_empty() {
            return false;
        }
        let gives = call.return_type();
        let shown = self.port.ty(&gives);
        let lasts = shown.as_ref().zip(self.declared(&c.body().unwrap())).is_some_and(|(t, d)| d == lasting(t));
        // Two borrows of parts of one variable, of which one is exclusive.
        if captured.iter().any(|i| matches!(i.kind(), ra_ap_hir::CaptureKind::MutableRef) && i.has_field_projections() && i.local().ty(self.port.db).is_reference()) {
            return true;
        }
        if self.port.borrows(&gives) && !lasts || shown.is_none() && self.item_of(&gives).is_some_and(|t| self.port.borrows(&t)) {
            return true;
        }
        let stores = captured.iter().any(|i| matches!(i.kind(), ra_ap_hir::CaptureKind::MutableRef) && self.port.borrows(&i.local().ty(self.port.db)));
        stores && call.params().iter().any(|p| self.port.borrows(p.ty()))
    }

    /// A closure as a function beside this one. What the closure had captured, the function gets first.
    fn helper(&mut self, raw: &str, c: &ast::ClosureExpr) {
        let db = self.port.db;
        let ty = self.type_of(&ast::Expr::ClosureExpr(c.clone()));
        let captured = ty.as_ref().and_then(|t| t.as_closure()).map(|k| k.captured_items(db)).unwrap_or_default();
        let n = self.port.tables.get() + 1;
        self.port.tables.set(n);
        let name = format!("{}_{n}", word(raw));
        let mut inner = Body::new(self.port);
        inner.me = self.me.clone();
        inner.lists = self.lists.clone();
        let (mut generics, mut params, mut start) = (Vec::new(), Vec::new(), Vec::new());
        // The type of each, whether something can be stored in it, and whether it borrows.
        let mut all: Vec<(String, String, bool, bool, bool)> = Vec::new();
        let mut given = Vec::new();
        let mut modes: Vec<(String, bool, Type<'db>)> = Vec::new();
        for i in &captured {
            let l = i.local();
            let own = l.name(db).as_str().to_string();
            let changes = matches!(i.kind(), ra_ap_hir::CaptureKind::MutableRef | ra_ap_hir::CaptureKind::UniqueSharedRef);
            match modes.iter_mut().find(|m| m.0 == own) {
                Some(m) => m.1 |= changes,
                None => modes.push((own, changes, l.ty(db))),
            }
        }
        let mut others = Vec::new();
        for (own, changes, t) in modes {
            let Some(l) = self.local(&own).cloned().or_else(|| (own == "self").then(|| Local::new("self".into(), false))) else { continue };
            if !l.given.is_empty() || t.is_closure() {
                others.push((own, l, t));
                continue;
            }
            let here = inner.fresh(if own == "self" { "me" } else { &l.name });
            let bare = t.as_reference().map(|r| r.0);
            if let Some(bound) = self.callables.get(&l.name).cloned() {
                let of = format!("G{}", generics.len());
                generics.push(format!("{of}: {bound}"));
                inner.callables.insert(here.clone(), bound);
                inner.scopes.push((own, Local::new(here.clone(), false)));
                all.push((here.clone(), format!("&mut {of}"), true, true, false));
                params.push(format!("{here}: &mut {of}"));
                given.push((format!("&mut *{}", l.name), l.name));
                continue;
            }
            let is_view = bare.as_ref().is_some_and(|b| b.is_str() || b.as_slice().is_some());
            let shown = |t: &Type<'db>| self.types.get(&l.name).filter(|_| !l.behind).cloned().or_else(|| self.port.ty(t)).unwrap_or("()".into());
            let (text, value, behind) = match &bare {
                Some(_) if is_view && !changes => (shown(&t), if l.behind { format!("*{}", l.name) } else { l.name.clone() }, false),
                Some(b) if !changes && self.port.ty(&t).is_some_and(|t| t.starts_with("static ")) => (self.port.ty(&t).unwrap_or_else(|| format!("{b:?}")), if l.behind { format!("*{}", l.name) } else { l.name.clone() }, false),
                Some(b) => (format!("&{}{}", if changes { "mut " } else { "" }, self.port.ty(b).unwrap_or("()".into())), format!("&{}*{}", if changes { "mut " } else { "" }, if l.behind { format!("*{}", l.name) } else { l.name.clone() }), false),
                None if t.is_copy(db) && !changes => (shown(&t), if l.behind { format!("*{}", l.name) } else { l.name.clone() }, false),
                None => (format!("&{}{}", if changes { "mut " } else { "" }, shown(&t)), format!("&{}{}{}", if changes { "mut " } else { "" }, if l.behind { "*" } else { "" }, l.name), true),
            };
            // `&*self` is `self`.
            let value = if value == "&*self" { "self".to_string() } else { value };
            inner.scopes.push((own, Local::new(here.clone(), behind)));
            all.push((here.clone(), text.clone(), changes, text.starts_with('&') || self.port.borrows(&t), bare.as_ref().map_or_else(|| self.port.borrows(&t), |b| self.port.borrows(b))));
            params.push(format!("{here}: {text}"));
            given.push((value, l.name));
        }
        // The closures that it calls: each with what it needs itself.
        for (own, l, t) in others {
            let call = t.strip_references().as_callable(db);
            if self.port.beside.borrow().contains(&format!("fn {}", l.name)) {
                let mut inside = Vec::new();
                for ((value, base), (text, changes, a, b)) in l.given.iter().zip(&l.takes) {
                    let known = given.iter().position(|g| g == &(value.clone(), base.clone()));
                    let here = match known {
                        Some(k) => all[k].0.clone(),
                        None => {
                            let here = inner.fresh(base);
                            let mut text = text.clone();
                            if let Some(bound) = self.callables.get(base).cloned() {
                                let of = format!("G{}", generics.len());
                                generics.push(format!("{of}: {bound}"));
                                inner.callables.insert(here.clone(), bound);
                                text = format!("&mut {of}");
                            }
                            all.push((here.clone(), text.clone(), *changes, *a, *b));
                            params.push(format!("{here}: {text}"));
                            given.push((value.clone(), base.clone()));
                            here
                        }
                    };
                    // As it is given on.
                    let on = if text.starts_with("&mut ") { format!("&mut *{here}") } else { here.clone() };
                    inside.push((on, here));
                }
                inner.scopes.push((own, Local { name: l.name.clone(), behind: false, given: inside, takes: l.takes.clone() }));
                continue;
            }
            let Some(call) = call else { continue };
            let here = inner.fresh(&l.name);
            let of = format!("G{}", generics.len());
            let takes: Vec<String> = call.params().iter().map(|p| self.port.ty(p.ty()).unwrap_or("()".into())).collect();
            let ret = call.return_type();
            let ret = if ret.is_unit() { String::new() } else { format!(" -> {}", self.port.ty(&ret).unwrap_or("()".into())) };
            generics.push(format!("{of}: Fn({}) {}{ret}", takes.join(", "), crate::types::EFFECTS));
            all.push((here.clone(), format!("&{of}"), false, false, false));
            params.push(format!("{here}: &{of}"));
            given.push((format!("&{}", l.name), l.name.clone()));
            inner.scopes.push((own, Local::new(here, false)));
        }
        let kept: Vec<(String, bool, bool, bool)> = all.iter().map(|a| (a.1.clone(), a.2, a.3, a.4)).collect();
        let takes: Vec<Type<'db>> = ty.as_ref().and_then(|t| t.as_callable(db)).map(|c| c.params().iter().map(|p| p.ty().clone()).collect()).unwrap_or_default();
        for (i, p) in c.param_list().into_iter().flat_map(|l| l.params()).enumerate() {
            let (pat, t) = (p.pat().unwrap(), p.ty());
            let text = match t.as_ref().and_then(|t| self.port.changing_closure(t)) {
                Some(bound) => {
                    generics.push(format!("F{i}: {bound}"));
                    format!("&mut F{i}")
                }
                None => t.map(|t| self.port.written(&t)).filter(|t| !t.contains('_') || t.contains("__")).or_else(|| takes.get(i).and_then(|t| self.port.ty(t))).unwrap_or("_".into()),
            };
            let own = inner.parameter(&pat, &text, i, &mut start);
            let borrows_free = p.ty().is_some_and(|t| t.syntax().descendants().filter_map(ast::RefType::cast).next().is_some_and(|_| t.syntax().descendants().filter_map(ast::RefType::cast).all(|r| r.lifetime().is_none())));
            if let Some(bound) = p.ty().and_then(|t| self.port.changing_closure(&t)) {
                inner.callables.insert(own.clone(), bound);
            }
            let bare = takes.get(i).and_then(|t| t.as_reference()).map(|r| r.0);
            let borrows = takes.get(i).is_some_and(|t| self.port.borrows(t));
            // Where its type is written, a borrow lasts no longer than the call, so Rust lets nobody store it.
            let borrows = borrows && !borrows_free;
            all.push((own.clone(), text.clone(), false, borrows, !borrows_free && bare.as_ref().map_or(borrows, |b| self.port.borrows(b))));
            params.push(format!("{own}: {text}"));
        }
        // What was captured comes last, so that the arguments are calculated before something is lent.
        let captured = given.len();
        params.rotate_left(captured);
        all.rotate_left(captured);
        // What is stored can come from everything else.
        for (i, a) in all.iter().enumerate() {
            if a.2 && a.4 {
                let from: Vec<String> = all.iter().enumerate().filter(|(k, _)| *k != i).flat_map(|(_, x)| [x.3.then(|| x.0.clone()), (x.4 && x.1.starts_with('&')).then(|| format!("*{}", x.0))]).flatten().collect();
                if !from.is_empty() {
                    params[i] += &crate::items::clause(from);
                }
            }
        }
        let ret = ty.as_ref().and_then(|t| t.as_callable(db)).map(|c| c.return_type());
        inner.is_text = ret.as_ref().is_some_and(|t| self.is_writing(t));
        inner.ret = ret.filter(|t| !self.is_writing(t));
        let unit = inner.ret.as_ref().is_none_or(|t| t.is_unit());
        let mut gives = String::new();
        if let Some(t) = inner.ret.clone().filter(|_| !unit) {
            let text = match self.port.ty(&t) {
                Some(x) => match self.declared(&c.body().unwrap()) {
                    Some(d) if loose(&d) == loose(&x) => d,
                    _ => x,
                },
                None => {
                    inner.collects = true;
                    inner.item = self.item_of(&t).and_then(|t| self.port.ty(&t));
                    format!("{}[{}]", self.port.library("alloc.vec.IntoIter"), inner.item.clone().unwrap_or("()".into()))
                }
            };
            gives = format!(" -> {text}");
            if if inner.collects { inner.item.as_ref().is_some_and(|i| borrows(i) && lasting(i) != *i) } else { borrows(&text) && lasting(&text) != text || self.port.borrows(&t) && !borrows(&text) } {
                let from: Vec<String> = all.iter().flat_map(|x| [x.3.then(|| x.0.clone()), (x.4 && x.1.starts_with('&')).then(|| format!("*{}", x.0))]).flatten().collect();
                gives += &crate::items::clause(from);
            }
            inner.gives = Some(text);
        }
        for s in start {
            inner.emit(s);
        }
        let dest = if unit { Dest::Discard } else { Dest::Return };
        match c.body().unwrap() {
            ast::Expr::BlockExpr(b) if b.label().is_none() => inner.statements(&b, &dest),
            e => Body::into(&mut inner, &e, &dest),
        }
        let generics = if generics.is_empty() { String::new() } else { format!("[{}]", generics.join(", ")) };
        let text = format!("fn {name}{generics}({}) {}{gives} {{\n{}\n}}\n\n", params.join(", "), crate::types::EFFECTS, inner.out.join("\n"));
        // It is no method any more, so its type has a name.
        let text = match self.me.as_ref().and_then(|t| self.port.ty(&t.strip_references())) {
            Some(me) => text.split_inclusive(|c: char| !(c.is_alphanumeric() || c == '_')).map(|w| if w.trim_end_matches(|c: char| !(c.is_alphanumeric() || c == '_')) == "Self" { w.replace("Self", &me) } else { w.to_string() }).collect(),
            None => text,
        };
        *self.port.beside.borrow_mut() += &text;
        self.scopes.push((raw.to_string(), Local { name, behind: false, given, takes: kept }));
    }

    /// Whether something is a statement in Opoka.
    pub fn is_statement(e: &ast::Expr) -> bool {
        matches!(e, ast::Expr::IfExpr(_) | ast::Expr::MatchExpr(_) | ast::Expr::BlockExpr(_) | ast::Expr::LoopExpr(_) | ast::Expr::WhileExpr(_) | ast::Expr::ForExpr(_))
    }

    /// `if c { a } else { b }` that is a choice between two short values.
    fn short_choice(&mut self, e: &ast::Expr) -> bool {
        let ast::Expr::IfExpr(i) = e else { return false };
        self.choice(i).is_some()
    }
    pub fn choice(&mut self, i: &ast::IfExpr) -> Option<Val<'db>> {
        let used = self.used.clone();
        let saved = self.scopes.clone();
        let mut done = None;
        let (r, lines) = self.inside(|b| -> Option<(String, String, String)> {
            let c = i.condition()?;
            if c.syntax().descendants().any(|d| ast::LetExpr::can_cast(d.kind())) {
                return None;
            }
            let c = b.expr(&c);
            let a = b.only(&i.then_branch()?)?;
            let (o, last) = match i.else_branch()? {
                ast::ElseBranch::Block(o) => (b.only(&o)?, o.stmt_list().and_then(|l| l.tail_expr())),
                ast::ElseBranch::IfExpr(i) => (b.choice(&i)?.p(), None),
            };
            // The first says what both are.
            let tail = i.then_branch()?.stmt_list().and_then(|l| l.tail_expr());
            let first = tail.as_ref().and_then(|e| b.type_of(e));
            let second = last.as_ref().and_then(|e| b.type_of(e));
            let o = match (first, second) {
                (Some(x), Some(y)) if x.as_reference().is_some_and(|t| t.0.is_str()) && y.is_reference() && b.is_string(&y) && !o.ends_with(".as_str()") => format!("{}.as_str()", o.trim_start_matches(['(', '&']).trim_end_matches(')')),
                _ => o,
            };
            Some((c.p(), a, o))
        });
        if lines.is_empty() && let Some((c, a, o)) = r {
            done = Some(Val { s: format!("{c} ? {a} : {o}"), ty: self.type_of(&ast::Expr::IfExpr(i.clone())), atom: false });
        } else {
            self.used = used;
            self.scopes = saved;
        }
        done
    }
    /// The value of a block that has nothing else.
    fn only(&mut self, b: &ast::BlockExpr) -> Option<String> {
        let list = b.stmt_list()?;
        if list.statements().next().is_some() || b.unsafe_token().is_some() {
            return None;
        }
        let e = list.tail_expr()?;
        if matches!(e, ast::Expr::ReturnExpr(_) | ast::Expr::BreakExpr(_) | ast::Expr::ContinueExpr(_)) || Self::is_statement(&e) && !matches!(e, ast::Expr::IfExpr(_)) {
            return None;
        }
        if self.type_of(&e).is_some_and(|t| t.is_unit() || t.is_never()) {
            return None;
        }
        Some(self.argument(&e).p())
    }

    /// A `match` whose arms are all short values.
    fn value_match(&mut self, e: &ast::Expr) -> Option<String> {
        let ast::Expr::MatchExpr(m) = e else { return None };
        let used = self.used.clone();
        let saved = self.scopes.clone();
        let (r, lines) = self.inside(|b| -> Option<String> {
            let scrutinee = b.scrutinee(m);
            let mut text = format!("match {} {{\n", b.looked_at(&scrutinee));
            for a in m.match_arm_list()?.arms() {
                let (arm, rest) = b.inside(|b| -> Option<String> {
                    b.pattern = Some(HashMap::new());
                    let p = b.pat(&a.pat()?, false);
                    b.pattern = None;
                    if !p.after.is_empty() {
                        return None;
                    }
                    let mut guards = p.guards;
                    if a.guard().is_none() && m.match_arm_list().and_then(|l| l.arms().last()).as_ref() == Some(&a) && matches!(a.pat(), Some(ast::Pat::SlicePat(_))) {
                        guards.clear();
                    }
                    if let Some(g) = a.guard() {
                        let c = g.condition()?;
                        if c.syntax().descendants().any(|d| ast::LetExpr::can_cast(d.kind())) {
                            return None;
                        }
                        guards.push(b.expr(&c).p());
                    }
                    let body = a.expr()?;
                    let body = if let ast::Expr::BlockExpr(x) = &body { b.only(x)? } else if Self::is_statement(&body) && !matches!(body, ast::Expr::IfExpr(_)) { return None } else {
                        match &body {
                            ast::Expr::ReturnExpr(r) => match r.expr() {
                                Some(e) if matches!(b.leave, Leave::Function) => format!("return {}", b.argument(&e).s),
                                _ => return None,
                            },
                            ast::Expr::ContinueExpr(_) | ast::Expr::BreakExpr(_) => return None,
                            ast::Expr::IfExpr(i) => b.choice(i)?.s,
                            _ => b.argument(&body).s,
                        }
                    };
                    Some(format!("{}{} => {body},\n", p.text, if guards.is_empty() { String::new() } else { format!(" if {}", guards.join(" and ")) }))
                });
                if !rest.is_empty() {
                    return None;
                }
                text += &arm?;
            }
            Some(text + "}")
        });
        if lines.is_empty() && r.is_some() {
            return r;
        }
        self.used = used;
        self.scopes = saved;
        None
    }

    /// What a `match` looks at. What is in a box comes out of it if an arm takes parts of it.
    fn scrutinee(&mut self, m: &ast::MatchExpr) -> Val<'db> {
        let e = m.expr().unwrap();
        self.keep_parts(&e);
        let v = self.expr(&e);
        let mut bare = e;
        while let ast::Expr::ParenExpr(p) = &bare {
            bare = p.expr().unwrap();
        }
        if let ast::Expr::PrefixExpr(p) = &bare
            && p.op_kind() == Some(UnaryOp::Deref)
            && let Some(inner) = p.expr()
            && self.type_of(&inner).is_some_and(|t| !t.is_reference() && self.kind(&t) == "Box")
            && let Some(b) = v.s.strip_prefix('*')
        {
            let taken = m.match_arm_list().into_iter().flat_map(|l| l.arms()).filter_map(|a| a.pat()).flat_map(|p| p.syntax().descendants()).filter_map(ast::IdentPat::cast).any(|i| {
                self.port.sema.resolve_bind_pat_to_const(&i).is_none() && self.port.sema.type_of_binding_in_pat(&i).is_some_and(|t| !t.is_reference() && !t.is_copy(self.port.db))
            });
            if taken {
                return Val { s: format!("{b}.into_inner()"), ty: v.ty, atom: true };
            }
        }
        v
    }
    /// Where one part of a tuple needs statements, the others are calculated before them.
    fn keep_parts(&mut self, e: &ast::Expr) {
        if let ast::Expr::TupleExpr(t) = e
            && t.syntax().descendants().any(|d| ast::MatchExpr::can_cast(d.kind()) || ast::IfExpr::can_cast(d.kind()) || ast::MacroExpr::can_cast(d.kind()))
        {
            for x in t.fields() {
                if let ast::Expr::RefExpr(r) = &x {
                    self.keep_temporary(&r.expr().unwrap());
                }
            }
        }
    }
    /// Whether these arms, by their patterns alone, take every value of a type.
    fn covers(&self, arms: &[(String, Vec<String>, String)], of: &Option<Type<'db>>) -> bool {
        let simple = |s: &str| s.chars().all(|c| c.is_alphanumeric() || c == '_');
        let all: Vec<&str> = arms.iter().filter(|a| a.1.is_empty()).flat_map(|a| a.0.split(" | ")).collect();
        if all.iter().any(|h| simple(h) && !matches!(*h, "true" | "false") && !h.starts_with(|c: char| c.is_ascii_digit())) {
            return true;
        }
        let whole = |h: &&str| match h.split_once('(') {
            None => h.contains('.').then(|| h.to_string()),
            Some((v, rest)) => rest.trim_end_matches(')').split(", ").all(|p| simple(p) || p == "..").then(|| v.to_string()),
        };
        let taken: HashSet<String> = all.iter().filter_map(whole).collect();
        match of.as_ref().map(|t| t.strip_references()).and_then(|t| t.as_adt()) {
            Some(ra_ap_hir::Adt::Enum(e)) => taken.len() == e.variants(self.port.db).len(),
            _ => all.contains(&"true") && all.contains(&"false"),
        }
    }

    /// What a `match` looks at. A text that is owned is looked at as a text.
    pub fn looked_at(&self, v: &Val<'db>) -> String {
        v.s.clone()
    }

    pub fn leave_with(&mut self, v: Option<String>) {
        match self.leave.clone() {
            Leave::Function => self.emit(v.map_or("return;".into(), |v| format!("return {v};"))),
            Leave::Label(dest, label) => {
                if let (Some(v), Dest::Var(d)) = (v, &dest) {
                    self.emit(format!("{d} = {v};"));
                }
                self.leave_loop(&label, "break");
            }
        }
    }
    pub fn leave_loop(&mut self, label: &str, word: &str) {
        if let Some(l) = self.loops.iter_mut().rev().find(|l| l.label == label) {
            l.used = true;
        }
        self.emit(format!("{word} {label};"));
    }

    /// Writes an expression whose value goes to `dest`.
    pub fn into(&mut self, e: &ast::Expr, dest: &Dest) {
        match e {
            ast::Expr::ParenExpr(p) => self.into(&p.expr().unwrap(), dest),
            ast::Expr::BlockExpr(b) => {
                if let Some(label) = b.label().and_then(|l| l.lifetime()) {
                    return self.wrapped(Some(label.text().to_string()), dest.clone(), |s, _| s.statements(b, dest));
                }
                let body = self.block(|s| s.statements(b, dest));
                if b.unsafe_token().is_some() {
                    self.emit(format!("unsafe(\"as in the reference\") {body}"));
                } else {
                    self.emit(body);
                }
            }
            ast::Expr::IfExpr(i) => {
                if !matches!(dest, Dest::Discard)
                    && let Some(v) = self.choice(i)
                {
                    return self.give(v, dest);
                }
                self.if_(i, dest)
            }
            ast::Expr::MatchExpr(m) => {
                if !matches!(dest, Dest::Discard)
                    && let Some(m) = self.value_match(e)
                {
                    return match dest {
                        Dest::Var(d) => self.emit(format!("{d} = {m};")),
                        _ => match self.leave.clone() {
                            Leave::Function => self.emit(format!("return {m};")),
                            _ => self.leave_with(Some(m)),
                        },
                    };
                }
                self.match_(m, dest)
            }
            ast::Expr::LoopExpr(l) => {
                let of = l.label().and_then(|l| l.lifetime()).map(|l| l.text().to_string());
                let b = l.loop_body().unwrap();
                let (label, body) = self.looping(of, dest.clone(), |s| s.statements(&b, &Dest::Discard));
                self.emit(format!("{label}loop {body}"));
            }
            ast::Expr::WhileExpr(w) => self.while_(w),
            ast::Expr::ForExpr(f) => self.for_(f),
            ast::Expr::ReturnExpr(r) => match r.expr() {
                None => self.leave_with(None),
                Some(e) => match self.leave.clone() {
                    Leave::Function if self.is_text => {
                        self.into(&e, &Dest::Discard);
                        self.emit("return;");
                    }
                    Leave::Function if self.type_of(&e).is_some_and(|t| t.is_unit()) => {
                        self.into(&e, &Dest::Discard);
                        self.emit("return;");
                    }
                    Leave::Function => self.into(&e, &Dest::Return),
                    Leave::Label(d, label) => {
                        self.into(&e, &d);
                        self.leave_loop(&label, "break");
                    }
                },
            },
            ast::Expr::BreakExpr(b) => {
                let of = b.lifetime().map(|l| l.text().to_string());
                let i = self.target(of);
                if let Some(e) = b.expr() {
                    let d = self.loops[i].dest.clone();
                    self.into(&e, &d);
                    if matches!(d, Dest::Return) && matches!(self.leave, Leave::Function) {
                        return;
                    }
                }
                self.jump(i, "break");
            }
            ast::Expr::ContinueExpr(c) => {
                let i = self.target(c.lifetime().map(|l| l.text().to_string()));
                self.jump(i, "continue");
            }
            ast::Expr::MacroExpr(m) => {
                let mc = m.macro_call().unwrap();
                match self.macro_statement(&mc, dest) {
                    true => {}
                    false => {
                        let v = self.argument(e);
                        self.give(v, dest)
                    }
                }
            }
            ast::Expr::BinExpr(b) if matches!(b.op_kind(), Some(BinaryOp::Assignment { .. })) => self.assign(b),
            _ => {
                if self.chain_into(e, dest) {
                    return;
                }
                let v = self.argument(e);
                self.give(v, dest)
            }
        }
    }

    pub fn give(&mut self, v: Val<'db>, dest: &Dest) {
        if self.is_text && v.s == "Result.ok(())" {
            return;
        }
        if v.s.is_empty() {
            if matches!(dest, Dest::Return) {
                self.leave_with(None);
            }
            return;
        }
        let nothing = v.ty.as_ref().is_some_and(|t| t.is_unit() || t.is_never());
        match dest {
            _ if v.ty.as_ref().is_some_and(|t| t.is_never()) => self.emit(format!("{};", v.s)),
            Dest::Discard if nothing || v.ty.is_none() => self.emit(format!("{};", v.s)),
            Dest::Discard => self.emit(format!("let _ = {};", v.s)),
            Dest::Var(d) => self.emit(format!("{d} = {};", v.s)),
            Dest::Return if nothing => {
                self.emit(format!("{};", v.s));
                self.leave_with(None);
            }
            Dest::Return => {
                if self.collects && matches!(self.leave, Leave::Function) {
                    // The function gives an iterator, which here goes over a list.
                    let item = self.item.clone().unwrap_or("()".into());
                    let list = if v.s.ends_with(".into_iter()") { v.s } else if crate::types::speakable(&item) { format!("{}.collect[Vec[{item}]]().into_iter()", v.p()) } else {
                        let all = self.fresh("all");
                        self.emit(format!("let {all}: Vec[{item}] = {}.collect();", v.p()));
                        format!("{all}.into_iter()")
                    };
                    return self.leave_with(Some(list));
                }
                self.leave_with(Some(v.s))
            }
        }
    }

    // ---- loops ----

    fn target(&self, of: Option<String>) -> usize {
        self.loops.iter().rposition(|l| match &of {
            Some(n) => l.of.as_ref() == Some(n),
            None => !l.wrapper,
        }).expect("a loop")
    }
    fn jump(&mut self, i: usize, word: &str) {
        if i + 1 == self.loops.len() {
            self.emit(format!("{word};"));
        } else {
            self.loops[i].used = true;
            let label = self.loops[i].label.clone();
            self.emit(format!("{word} {label};"));
        }
    }
    /// The body of a loop, and its label if somebody uses that.
    pub fn looping(&mut self, of: Option<String>, dest: Dest, f: impl FnOnce(&mut Self)) -> (String, String) {
        let label = self.fresh("loop");
        self.loops.push(Loop { of, label: label.clone(), used: false, wrapper: false, dest });
        let body = self.block(f);
        let l = self.loops.pop().unwrap();
        if !l.used {
            self.used.remove(&label);
        }
        (if l.used { format!("label {label} ") } else { String::new() }, body)
    }
    /// Statements that can be left before their end: a loop that runs once.
    pub fn wrapped(&mut self, of: Option<String>, dest: Dest, f: impl FnOnce(&mut Self, &str)) {
        let label = self.fresh("once");
        self.loops.push(Loop { of, label: label.clone(), used: false, wrapper: true, dest });
        let (_, lines) = self.inside(|s| f(s, &label));
        let l = self.loops.pop().unwrap();
        if l.used {
            self.emit(format!("label {label} loop {{\n{}\nbreak;\n}}", lines.join("\n")));
        } else {
            self.used.remove(&label);
            self.emit(format!("{{\n{}\n}}", lines.join("\n")));
        }
    }

    fn while_(&mut self, w: &ast::WhileExpr) {
        let of = w.label().and_then(|l| l.lifetime()).map(|l| l.text().to_string());
        let c = w.condition().unwrap();
        let b = w.loop_body().unwrap();
        if !c.syntax().descendants().any(|d| ast::LetExpr::can_cast(d.kind())) {
            let (v, lines) = self.inside(|s| s.expr(&c));
            if lines.is_empty() {
                let (label, body) = self.looping(of, Dest::Discard, |s| s.statements(&b, &Dest::Discard));
                return self.emit(format!("{label}while {} {body}", v.s));
            }
        }
        let (label, body) = self.looping(of, Dest::Discard, |s| {
            let parts = Self::conditions(&c);
            s.conditions_then(&parts, &mut |s| s.statements(&b, &Dest::Discard), Some(&mut |s: &mut Self| s.emit("break;")), false);
        });
        self.emit(format!("{label}loop {body}"));
    }

    fn for_(&mut self, f: &ast::ForExpr) {
        let of = f.label().and_then(|l| l.lifetime()).map(|l| l.text().to_string());
        let (pat, b) = (f.pat().unwrap(), f.loop_body().unwrap());
        let source = self.iterable(&f.iterable().unwrap());
        let (label, text) = {
            let mut name = String::new();
            let (label, body) = self.looping(of, Dest::Discard, |s| {
                name = s.loop_variable(&pat);
                s.statements(&b, &Dest::Discard);
            });
            (label, format!("for {name} in {} {body}", source.s))
        };
        self.emit(format!("{label}{text}"));
    }
    /// The pattern of a loop, or a name that is taken apart in it.
    pub fn loop_variable(&mut self, pat: &ast::Pat) -> String {
        self.pattern = Some(HashMap::new());
        let p = self.pat(pat, false);
        self.pattern = None;
        if !p.guards.is_empty() {
            self.problem("pattern of a loop", pat);
        }
        for a in p.after {
            self.emit(a);
        }
        p.text
    }

    // ---- choices ----

    pub fn conditions(e: &ast::Expr) -> Vec<ast::Expr> {
        match e {
            ast::Expr::BinExpr(b) if matches!(b.op_kind(), Some(BinaryOp::LogicOp(ast::LogicOp::And))) => {
                let mut v = Self::conditions(&b.lhs().unwrap());
                v.extend(Self::conditions(&b.rhs().unwrap()));
                v
            }
            ast::Expr::ParenExpr(p) if p.syntax().descendants().any(|d| ast::LetExpr::can_cast(d.kind())) => Self::conditions(&p.expr().unwrap()),
            e => vec![e.clone()],
        }
    }

    fn if_(&mut self, i: &ast::IfExpr, dest: &Dest) {
        let parts = Self::conditions(&i.condition().unwrap());
        let then = i.then_branch().unwrap();
        let ends = self.type_of(&ast::Expr::IfExpr(i.clone())).is_some_and(|t| t.is_never()) || matches!(dest, Dest::Return | Dest::Var(_));
        let other = i.else_branch();
        let mut yes = |s: &mut Self| s.statements(&then, dest);
        match other {
            None => self.conditions_then(&parts, &mut yes, None, false),
            Some(o) => {
                let mut no = |s: &mut Self| match &o {
                    ast::ElseBranch::Block(b) => s.statements(b, dest),
                    ast::ElseBranch::IfExpr(i) => s.if_(i, dest),
                };
                self.conditions_then(&parts, &mut yes, Some(&mut no), ends)
            }
        }
    }

    /// Runs `yes` if all conditions hold, and `no` if not. With `ends`, nothing comes after both.
    pub fn conditions_then(&mut self, parts: &[ast::Expr], yes: &mut dyn FnMut(&mut Self), no: Option<&mut dyn FnMut(&mut Self)>, ends: bool) {
        let lets = parts.iter().filter(|p| matches!(p, ast::Expr::LetExpr(_))).count();
        if lets == 0 {
            // One condition, if it can be written as one.
            let (values, lines) = self.inside(|s| parts.iter().map(|p| s.expr(p)).collect::<Vec<_>>());
            if lines.is_empty() || parts.len() == 1 {
                for l in lines {
                    self.emit(l);
                }
                let c = if values.len() == 1 { values[0].s.clone() } else { values.iter().map(|v| v.p()).collect::<Vec<_>>().join(" and ") };
                let a = self.block(|s| yes(s));
                let text = match no {
                    None => format!("if {c} {a}"),
                    Some(no) => {
                        let (_, lines) = self.inside(|s| no(s));
                        if lines.len() == 1 && lines[0].starts_with("if ") { format!("if {c} {a} else {}", lines[0]) } else { format!("if {c} {a} else {{\n{}\n}}", lines.join("\n")) }
                    }
                };
                return self.emit(text);
            }
        }
        if parts.len() == 1
            && let ast::Expr::LetExpr(l) = &parts[0]
        {
            self.keep_parts(&l.expr().unwrap());
            let v = self.expr(&l.expr().unwrap());
            let (head, guards, body) = self.arm(&l.pat().unwrap(), |s| yes(s));
            if guards.is_empty() {
                let o = no.map_or("{\n}".to_string(), |no| self.block(|s| no(s)));
                return self.emit(format!("match {} {{\n{head} => {body}\n_ => {o}\n}}", self.looked_at(&v)));
            }
            let o = no.map_or("{\n}".to_string(), |no| self.block(|s| no(s)));
            return self.emit(format!("match {} {{\n{head} if {} => {body}\n_ => {o}\n}}", self.looked_at(&v), guards.join(" and ")));
        }
        let Some(no) = no else { return self.nested(parts, yes) };
        let done = self.fresh("done");
        self.emit(format!("var {done}: bool = false;"));
        self.nested(parts, &mut |s| {
            s.emit(format!("{done} = true;"));
            yes(s)
        });
        let o = self.block(|s| no(s));
        self.emit(format!("if not {done} {o}"));
        let _ = ends;
    }

    fn nested(&mut self, parts: &[ast::Expr], yes: &mut dyn FnMut(&mut Self)) {
        let Some((first, rest)) = parts.split_first() else { return yes(self) };
        match first {
            ast::Expr::LetExpr(l) => {
                let v = self.expr(&l.expr().unwrap());
                let (head, guards, body) = self.arm(&l.pat().unwrap(), |s| s.nested(rest, yes));
                let g = if guards.is_empty() { String::new() } else { format!(" if {}", guards.join(" and ")) };
                self.emit(format!("match {} {{\n{head}{g} => {body}\n_ => {{\n}}\n}}", self.looked_at(&v)));
            }
            e => {
                let c = self.expr(e);
                let body = self.block(|s| s.nested(rest, yes));
                self.emit(format!("if {} {body}", c.s));
            }
        }
    }

    /// The pattern of an arm, its conditions, and its block.
    pub fn arm(&mut self, pat: &ast::Pat, f: impl FnOnce(&mut Self)) -> (String, Vec<String>, String) {
        let mut head = (String::new(), Vec::new());
        let body = self.block(|s| {
            s.pattern = Some(HashMap::new());
            let p = s.pat(pat, false);
            s.pattern = None;
            head = (p.text, p.guards);
            for a in p.after {
                s.emit(a);
            }
            f(s);
        });
        (head.0, head.1, body)
    }

    fn let_else(&mut self, pat: &ast::Pat, init: &ast::Expr, other: &ast::BlockExpr) {
        // `let Some(x) = o else { .. }` is `orelse`.
        if let ast::Pat::TupleStructPat(t) = pat
            && t.path().is_some_and(|p| p.syntax().text() == "Some")
            && let Some(ast::Pat::IdentPat(x)) = t.fields().next()
            && x.pat().is_none() && x.ref_token().is_none()
            && self.type_of(init).is_some_and(|t| t.as_adt().is_some_and(|a| a.name(self.port.db).as_str() == "Option"))
        {
            let v = self.argument(init);
            let o = self.block(|s| s.statements(other, &Dest::Discard));
            let ty = self.port.sema.type_of_binding_in_pat(&x).and_then(|t| self.port.ty(&t)).map_or(String::new(), |t| self.annotation(&t, &v.s));
            let word = if x.mut_token().is_some() { "var" } else { "let" };
            let own = self.declare(&x.name().unwrap().text(), false);
            return self.emit(format!("{word} {own}{ty} = {} orelse {o};", v.p()));
        }
        let mut looked = vec![init.clone()];
        while let Some(e) = looked.pop() {
            match e {
                ast::Expr::RefExpr(r) => self.keep_temporary(&r.expr().unwrap()),
                ast::Expr::TupleExpr(t) => looked.extend(t.fields()),
                _ => {}
            }
        }
        let v = self.expr(init);
        // Every name of the pattern gets its value in the arm.
        let names: Vec<ast::IdentPat> = pat.syntax().descendants().filter_map(ast::IdentPat::cast).filter(|p| self.port.sema.resolve_bind_pat_to_const(p).is_none()).collect();
        let mut seen = HashSet::new();
        let mut outer = Vec::new();
        for n in &names {
            let raw = n.name().unwrap().text().to_string();
            if !seen.insert(raw.clone()) {
                continue;
            }
            let own = self.fresh(&raw);
            match self.port.sema.type_of_binding_in_pat(n).and_then(|t| self.port.ty(&t)) {
                Some(t) => self.emit(format!("var {own}: {t};")),
                None => self.problem("type of a name", n),
            }
            outer.push((raw, own));
        }
        let (head, guards, body) = self.arm(pat, |s| {
            for (raw, own) in &outer {
                let l = s.local(raw).unwrap().clone();
                s.emit(format!("{own} = {}{};", if l.behind { "*" } else { "" }, l.name));
            }
        });
        let g = if guards.is_empty() { String::new() } else { format!(" if {}", guards.join(" and ")) };
        let o = self.block(|s| s.statements(other, &Dest::Discard));
        self.emit(format!("match {} {{\n{head}{g} => {body}\n_ => {o}\n}}", self.looked_at(&v)));
        for (raw, own) in outer {
            self.scopes.push((raw, Local::new(own, false)));
        }
    }

    pub fn match_(&mut self, m: &ast::MatchExpr, dest: &Dest) {
        if let Some(e) = m.expr().filter(|e| matches!(e, ast::Expr::MethodCallExpr(_)) && self.type_of(e).is_some_and(|t| self.port.borrows(&t)))
            && m.match_arm_list().is_some_and(|l| l.arms().any(|a| a.guard().is_some()))
        {
            self.keep_in_chain(&e);
        }
        let mut v = self.scrutinee(m);
        let arms: Vec<ast::MatchArm> = m.match_arm_list().into_iter().flat_map(|l| l.arms()).collect();
        // A guard that needs statements ends one `match`, and the rest is another.
        let mut parts: Vec<Vec<(String, Vec<String>, String)>> = vec![Vec::new()];
        let label = self.fresh("once");
        self.loops.push(Loop { of: None, label: label.clone(), used: false, wrapper: true, dest: Dest::Discard });
        for a in &arms {
            let mut split = false;
            let (pat, guard, body) = (a.pat().unwrap(), a.guard().and_then(|g| g.condition()), a.expr().unwrap());
            let mut extra = None;
            let own = label.clone();
            let (head, mut guards, text) = self.arm(&pat, |s| {
                if let Some(g) = &guard {
                    let has_let = g.syntax().descendants().any(|d| ast::LetExpr::can_cast(d.kind()));
                    let (c, lines) = s.inside(|s| if has_let { Val { s: String::new(), ty: None, atom: true } } else { s.expr(g) });
                    if has_let || !lines.is_empty() || !s.out.is_empty() {
                        split = true;
                        let conditions = Self::conditions(g);
                        let d = dest.clone();
                        s.conditions_then(&conditions, &mut |s| {
                            s.into(&body, &d);
                            if !matches!((&d, &s.leave), (Dest::Return, Leave::Function)) {
                                s.leave_loop(&own, "break");
                            }
                        }, None, false);
                        return;
                    }
                    extra = Some(c.p());
                }
                s.arm_body(&body, dest);
            });
            guards.extend(extra);
            if a.guard().is_none() && Some(a) == arms.last() && matches!(pat, ast::Pat::SlicePat(_)) {
                // Rust knows that nothing else is left.
                guards.clear();
            }
            parts.last_mut().unwrap().push((head, guards, text));
            if split {
                parts.push(Vec::new());
            }
        }
        let l = self.loops.pop().unwrap();
        if parts.last().is_some_and(|p| p.is_empty()) && parts.len() > 1 {
            parts.pop();
        }
        if parts.len() > 1 {
            let place = v.s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '*'));
            if !place {
                v = self.stash(&v, "seen");
            }
        } else {
            self.used.remove(&label);
        }
        let count = parts.len();
        let mut texts = Vec::new();
        for (i, p) in parts.into_iter().enumerate() {
            let mut t = format!("match {} {{\n", self.looked_at(&v));
            let last = i + 1 == count;
            let open = self.covers(&p, &v.ty);
            let arms = p.len();
            for (k, (head, guards, body)) in p.into_iter().enumerate() {
                let g = if guards.is_empty() { String::new() } else { format!(" if {}", guards.join(" and ")) };
                // The arm that asks more goes on if its answer is no.
                let asks = k + 1 == arms && !last;
                let returns = matches!((dest, &self.leave), (Dest::Return, Leave::Function));
                let body = if last || asks || returns || !body.ends_with("\n}") || count == 1 { body } else {
                    // What was done ends the whole.
                    format!("{}\nbreak {label};\n}}", &body[..body.len() - 2])
                };
                t += &format!("{head}{g} => {body}\n");
            }
            if !last && !open {
                t += "_ => {\n}\n";
            }
            if last && !open && count > 1 {
                t += "_ => {\ntrap(\"one of the arms is taken\");\n}\n";
            }
            texts.push(t + "}");
        }
        if count > 1 {
            let _ = l;
            // With a `return` in every arm, nothing comes after them.
            let end = if matches!((dest, &self.leave), (Dest::Return, Leave::Function)) { "trap(\"one of the arms is taken\");" } else { "break;" };
            let label = if texts.iter().any(|t| t.contains(&format!("break {label};"))) { format!("label {label} ") } else { String::new() };
            self.emit(format!("{label}loop {{\n{}\n{end}\n}}", texts.join("\n")));
        } else {
            self.emit(texts.pop().unwrap());
        }
    }
    fn arm_body(&mut self, body: &ast::Expr, dest: &Dest) {
        match body {
            ast::Expr::BlockExpr(b) if b.label().is_none() && b.unsafe_token().is_none() => self.statements(b, dest),
            e => self.into(e, dest),
        }
    }

    /// The method that an operator is, if a type of the program has it.
    fn own_operator(&self, b: &ast::BinExpr) -> Option<String> {
        let f = self.port.sema.resolve_bin_expr(b)?;
        let t = self.type_of(&b.lhs()?)?.strip_references();
        (t.as_adt().is_some_and(|a| self.port.is_ours(a))).then(|| f.name(self.port.db).as_str().to_string())
    }

    fn assign(&mut self, b: &ast::BinExpr) {
        let (l, r) = (b.lhs().unwrap(), b.rhs().unwrap());
        let Some(BinaryOp::Assignment { op }) = b.op_kind() else { return };
        let ty = self.type_of(&l);
        match op {
            None => {
                if matches!(l, ast::Expr::UnderscoreExpr(_)) {
                    return self.into(&r, &Dest::Discard);
                }
                if let ast::Expr::TupleExpr(t) = &l {
                    let v = self.argument(&r);
                    let names: Vec<String> = t.fields().map(|_| self.fresh("part")).collect();
                    let shown = v.ty.as_ref().and_then(|t| self.port.ty(t)).map_or(String::new(), |t| self.annotation(&t, &v.s));
                    self.emit(format!("let ({}){shown} = {};", names.join(", "), v.s));
                    for (f, n) in t.fields().zip(names) {
                        if !matches!(f, ast::Expr::UnderscoreExpr(_)) {
                            let p = self.expr(&f);
                            self.emit(format!("{} = {n};", p.s));
                        }
                    }
                    return;
                }
                if Self::is_statement(&r) {
                    let place = self.expr(&l);
                    return self.into(&r, &Dest::Var(place.s));
                }
                let v = self.argument(&r);
                let place = self.expr(&l);
                self.emit(format!("{} = {};", place.s, v.s));
            }
            Some(op) => {
                let v = self.argument(&r);
                let place = self.expr(&l);
                if let Some(name) = self.own_operator(b) {
                    return self.emit(format!("{}.{name}({});", place.s.strip_prefix('*').map(str::to_string).unwrap_or(place.p()), v.s));
                }
                if ty.as_ref().is_some_and(|t| self.is_string(t)) {
                    return self.emit(format!("{}.push_str({});", place.p(), v.s));
                }
                if ty.as_ref().is_some_and(|t| t.is_bool()) {
                    // Both sides are looked at, as in Rust.
                    let v = self.plain(v);
                    let v = if v.atom && !v.s.contains('(') { v } else { self.stash(&v, "also") };
                    let word = match op {
                        ast::ArithOp::BitOr => "or",
                        ast::ArithOp::BitAnd => "and",
                        _ => "!=",
                    };
                    return self.emit(format!("{} = {} {word} {};", place.s, place.p(), v.p()));
                }
                let v = self.plain(v);
                self.emit(format!("{} {op}= {};", place.s, v.s));
            }
        }
    }

    // ---- expressions ----

    /// Whether this is what `write!` gives, which here is nothing.
    pub fn is_writing(&self, t: &Type<'db>) -> bool {
        t.as_adt_with_args().is_some_and(|(a, args)| a.name(self.port.db).as_str() == "Result" && matches!(args.get(1), Some(Some(e)) if e.as_adt().is_some_and(|e| e.name(self.port.db).as_str() == "Error" && !self.port.is_ours(e))))
    }

    pub fn type_of(&self, e: &ast::Expr) -> Option<Type<'db>> {
        self.port.sema.type_of_expr(e).map(|t| t.original)
    }
    /// The type that is wanted where it stands.
    pub fn wanted(&self, e: &ast::Expr) -> Option<Type<'db>> {
        self.port.sema.type_of_expr(e).map(|t| t.adjusted())
    }
    pub fn is_string(&self, t: &Type<'db>) -> bool {
        self.adt(t).as_deref() == Some("String")
    }
    /// The name of a struct or an enum that is not one of the program, without the borrows around it.
    pub fn adt(&self, t: &Type<'db>) -> Option<String> {
        let t = t.strip_references();
        let a = t.as_adt()?;
        if self.port.is_ours(a) { None } else { Some(a.name(self.port.db).as_str().to_string()) }
    }

    /// A number behind a borrow, as a number.
    pub fn plain(&self, v: Val<'db>) -> Val<'db> {
        let mut v = v;
        while let Some(t) = v.ty.clone()
            && let Some((inner, _)) = t.as_reference()
            && !inner.is_str() && inner.as_slice().is_none()
        {
            v = Val { s: format!("*{}", v.p()), ty: Some(inner), atom: false };
        }
        v
    }

    /// An expression where a value is expected, with what Rust does to it without a word.
    pub fn argument(&mut self, e: &ast::Expr) -> Val<'db> {
        if let ast::Expr::ParenExpr(p) = e {
            return self.argument(&p.expr().unwrap());
        }
        let info = self.port.sema.type_of_expr(e);
        let v = self.expr(e);
        let Some(info) = info else { return v };
        // Rust copies a closure that can be copied. Here another one calls it.
        if let ast::Expr::PathExpr(_) = e
            && info.original.is_closure() && (info.original.is_copy(self.port.db) || self.local(&e.syntax().text().to_string()).is_some_and(|l| !l.given.is_empty()))
            && v.s.trim_start_matches('*').chars().all(|c| c.is_alphanumeric() || c == '_')
            && let Some(c) = info.original.as_callable(self.port.db)
        {
            let name = v.s.trim_start_matches('*').to_string();
            let given = self.scopes.iter().rev().find(|l| l.1.name == name).map(|l| l.1.given.clone()).unwrap_or_default();
            let names: Vec<String> = (0..c.params().len()).map(|_| self.fresh("x")).collect();
            let params: Vec<String> = c.params().iter().zip(&names).map(|(p, n)| format!("{n}: {}", self.port.ty(p.ty()).map_or("_".into(), |t| self.port.taken(&t)))).collect();
            let ret = c.return_type();
            let r = if ret.is_unit() { String::new() } else { format!(" -> {}", self.port.ty(&ret).unwrap_or("_".into())) };
            let word = if ret.is_unit() { "" } else { "return " };
            let (captures, args) = if given.is_empty() { (format!("&{name}"), names.clone()) } else {
                (given.iter().map(|g| if g.0.starts_with("&mut") { format!("&mut {}", g.1) } else if g.0.starts_with('&') { format!("&{}", g.1) } else { g.1.clone() }).collect::<Vec<_>>().join(", "),
                 names.iter().cloned().chain(given.iter().map(|g| g.0.clone())).collect())
            };
            return Val { s: format!("fn [{captures}] ({}){r} {{\n{word}{name}({});\n}}", params.join(", "), args.join(", ")), ..v };
        }
        match info.adjusted {
            Some(to) if !info.original.is_never() => self.fitted(v, &info.original, &to),
            _ => v,
        }
    }

    pub fn fitted(&mut self, v: Val<'db>, from: &Type<'db>, to: &Type<'db>) -> Val<'db> {
        let with = |s: String, atom: bool| Val { s, ty: Some(to.clone()), atom };
        if to.is_raw_ptr() && from.is_reference() {
            return with(format!("{}.from({})", self.port.library("core.ptr.Ptr"), v.s), true);
        }
        let Some((want, mutable)) = to.as_reference() else { return v };
        let mutable = mutable.is_mut();
        let Some((mut have, _)) = from.as_reference() else { return v };
        if want.as_slice().is_some() && (v.s.starts_with("TABLE_") && v.s.ends_with(".span()") || v.s == "[].span()" || v.s == "[].span_mut()" || v.s.starts_with("b\"")) {
            return with(v.s, true);
        }
        // How many borrows are around it.
        let mut depth = 0;
        let same = |a: &Type<'db>, b: &Type<'db>| self.port.ty(a) == self.port.ty(b);
        while !same(&have, &want)
            && let Some((inner, _)) = have.as_reference()
        {
            have = inner;
            depth += 1;
        }
        // `&x` without its borrow.
        let simple = |p: &str| p.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'));
        let bare = |v: &Val| match v.s.strip_prefix("&mut *").or(v.s.strip_prefix("&*")) {
            Some(p) if simple(p) => return Some(p.to_string()),
            _ => match v.s.strip_prefix('&') {
            Some(p) if !p.starts_with("mut ") && !p.starts_with('&') && !p.starts_with(' ') => Some(p.to_string()),
                _ => v.s.strip_prefix("&mut ").map(str::to_string),
            },
        };
        if want.is_str() {
            if have.is_str() {
                return if depth > 0 { with(format!("{}{}", "*".repeat(depth), v.p()), false) } else { v };
            }
            return match bare(&v) {
                Some(p) => with(format!("{p}.as_str()"), true),
                None => with(format!("{}.as_str()", v.p()), true),
            };
        }
        if want.as_slice().is_some() {
            if have.as_slice().is_some() {
                return if depth > 0 { with(format!("{}{}", "*".repeat(depth), v.p()), false) } else { v };
            }
            let word = if mutable { "span_mut" } else { "span" };
            return match bare(&v) {
                Some(p) => with(format!("{p}.{word}()"), true),
                None => with(format!("{}.{word}()", v.p()), true),
            };
        }
        if want.as_dyn_trait().is_some() || want.is_closure() {
            // `self` stays where it is.
            if from.as_reference().is_some_and(|x| x.1.is_mut()) && simple(&v.s) && !v.s.is_empty() && !want.is_closure() && want.as_dyn_trait().is_some_and(|t| self.port.item(t).is_some()) {
                return with(format!("&{}*{}", if mutable { "mut " } else { "" }, v.s), false);
            }
            return v;
        }
        if same(&have, &want) {
            // An exclusive borrow that somebody only looks at.
            if depth == 0 && !mutable && from.as_reference().is_some_and(|x| x.1.is_mut()) && simple(&v.s) && !v.s.is_empty() {
                return with(format!("&*{}", v.s), false);
            }
            return if depth > 0 { with(format!("{}{}", "*".repeat(depth), v.p()), false) } else { v };
        }
        // Through `Rc`, `Box`, `Ref` and the like.
        let m = if mutable { "mut " } else { "" };
        match bare(&v) {
            // `x` in `&*x` is a borrow itself.
            Some(p) if depth == 0 && (v.s.starts_with("&*") || v.s.starts_with("&mut *")) => with(format!("&{m}**{p}"), false),
            Some(p) if depth == 0 => with(format!("&{m}*{p}"), false),
            _ => with(format!("&{m}*{}{}", "*".repeat(depth + 1), v.p()), false),
        }
    }

    /// Several expressions, the first one first.
    pub fn operands(&mut self, list: &[ast::Expr]) -> Vec<Val<'db>> {
        self.in_order(list, true)
    }
    fn in_order(&mut self, list: &[ast::Expr], fit: bool) -> Vec<Val<'db>> {
        let mut done: Vec<(Val<'db>, Vec<String>)> = Vec::new();
        for e in list {
            let (v, lines) = self.inside(|s| if fit { s.argument(e) } else { s.expr(e) });
            done.push((v, lines));
        }
        let last = done.iter().rposition(|d| !d.1.is_empty());
        let mut out = Vec::new();
        for (i, (v, lines)) in done.into_iter().enumerate() {
            for l in lines {
                self.emit(l);
            }
            // What was calculated before statements that come later keeps its place.
            let stable = v.s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '&' | '*' | ' ' | '"' | '\''));
            out.push(if last.is_some_and(|l| i < l) && !stable { self.stash(&v, "first") } else { v });
        }
        out
    }

    pub fn expr(&mut self, e: &ast::Expr) -> Val<'db> {
        if let Some((_, v)) = self.held.iter().find(|h| h.0 == *e.syntax()) {
            return v.clone();
        }
        let ty = self.type_of(e);
        let val = |s: String, atom: bool| Val { s, ty: ty.clone(), atom };
        match e {
            ast::Expr::ParenExpr(p) => self.expr(&p.expr().unwrap()),
            ast::Expr::Literal(l) => {
                let s = self.literal(l, ty.as_ref());
                val(s, true)
            }
            ast::Expr::PathExpr(p) => self.path(p, ty),
            ast::Expr::FieldExpr(f) if !self.aliases.is_empty() && let Some(l) = {
                let text: String = f.syntax().text().to_string().split_whitespace().collect();
                self.aliases.iter().rev().find(|a| a.0 == text).map(|a| a.1.clone())
            } => {
                if l.behind { val(format!("*{}", l.name), false) } else { val(l.name, true) }
            }
            ast::Expr::FieldExpr(f) => {
                let base = self.expr(&f.expr().unwrap());
                let name = match self.port.sema.resolve_field(f) {
                    Some(either) => either.either(|x| self.port.field(x), |t| t.index.to_string()),
                    None => {
                        self.problem("field", f);
                        f.name_ref().map(|n| n.text().to_string()).unwrap_or_default()
                    }
                };
                // Fields are found through borrows.
                let b = base.s.strip_prefix('*').filter(|b| b.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')).map(str::to_string).unwrap_or_else(|| base.p());
                val(format!("{b}.{name}"), true)
            }
            ast::Expr::RefExpr(r) => self.reference(r, ty),
            ast::Expr::PrefixExpr(p) => {
                let inner = p.expr().unwrap();
                match p.op_kind() {
                    Some(UnaryOp::Not) => {
                        let v = self.expr(&inner);
                        let v = self.plain(v);
                        if ty.as_ref().is_some_and(|t| t.is_bool()) { val(format!("not {}", v.p()), false) } else { val(format!("~{}", v.p()), false) }
                    }
                    Some(UnaryOp::Neg) => {
                        let v = self.expr(&inner);
                        let v = self.plain(v);
                        val(format!("-{}", v.p()), false)
                    }
                    _ => {
                        let v = self.expr(&inner);
                        let of = self.type_of(&inner);
                        // Text and views are not behind anything.
                        if ty.as_ref().is_some_and(|t| t.is_str() || t.as_slice().is_some()) {
                            if of.as_ref().is_some_and(|t| t.is_reference()) {
                                return Val { ty: of, ..v };
                            }
                            if ty.as_ref().is_some_and(|t| t.is_str()) && of.as_ref().is_some_and(|t| matches!(self.kind(t).as_str(), "Rc" | "Box")) {
                                return val(format!("{}.as_str()", v.p()), true);
                            }
                            return v;
                        }
                        if let Some(b) = v.s.strip_prefix('&').filter(|b| !b.starts_with("mut ") && !b.starts_with('&')) {
                            return val(b.to_string(), v.atom);
                        }
                        // What a box holds is taken out of it.
                        let used = p.syntax().parent().is_some_and(|x| {
                            let k = x.kind();
                            !(ast::FieldExpr::can_cast(k) || ast::MethodCallExpr::can_cast(k) || ast::RefExpr::can_cast(k) || ast::IndexExpr::can_cast(k) || ast::MatchExpr::can_cast(k) || ast::LetExpr::can_cast(k) || ast::PrefixExpr::can_cast(k) || ast::ParenExpr::can_cast(k))
                                && !ast::BinExpr::cast(x).is_some_and(|b| !matches!(b.op_kind(), Some(BinaryOp::Assignment { op: None })) || b.lhs().is_some_and(|l| l.syntax() == p.syntax()))
                        });
                        if used && of.as_ref().is_some_and(|t| !t.is_reference() && self.kind(t) == "Box") && ty.as_ref().is_some_and(|t| !t.is_copy(self.port.db)) {
                            return val(format!("{}.into_inner()", v.p()), true);
                        }
                        val(format!("*{}", v.p()), false)
                    }
                }
            }
            ast::Expr::BinExpr(b) => self.binary(b, ty),
            ast::Expr::CastExpr(c) => self.cast(c, ty),
            ast::Expr::CallExpr(c) => self.call(c, ty),
            ast::Expr::MethodCallExpr(m) => self.method(m, ty),
            ast::Expr::IndexExpr(i) => self.index(i, ty),
            ast::Expr::TupleExpr(t) => {
                let parts = self.operands(&t.fields().collect::<Vec<_>>());
                if parts.is_empty() {
                    return val("()".into(), true);
                }
                val(format!("({})", parts.iter().map(|p| p.s.clone()).collect::<Vec<_>>().join(", ")), true)
            }
            ast::Expr::ArrayExpr(a) if a.syntax().parent().and_then(ast::MethodCallExpr::cast).and_then(|m| m.name_ref()).is_some_and(|n| n.text() == "iter")
                && matches!(a.kind(), ast::ArrayExprKind::ElementList(_))
                && a.syntax().parent().and_then(|p| p.parent()).is_some_and(|p| ast::MethodCallExpr::can_cast(p.kind()) || ast::ForExpr::can_cast(p.kind())) =>
            {
                // It has to be there while somebody goes over it.
                let ast::ArrayExprKind::ElementList(l) = a.kind() else { unreachable!() };
                let parts = self.operands(&l.collect::<Vec<_>>());
                let v = val(format!("[{}]", crate::calls::join(&parts)), true);
                self.stash(&v, "few")
            }
            ast::Expr::ArrayExpr(a) => match a.kind() {
                ast::ArrayExprKind::ElementList(l) => {
                    let mut parts = self.operands(&l.collect::<Vec<_>>());
                    if let Some(p) = parts.first_mut()
                        && p.s.chars().all(|c| c.is_ascii_digit())
                        && let Some(t) = p.ty.as_ref().and_then(|t| self.port.ty(t))
                    {
                        p.s = format!("{}_{t}", p.s);
                    }
                    val(format!("[{}]", parts.iter().map(|p| p.s.clone()).collect::<Vec<_>>().join(", ")), true)
                }
                ast::ArrayExprKind::Repeat { initializer, repeat } => {
                    // What cannot be copied has to be a constant.
                    if let Some(ast::Expr::BlockExpr(b)) = &initializer
                        && b.const_token().is_some()
                        && let Some(inner) = b.stmt_list().and_then(|l| l.tail_expr())
                    {
                        let v = self.argument(&inner);
                        let n = self.type_of(e).and_then(|t| t.as_array(self.port.db)).map_or(0, |t| t.1);
                        return val(format!("[{}]", vec![v.s; n].join(", ")), true);
                    }
                    let parts = self.operands(&[initializer.unwrap(), repeat.unwrap()]);
                    val(format!("[{}; {}]", parts[0].s, parts[1].s), true)
                }
            },
            ast::Expr::RecordExpr(r) => self.record(r, ty),
            ast::Expr::RangeExpr(r) => self.range(r, ty),
            ast::Expr::TryExpr(t) => self.attempt(t, ty),
            ast::Expr::MacroExpr(m) => self.macro_(&m.macro_call().unwrap(), ty),
            ast::Expr::ClosureExpr(c) => self.closure(c),
            ast::Expr::IfExpr(i) => match self.choice(i) {
                Some(v) => v,
                None => self.through_variable(e, ty),
            },
            ast::Expr::MatchExpr(_) | ast::Expr::BlockExpr(_) | ast::Expr::LoopExpr(_) => self.through_variable(e, ty),
            ast::Expr::ReturnExpr(_) | ast::Expr::BreakExpr(_) | ast::Expr::ContinueExpr(_) | ast::Expr::WhileExpr(_) | ast::Expr::ForExpr(_) => {
                self.into(e, &Dest::Discard);
                val(String::new(), true)
            }
            ast::Expr::LetExpr(l) => {
                // A question with a pattern, whose names nobody needs.
                let v = self.expr(&l.expr().unwrap());
                let p = self.pat(&l.pat().unwrap(), false);
                val(format!("{} is {}", v.p(), p.text), false)
            }
            other => {
                self.problem("expression", other);
                val("todo()".into(), true)
            }
        }
    }

    pub fn through_variable(&mut self, e: &ast::Expr, ty: Option<Type<'db>>) -> Val<'db> {
        if ty.as_ref().is_some_and(|t| t.is_unit() || t.is_never() || self.is_writing(t)) {
            self.into(e, &Dest::Discard);
            return Val { s: String::new(), ty, atom: true };
        }
        // What is wanted may be more than what the first arm gives.
        let shown = self.wanted(e).and_then(|t| self.port.ty(&t)).or_else(|| ty.as_ref().and_then(|t| self.port.ty(t)));
        let Some(t) = shown else {
            self.problem("type of a block", e);
            return Val { s: "todo()".into(), ty, atom: true };
        };
        let t = self.says(e, t);
        let name = self.fresh("value");
        if let Some(m) = self.value_match(e) {
            self.emit(format!("let {name}: {t} = {m};"));
        } else {
            self.emit(format!("var {name}: {t};"));
            self.into(e, &Dest::Var(name.clone()));
        }
        Val { s: name, ty, atom: true }
    }

    pub fn literal(&mut self, l: &ast::Literal, ty: Option<&Type<'db>>) -> String {
        match l.kind() {
            ast::LiteralKind::String(s) => quoted(&s.value().map(|v| v.to_string()).unwrap_or_default()),
            ast::LiteralKind::ByteString(s) => {
                let v = s.value().map(|v| v.to_vec()).unwrap_or_default();
                let mut out = String::from("b\"");
                for b in v {
                    match b {
                        b'\n' => out += "\\n",
                        b'\t' => out += "\\t",
                        b'\r' => out += "\\r",
                        b'"' => out += "\\\"",
                        b'\\' => out += "\\\\",
                        0x20..=0x7e => out.push(b as char),
                        _ => out += &format!("\\x{b:02x}"),
                    }
                }
                out + "\""
            }
            ast::LiteralKind::IntNumber(n) => {
                let suffix = n.suffix().map(str::to_string);
                let text = n.syntax().text().to_string();
                let digits = suffix.as_ref().map_or(text.as_str(), |s| text.strip_suffix(s.as_str()).unwrap().trim_end_matches('_'));
                let digits = digits.to_lowercase();
                if ty.is_some_and(|t| t.is_float()) {
                    return format!("{digits}.0");
                }
                // Nothing says what a number in a tuple is but the tuple.
                let alone = l.syntax().parent().and_then(|p| p.parent()).is_some_and(|p| ast::TupleExpr::can_cast(p.kind())) || l.syntax().parent().is_some_and(|p| ast::TupleExpr::can_cast(p.kind()));
                match suffix.or_else(|| ty.filter(|_| alone).and_then(|t| self.port.ty(t)).filter(|t| t != "i32")) {
                    Some(s) => format!("{digits}_{s}"),
                    None => digits,
                }
            }
            ast::LiteralKind::FloatNumber(n) => {
                let t = n.syntax().text().to_string();
                let t = t.trim_end_matches("f64").trim_end_matches("f32").trim_end_matches('_').to_string();
                let t = if t.ends_with('.') { t + "0" } else { t };
                if ty.and_then(|t| self.port.ty(t)).as_deref() == Some("f32") { format!("{t}_f32") } else { t }
            }
            ast::LiteralKind::Char(c) => match c.value() {
                Ok(c) => one_char(c),
                Err(_) => c.syntax().text().to_string(),
            },
            ast::LiteralKind::Byte(b) => match b.value() {
                Ok(b) if (0x20..0x7f).contains(&b) && b != b'\'' && b != b'\\' => format!("b'{}'", b as char),
                Ok(b) => match b {
                    b'\n' => "b'\\n'".into(),
                    b'\t' => "b'\\t'".into(),
                    b'\r' => "b'\\r'".into(),
                    b'\'' => "b'\\''".into(),
                    b'\\' => "b'\\\\'".into(),
                    0 => "b'\\0'".into(),
                    b => format!("b'\\x{b:02x}'"),
                },
                Err(_) => b.syntax().text().to_string(),
            },
            ast::LiteralKind::Bool(b) => b.to_string(),
            ast::LiteralKind::CString(_) => {
                self.problem("text of C", l);
                "\"\"".into()
            }
        }
    }

    fn path(&mut self, p: &ast::PathExpr, ty: Option<Type<'db>>) -> Val<'db> {
        let path = p.path().unwrap();
        let text = path.syntax().text().to_string();
        let val = |s: String, atom: bool| Val { s, ty: ty.clone(), atom };
        if path.qualifier().is_none()
            && let Some(l) = self.local(&text)
        {
            if self.lists.contains(&text) {
                return val(format!("{}.into_iter()", l.name), true);
            }
            return if l.behind { val(format!("*{}", l.name), false) } else { val(l.name.clone(), true) };
        }
        if text == "self" {
            return val("self".into(), true);
        }
        if text.ends_with("consts::ARCH") || text.ends_with("consts::OS") {
            let n = text.rsplit("::").next().unwrap();
            return val(self.port.library(&format!("opc.support.{n}")), true);
        }
        match self.port.sema.resolve_path(&path) {
            // What makes a value, as a function.
            Some(PathResolution::Def(ModuleDef::EnumVariant(_) | ModuleDef::Adt(_)) | PathResolution::SelfType(_)) if ty.as_ref().is_some_and(|t| t.as_adt().is_none()) => {
                let Some(c) = ty.as_ref().and_then(|t| t.as_callable(self.port.db)) else {
                    self.problem("path", p);
                    return val("todo()".into(), true);
                };
                let s = self.wrapping(&path, c.params().iter().map(|p| p.ty().clone()).collect(), c.return_type());
                val(s, true)
            }
            Some(PathResolution::Def(ModuleDef::EnumVariant(v))) => val(self.variant(v), true),
            Some(PathResolution::Def(d @ (ModuleDef::Const(_) | ModuleDef::Static(_)))) => {
                if let Some(n) = self.port.item(d) {
                    return val(n, true);
                }
                let last = path.segment().and_then(|s| s.name_ref()).map(|n| n.text().to_string()).unwrap_or_default();
                match path.qualifier() {
                    Some(q) => {
                        let q = self.owner(&q);
                        val(format!("{q}.{last}"), true)
                    }
                    None => {
                        self.problem("constant", p);
                        val(last, true)
                    }
                }
            }
            Some(PathResolution::Def(ModuleDef::Function(f))) => {
                let v = self.function_value(f, &path);
                val(v, true)
            }
            Some(PathResolution::Def(ModuleDef::Adt(a))) => val(format!("{}()", self.port.item(a).unwrap_or(text)), true),
            Some(PathResolution::ConstParam(c)) => val(c.name(self.port.db).as_str().to_string(), true),
            _ => {
                self.problem("path", p);
                val(text.replace("::", "."), true)
            }
        }
    }

    /// The type in front of a name, as `Self` in `Self::X`.
    pub fn owner(&mut self, q: &ast::Path) -> String {
        let text = q.syntax().text().to_string();
        match self.port.sema.resolve_path(q) {
            Some(PathResolution::Def(ModuleDef::Adt(a))) => {
                let args: Vec<String> = q.segment().and_then(|s| s.generic_arg_list()).into_iter().flat_map(|l| l.generic_args()).filter_map(|a| if let ast::GenericArg::TypeArg(t) = a { t.ty() } else { None }).map(|t| self.port.written(&t)).collect();
                let name = self.port.item(a).or_else(|| self.port.known(a.name(self.port.db).as_str())).unwrap_or_else(|| text.clone());
                if args.is_empty() || args.iter().any(|a| a == "_") { name } else { format!("{name}[{}]", args.join(", ")) }
            }
            Some(PathResolution::Def(ModuleDef::TypeAlias(a))) => self.port.item(a).or_else(|| self.port.known(a.name(self.port.db).as_str())).unwrap_or(text),
            Some(PathResolution::Def(ModuleDef::Trait(t))) => self.port.item(t).unwrap_or(text),
            Some(PathResolution::SelfType(_)) => "Self".into(),
            _ => text.replace("::", "."),
        }
    }

    pub fn variant(&mut self, v: ra_ap_hir::EnumVariant) -> String {
        let e = v.parent_enum(self.port.db);
        let own = crate::names::snake(v.name(self.port.db).as_str());
        let name = self.port.item(e).or_else(|| self.port.known(e.name(self.port.db).as_str())).unwrap_or_else(|| {
            self.port.problem(format!("enum {}", e.name(self.port.db).as_str()));
            "Unknown".into()
        });
        let own = match own.as_str() {
            "ok" | "err" | "some" | "none" | "less" | "equal" | "greater" => own,
            _ => own,
        };
        format!("{name}.{own}")
    }

    /// Whether something is the same whenever it is calculated.
    fn is_fixed(&self, e: &ast::Expr) -> bool {
        match e {
            ast::Expr::Literal(_) => true,
            ast::Expr::ParenExpr(p) => self.is_fixed(&p.expr().unwrap()),
            ast::Expr::PrefixExpr(p) => p.op_kind() == Some(UnaryOp::Neg) && self.is_fixed(&p.expr().unwrap()),
            ast::Expr::RefExpr(r) => r.mut_token().is_none() && r.expr().is_some_and(|e| self.is_fixed(&e)),
            ast::Expr::TupleExpr(t) => t.fields().all(|f| self.is_fixed(&f)),
            ast::Expr::ArrayExpr(a) => match a.kind() {
                ast::ArrayExprKind::ElementList(mut l) => l.all(|f| self.is_fixed(&f)),
                _ => false,
            },
            ast::Expr::PathExpr(p) => p.path().is_some_and(|p| self.local(&p.syntax().text().to_string()).is_none() && matches!(self.port.sema.resolve_path(&p), Some(PathResolution::Def(ModuleDef::Const(_) | ModuleDef::Static(_) | ModuleDef::EnumVariant(_) | ModuleDef::Function(_))))),
            ast::Expr::CallExpr(c) => {
                matches!(c.expr(), Some(ast::Expr::PathExpr(p)) if matches!(p.path().and_then(|p| self.port.sema.resolve_path(&p)), Some(PathResolution::Def(ModuleDef::EnumVariant(_) | ModuleDef::Adt(_)))))
                    && Self::arguments_of(c).iter().all(|a| self.is_fixed(a))
            }
            _ => false,
        }
    }
    /// A borrow of an array that never changes: a view of a `static` of its own.
    fn table(&mut self, a: &ast::ArrayExpr) -> Option<String> {
        let ast::ArrayExprKind::ElementList(l) = a.kind() else { return None };
        let all: Vec<ast::Expr> = l.collect();
        if all.is_empty() || !(self.constant || all.iter().all(|e| self.is_fixed(e))) {
            return None;
        }
        let t = self.type_of(&ast::Expr::ArrayExpr(a.clone())).and_then(|t| t.as_array(self.port.db)).and_then(|t| self.port.ty(&t.0))?;
        if !self.constant && self.type_of(&ast::Expr::ArrayExpr(a.clone())).and_then(|t| t.as_array(self.port.db)).is_some_and(|t| !t.0.is_copy(self.port.db)) {
            return None;
        }
        let constant = std::mem::replace(&mut self.constant, true);
        let (values, lines) = self.inside(|s| s.operands(&all));
        self.constant = constant;
        if !lines.is_empty() {
            return None;
        }
        let n = self.port.tables.get() + 1;
        self.port.tables.set(n);
        let name = format!("TABLE_{}_{n}", self.port.here.borrow().to_uppercase());
        let text = format!("static {name}: [{}; {}] = [{}];\n\n", lasting(&t), all.len(), crate::calls::join(&values));
        *self.port.beside.borrow_mut() += &text;
        Some(format!("{name}.span()"))
    }

    fn reference(&mut self, r: &ast::RefExpr, ty: Option<Type<'db>>) -> Val<'db> {
        let inner = r.expr().unwrap();
        let mutable = r.mut_token().is_some();
        let val = |s: String, atom: bool| Val { s, ty: ty.clone(), atom };
        let mut bare = inner.clone();
        while let ast::Expr::ParenExpr(p) = &bare {
            bare = p.expr().unwrap();
        }
        // `&v[a..b]` is a view.
        if let ast::Expr::IndexExpr(i) = &bare
            && self.type_of(&bare).is_some_and(|t| t.is_str() || t.as_slice().is_some())
        {
            let v = self.view(i, mutable);
            return val(v, true);
        }
        if let ast::Expr::ArrayExpr(a) = &bare
            && matches!(a.kind(), ast::ArrayExprKind::ElementList(ref l) if l.clone().count() == 0)
        {
            return val(if mutable { "[].span_mut()" } else { "[].span()" }.into(), true);
        }
        if let ast::Expr::ArrayExpr(a) = &bare
            && !mutable
            && let Some(t) = self.table(a)
        {
            return val(t, true);
        }
        let of = self.type_of(&bare);
        // A piece of a tree that was made here is lent like all others, so it stays.
        if self.port.trees.get() && !mutable
            && matches!(bare, ast::Expr::PathExpr(_))
            && of.as_ref().and_then(|t| self.port.ty(t)).as_deref() == Some("Node")
        {
            let v = self.expr(&bare);
            return val(format!("{}(&{})", self.port.library("opc.tree.kept"), v.p()), true);
        }
        if r.syntax().parent().is_some_and(|p| ast::LetStmt::can_cast(p.kind())) {
            self.keep_temporary(&bare);
        }
        let v = self.expr(&bare);
        // What Rust keeps as long as the variable that borrows it.
        if matches!(bare, ast::Expr::CallExpr(_) | ast::Expr::MacroExpr(_) | ast::Expr::RecordExpr(_) | ast::Expr::MethodCallExpr(_) | ast::Expr::ArrayExpr(_))
            && r.syntax().parent().is_some_and(|p| ast::RecordExprField::can_cast(p.kind()) || ast::LetStmt::can_cast(p.kind()))
            && of.as_ref().is_some_and(|t| !t.is_reference())
            && !self.constant && v.s != "[]"
        {
            let ty = of.as_ref().and_then(|t| self.port.ty(t)).map_or(String::new(), |t| self.annotation(&t, &v.s));
            let own = self.fresh("kept");
            self.emit(format!("{} {own}{ty} = {};", if mutable { "var" } else { "let" }, v.s));
            return val(format!("&{}{own}", if mutable { "mut " } else { "" }), false);
        }
        if of.as_ref().is_some_and(|t| t.is_str() || t.as_slice().is_some()) {
            // `&*text`.
            return if v.ty.as_ref().is_some_and(|t| t.is_reference()) { val(v.s, v.atom) } else {
                if v.s.ends_with(".as_str()") {
                    return val(v.s, true);
                }
                let word = if of.unwrap().is_str() { "as_str" } else if mutable { "span_mut" } else { "span" };
                let s = v.s.strip_prefix('*').map(str::to_string).unwrap_or(v.p());
                val(format!("{s}.{word}()"), true)
            };
        }
        if let Some(b) = v.s.strip_prefix('*').filter(|b| b.chars().all(|c| c.is_alphanumeric() || c == '_')) {
            // `&*x`, where `x` is a borrow already.
            if let Some(l) = self.scopes.iter().rev().find(|l| l.1.name == b)
                && l.1.behind && !mutable
            {
                return val(b.to_string(), true);
            }
        }
        if v.s.is_empty() || v.s == "()" {
            return val("&()".into(), false);
        }
        let space = if v.s.starts_with('&') { " " } else { "" };
        val(format!("&{}{space}{}", if mutable { "mut " } else { "" }, if v.s.starts_with('*') || v.s.starts_with('&') { v.s.clone() } else { v.p() }), false)
    }

    /// Rust keeps what a call has made as long as the variable that a part of it is lent to. Here it needs a name.
    fn keep_temporary(&mut self, e: &ast::Expr) {
        let mut root = e.clone();
        let mut parts = 0;
        if self.held.iter().any(|h| h.0.text_range().start() >= e.syntax().text_range().start() && h.0.text_range().end() <= e.syntax().text_range().end()) {
            return;
        }
        loop {
            root = match &root {
                ast::Expr::ParenExpr(p) => p.expr().unwrap(),
                ast::Expr::FieldExpr(f) => f.expr().unwrap(),
                ast::Expr::IndexExpr(i) => i.base().unwrap(),
                ast::Expr::PrefixExpr(p) if p.op_kind() == Some(UnaryOp::Deref) => p.expr().unwrap(),
                _ => break,
            };
            parts += 1;
        }
        if parts == 0 || !matches!(root, ast::Expr::CallExpr(_) | ast::Expr::MethodCallExpr(_) | ast::Expr::TryExpr(_)) || !self.type_of(&root).is_some_and(|t| !t.is_reference() && !t.is_copy(self.port.db)) {
            return;
        }
        let v = self.expr(&root);
        let own = self.stash(&v, "held");
        self.held.push((root.syntax().clone(), own));
    }

    /// The same for what a chain of calls goes through: whatever comes out of the chain borrows from it.
    pub fn keep_in_chain(&mut self, e: &ast::Expr) {
        let mut at = e.clone();
        loop {
            let owned = matches!(at, ast::Expr::CallExpr(_) | ast::Expr::MethodCallExpr(_) | ast::Expr::TryExpr(_))
                && self.type_of(&at).is_some_and(|t| !t.is_reference() && !t.is_copy(self.port.db) && !self.port.borrows(&t) && !t.impls_iterator(self.port.db));
            if owned {
                if !self.held.iter().any(|h| h.0 == *at.syntax()) {
                    let v = self.expr(&at);
                    let own = self.stash(&v, "held");
                    self.held.push((at.syntax().clone(), own));
                }
                return;
            }
            at = match &at {
                ast::Expr::MethodCallExpr(m) => m.receiver().unwrap(),
                ast::Expr::ParenExpr(p) => p.expr().unwrap(),
                ast::Expr::FieldExpr(f) => f.expr().unwrap(),
                ast::Expr::IndexExpr(i) => i.base().unwrap(),
                ast::Expr::RefExpr(r) => r.expr().unwrap(),
                ast::Expr::PrefixExpr(p) if p.op_kind() == Some(UnaryOp::Deref) => p.expr().unwrap(),
                _ => return,
            };
        }
    }

    /// A part of a text or a list.
    pub fn view(&mut self, i: &ast::IndexExpr, mutable: bool) -> String {
        let base = match i.base().unwrap() {
            // A part of a table.
            ast::Expr::ArrayExpr(a) if !mutable && let Some(t) = self.table(&a) => Val { s: t, ty: self.type_of(&i.base().unwrap()).and_then(|t| t.as_array(self.port.db)).map(|t| ra_ap_hir::Type::new_slice(self.port.db, t.0)), atom: true },
            e => self.expr(&e),
        };
        let ast::Expr::RangeExpr(r) = i.index().unwrap() else {
            let at = self.argument(&i.index().unwrap());
            return format!("{}[{}]", base.p(), at.s);
        };
        let mut base = base;
        if let Some(b) = base.s.strip_prefix('*').filter(|b| b.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))) {
            // It is found through the borrow.
            base = Val { s: b.to_string(), ty: base.ty.clone(), atom: true };
        }
        let whole = r.start().is_none() && r.end().is_none();
        let simple = base.s.trim_start_matches('*').chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'));
        if whole && (simple || !mutable) {
            let b = base.s.strip_prefix('*').map(str::to_string).unwrap_or_else(|| base.p());
            let is_text = base.ty.as_ref().is_some_and(|t| self.is_string(t));
            let is_view = base.ty.as_ref().is_some_and(|t| t.strip_references().as_slice().is_some() || t.strip_references().is_str());
            return if is_view { b } else if is_text { format!("{b}.as_str()") } else { format!("{b}.{}()", if mutable { "span_mut" } else { "span" }) };
        }
        let base = if base.s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.')) || r.end().is_some() { base } else if matches!(i.base().unwrap(), ast::Expr::FieldExpr(_) | ast::Expr::IndexExpr(_)) && base.ty.as_ref().is_some_and(|t| !t.is_reference()) {
            let own = self.fresh("whole");
            self.emit(format!("let {own} = &{}{};", if mutable { "mut " } else { "" }, base.s));
            Val { s: own, ty: base.ty.clone(), atom: true }
        } else {
            let own = self.stash(&base, "whole");
            if mutable && !base.ty.as_ref().is_some_and(|t| t.is_reference()) {
                let last = self.out.pop().unwrap();
                self.emit(last.replacen("let ", "var ", 1));
            }
            own
        };
        let b = base.s.strip_prefix('*').map(str::to_string).unwrap_or_else(|| base.p());
        let mut len = format!("{b}.len()");
        if mutable && r.end().is_none() {
            // The length comes before the exclusive borrow.
            let n = self.fresh("length");
            self.emit(format!("let {n}: usize = {len};"));
            len = n;
        }
        let range = self.bounds_of(&r, &len);
        let is_view = base.ty.as_ref().is_some_and(|t| t.strip_references().as_slice().is_some());
        if mutable && is_view { format!("{b}[{range}]") } else if mutable { format!("{b}.span_mut()[{range}]") } else if base.ty.as_ref().is_some_and(|t| t.strip_references().is_array() || self.kind(&t) == "Vec") { format!("{b}.span()[{range}]") } else { format!("{b}[{range}]") }
    }
    /// `a..b` for something with this length.
    pub fn bounds_of(&mut self, r: &ast::RangeExpr, len: &str) -> String {
        let closed = r.syntax().children_with_tokens().any(|t| t.kind() == ra_ap_syntax::SyntaxKind::DOT2EQ);
        let lo = r.start().map(|e| self.argument(&e).p()).unwrap_or_else(|| "0".into());
        let hi = r.end().map(|e| self.argument(&e).p()).unwrap_or_else(|| len.to_string());
        if closed { format!("{lo}..({hi} + 1)") } else { format!("{lo}..{hi}") }
    }

    fn index(&mut self, i: &ast::IndexExpr, ty: Option<Type<'db>>) -> Val<'db> {
        if ty.as_ref().is_some_and(|t| t.is_str() || t.as_slice().is_some()) {
            let s = self.view(i, false);
            let ty = ty.map(|t| t.add_reference(self.port.db, ra_ap_hir::Mutability::Shared));
            return Val { s, ty, atom: true };
        }
        let of = self.type_of(&i.base().unwrap());
        let kind = of.as_ref().and_then(|t| self.adt(t));
        let v = self.operands(&[i.base().unwrap(), i.index().unwrap()]);
        if matches!(kind.as_deref(), Some("HashMap" | "BTreeMap")) {
            return Val { s: format!("*({}.get({}) orelse trap(\"no such key\"))", v[0].p(), v[1].s), ty, atom: false };
        }
        let b = v[0].s.strip_prefix('*').filter(|b| b.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))).map(str::to_string).unwrap_or_else(|| v[0].p());
        Val { s: format!("{b}[{}]", v[1].s), ty, atom: true }
    }

    fn range(&mut self, r: &ast::RangeExpr, ty: Option<Type<'db>>) -> Val<'db> {
        let closed = r.syntax().children_with_tokens().any(|t| t.kind() == ra_ap_syntax::SyntaxKind::DOT2EQ);
        let ends: Vec<ast::Expr> = r.start().into_iter().chain(r.end()).collect();
        let of = ends.first().and_then(|e| self.type_of(e)).and_then(|t| self.port.ty(&t));
        let v = self.operands(&ends);
        let literal = |s: &str| s.starts_with(|c: char| c.is_ascii_digit()) && s.chars().all(|c| c.is_ascii_hexdigit() || c == 'x' || c == '_') && !s.contains("_u") && !s.contains("_i");
        let mut parts: Vec<String> = v.iter().map(|v| v.p()).collect();
        if let (Some(t), Some(first)) = (of.clone(), parts.first_mut())
            && literal(first)
        {
            *first = format!("{first}_{t}");
        }
        let s = match (r.start().is_some(), r.end().is_some()) {
            (true, true) => format!("{}{}{}", parts[0], if closed { "..=" } else { ".." }, parts[1]),
            (true, false) => {
                let t = ends.first().and_then(|e| self.type_of(e)).and_then(|t| self.port.ty(&t)).unwrap_or("usize".into());
                format!("{}..{t}.MAX", parts[0])
            }
            (false, true) => {
                let t = of.unwrap_or("usize".into());
                format!("0_{t}{}{}", if closed { "..=" } else { ".." }, parts[0])
            }
            // All of something that is asked with it.
            _ => "0..usize.MAX".into(),
        };
        Val { s, ty, atom: false }
    }

    fn record(&mut self, r: &ast::RecordExpr, ty: Option<Type<'db>>) -> Val<'db> {
        let Some(v) = self.port.sema.resolve_variant(r.clone()) else {
            self.problem("struct", r);
            return Val { s: "todo()".into(), ty, atom: true };
        };
        let name = match v {
            Variant::Struct(s) => self.port.item(s).unwrap_or("Unknown".into()),
            Variant::EnumVariant(e) => self.variant(e),
            Variant::Union(u) => self.port.item(u).unwrap_or("Unknown".into()),
        };
        let list = r.record_expr_field_list().unwrap();
        let fields: Vec<ast::RecordExprField> = list.fields().collect();
        let depth = self.expected.len();
        self.expected.extend(v.fields(self.port.db).into_iter().filter_map(|f| self.port.field_type(f)));
        let values = self.operands(&fields.iter().map(|f| f.expr().unwrap()).collect::<Vec<_>>());
        // Rust calculates them in the order in which they are written, and Opoka in the one of the declaration.
        let written: Vec<String> = fields.iter().map(|f| word(&f.field_name().unwrap().text())).collect();
        let declared: Vec<String> = v.fields(self.port.db).into_iter().map(|f| self.port.field(f)).filter(|f| written.contains(f)).collect();
        // What the others come from is calculated last.
        let made = list.spread().is_some_and(|e| e.syntax().descendants().any(|d| ast::CallExpr::can_cast(d.kind()) || ast::MethodCallExpr::can_cast(d.kind())));
        let values: Vec<Val<'db>> = if list.spread().is_some() {
            values.into_iter().map(|v| if v.s.contains('(') && !v.s.starts_with("fn ") || made && v.s.contains('.') { self.stash(&v, "field") } else { v }).collect()
        } else if written != declared && values.len() > 1 {
            values.into_iter().map(|v| if v.s.contains('(') && !v.s.starts_with("fn ") { self.stash(&v, "field") } else { v }).collect()
        } else { values };
        self.expected.truncate(depth);
        let given: HashMap<String, String> = fields.iter().zip(values).map(|(f, v)| (word(&f.field_name().unwrap().text()), v.s)).collect();
        let rest = list.spread().map(|e| {
            let v = self.argument(&e);
            let v = if v.s.starts_with('*') && v.s[1..].chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.')) { Val { s: v.s[1..].to_string(), ..v } } else { v };
            if v.s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.')) { v.s } else { self.stash(&v, "rest").s }
        });
        let mut parts = Vec::new();
        for f in v.fields(self.port.db) {
            let n = self.port.field(f);
            match (given.get(&n), &rest) {
                (Some(v), _) => parts.push(format!("{n}: {v}")),
                (None, Some(r)) => parts.push(format!("{n}: {r}.{n}")),
                (None, None) => self.problem("missing field", r),
            }
        }
        Val { s: format!("{name}({})", parts.join(", ")), ty, atom: true }
    }

    /// `x?`.
    fn attempt(&mut self, t: &ast::TryExpr, ty: Option<Type<'db>>) -> Val<'db> {
        let inner = t.expr().unwrap();
        let of = self.type_of(&inner);
        let v = self.argument(&inner);
        let kind = of.as_ref().and_then(|t| self.adt(t));
        let leave = |s: &mut Self, value: String| match s.leave.clone() {
            Leave::Function => format!("return {value}"),
            Leave::Label(d, label) => {
                if let Some(l) = s.loops.iter_mut().rev().find(|l| l.label == label) {
                    l.used = true;
                }
                match d {
                    Dest::Var(d) => format!("{{ {d} = {value}; break {label}; }}"),
                    Dest::Return => format!("return {value}"),
                    Dest::Discard => format!("{{ break {label}; }}"),
                }
            }
        };
        if kind.as_deref() == Some("Option") {
            let l = leave(self, "Option.none".into());
            return Val { s: format!("({} orelse {l})", v.p()), ty, atom: true };
        }
        // Text that cannot fail.
        if v.s.is_empty() || v.ty.as_ref().is_some_and(|t| t.is_unit()) || of.as_ref().is_some_and(|t| self.is_writing(t)) {
            return Val { s: v.s, ty, atom: v.atom };
        }
        let e = self.fresh("e");
        let args = |t: &Type<'db>| t.as_adt_with_args().and_then(|a| a.1.get(1).cloned().flatten());
        let from = of.as_ref().and_then(args);
        let to = self.ret.clone().as_ref().and_then(args);
        let value = match (&from, &to) {
            (Some(a), Some(b)) if self.port.ty(a) != self.port.ty(b) && matches!(self.leave, Leave::Function) => match self.port.ty(b) {
                Some(b) if b == "String" => format!("String.from({e})"),
                Some(b) => format!("{b}.{}({e})", self.port.conversion(&self.port.ty(a).unwrap_or_default())),
                None => e.clone(),
            },
            _ => e.clone(),
        };
        let l = leave(self, format!("Result.err({value})"));
        let arrow = if l.starts_with('{') { "" } else { "=> " };
        Val { s: format!("({}.get() catch {e} {arrow}{l})", v.p()), ty, atom: true }
    }

    fn binary(&mut self, b: &ast::BinExpr, ty: Option<Type<'db>>) -> Val<'db> {
        let (l, r) = (b.lhs().unwrap(), b.rhs().unwrap());
        let val = |s: String, atom: bool| Val { s, ty: ty.clone(), atom };
        match b.op_kind() {
            Some(BinaryOp::LogicOp(op)) => {
                let a = self.expr(&l);
                let (c, lines) = self.inside(|s| s.expr(&r));
                let word = if op == ast::LogicOp::And { "and" } else { "or" };
                if lines.is_empty() {
                    return val(format!("{} {word} {}", a.p(), c.p()), false);
                }
                // The right side needs statements, which only run if it is looked at.
                let name = self.fresh("holds");
                self.emit(format!("var {name}: bool = {};", a.s));
                let not = if op == ast::LogicOp::And { "" } else { "not " };
                self.emit(format!("if {not}{name} {{\n{}\n{name} = {};\n}}", lines.join("\n"), c.s));
                val(name, true)
            }
            Some(BinaryOp::CmpOp(op)) => {
                let v = self.in_order(&[l, r], false);
                let of = |s: &Self, v: &Val<'db>| v.ty.as_ref().filter(|t| matches!(s.kind(t).as_str(), "Vec" | "slice" | "array")).and_then(|t| s.element(t)).map(|t| s.kind(&t)).unwrap_or_default();
                let kinds = (of(self, &v[0]), of(self, &v[1]));
                if let ("String", "str") | ("str", "String") = (kinds.0.as_str(), kinds.1.as_str()) {
                    let (a, b) = if kinds.0 == "String" { (0, 1) } else { (1, 0) };
                    let (a, b) = (self.comparable(v[a].clone(), &v[b]), self.comparable(v[b].clone(), &v[a]));
                    let not = if op.to_string() == "!=" { "not " } else { "" };
                    return val(format!("{not}{}({}, {})", self.port.library("opc.support.same_texts"), a.s, b.s), not.is_empty());
                }
                let (a, c) = (self.comparable(v[0].clone(), &v[1]), self.comparable(v[1].clone(), &v[0]));
                val(format!("{} {op} {}", a.p(), c.p()), false)
            }
            Some(BinaryOp::ArithOp(_)) if let Some(name) = self.own_operator(b) => {
                let v = self.in_order(&[l, r], false);
                val(format!("{}.{name}({})", v[0].p(), v[1].s), true)
            }
            Some(BinaryOp::ArithOp(op)) => {
                let v = self.in_order(&[l, r], false);
                if v[0].ty.as_ref().is_some_and(|t| self.is_string(t)) {
                    // `text + "more"`.
                    let (a, c) = (self.place(v[0].clone(), ""), self.place(v[1].clone(), ""));
                    return val(format!("String.format(f\"{a}{c}\")"), true);
                }
                let (a, c) = (self.plain(v[0].clone()), self.plain(v[1].clone()));
                if ty.as_ref().is_some_and(|t| t.is_bool()) {
                    let word = match op {
                        ast::ArithOp::BitOr => "or",
                        ast::ArithOp::BitAnd => "and",
                        _ => "!=",
                    };
                    return val(format!("{} {word} {}", a.p(), c.p()), false);
                }
                val(format!("{} {op} {}", a.p(), c.p()), false)
            }
            _ => {
                self.assign(b);
                val(String::new(), true)
            }
        }
    }

    /// One side of a comparison. Texts are compared as texts, and lists as views.
    fn comparable(&mut self, v: Val<'db>, other: &Val<'db>) -> Val<'db> {
        let (Some(a), Some(b)) = (&v.ty, &other.ty) else { return v };
        // What is behind an exclusive borrow is compared, not the borrow.
        if a.as_reference().is_some_and(|x| x.1.is_mut()) && b.as_reference().is_some_and(|x| x.1.is_mut()) {
            return Val { s: format!("*{}", v.p()), atom: false, ..v };
        }
        let texts = |t: &Type<'db>| t.strip_references().is_str() || self.is_string(t);
        if texts(a) && texts(b) {
            return self.as_text(v);
        }
        let view = |s: &Self, t: &Type<'db>| {
            let t = t.strip_references();
            t.as_slice().is_some() || t.is_array() || matches!(s.adt(&t).as_deref(), Some("Vec"))
        };
        if view(self, a) && view(self, b) {
            if a.as_reference().is_some_and(|(i, _)| i.as_slice().is_some()) || a.as_slice().is_some() {
                return v;
            }
            let s = v.s.strip_prefix('&').map(str::to_string).unwrap_or_else(|| v.p());
            return Val { s: format!("{s}.span()"), ty: v.ty, atom: true };
        }
        v
    }
    /// Any text as a `str`.
    pub fn as_text(&mut self, v: Val<'db>) -> Val<'db> {
        let Some(t) = &v.ty else { return v };
        let mut depth = 0;
        let mut have = t.clone();
        while let Some((i, _)) = have.as_reference() {
            have = i;
            depth += 1;
        }
        if have.is_str() {
            return if depth > 1 { Val { s: format!("{}{}", "*".repeat(depth - 1), v.p()), ty: v.ty, atom: false } } else { v };
        }
        let s = v.s.strip_prefix('&').filter(|s| !s.starts_with("mut ")).map(str::to_string).unwrap_or_else(|| v.p());
        Val { s: format!("{s}.as_str()"), ty: None, atom: true }
    }

    fn cast(&mut self, c: &ast::CastExpr, ty: Option<Type<'db>>) -> Val<'db> {
        let e = c.expr().unwrap();
        let from = self.type_of(&e);
        let v = self.expr(&e);
        let val = |s: String| Val { s, ty: ty.clone(), atom: true };
        let (Some(f), Some(t)) = (from, ty.clone()) else { return v };
        let (Some(a), Some(b)) = (self.port.ty(&f), self.port.ty(&t)) else {
            self.problem("cast", c);
            return v;
        };
        if a == b {
            return v;
        }
        if t.is_raw_ptr() {
            return val(format!("{}.from({})", self.port.library("core.ptr.Ptr"), v.s));
        }
        if f.is_bool() {
            return val(format!("({} ? 1 : 0)", v.p()));
        }
        if f.is_char() {
            return val(if b == "u32" { format!("u32.from({})", v.s) } else { format!("{b}.truncate(u32.from({}))", v.s) });
        }
        if t.is_char() {
            return val(format!("char.from({})", v.s));
        }
        if f.is_float() && t.is_float() {
            return val(format!("{b}.round_from({})", v.s));
        }
        if t.is_float() {
            return val(format!("{b}.round_from({})", v.s));
        }
        if f.is_float() {
            return val(format!("{b}.saturate({})", v.s));
        }
        if f.is_int_or_uint() && t.is_int_or_uint() {
            let size = |t: &str| t[1..].parse::<u32>().unwrap_or(64);
            let (sa, sb) = (a.starts_with('i'), b.starts_with('i'));
            let fits = if b == "usize" || b == "isize" { sa == sb && size(&a) <= 32 && a != "usize" && a != "isize" } else if sa == sb { size(&a) <= size(&b) } else { !sa && size(&a) < size(&b) };
            // A literal is a number of the other type at once.
            if v.s.chars().all(|c| c.is_ascii_digit() || c == '_') && v.s.starts_with(|c: char| c.is_ascii_digit()) {
                return val(format!("{}_{b}", v.s.split('_').next().unwrap()));
            }
            return val(format!("{b}.{}({})", if fits { "from" } else { "truncate" }, v.s));
        }
        // The number of a variant, which can start somewhere else.
        self.port.library("opc.support.number_of");
        let mut first = 0;
        if let Some(ra_ap_hir::Adt::Enum(e)) = f.as_adt() {
            let all: Vec<i128> = e.variants(self.port.db).into_iter().enumerate().filter_map(|(i, v)| Some(v.eval(self.port.db).ok()? - i as i128)).collect();
            first = all.first().copied().unwrap_or(0);
            if all.iter().any(|x| *x != first) {
                self.problem("numbers of variants with gaps", c);
            }
        }
        let more = if first == 0 { String::new() } else { format!(" + {first}") };
        val(format!("{b}.truncate(support.number_of(&{}){more})", v.p()))
    }

    // ---- closures ----

    /// Fields of what somebody else can change, which a closure only looks at. In Opoka a closure captures variables, so
    /// each such field becomes one before the closure. Gives the variables that are captured in no other way.
    fn alone(&mut self, captured: &[ra_ap_hir::ClosureCapture<'db>], captures: &mut Vec<String>) -> HashSet<String> {
        let db = self.port.db;
        let mut places: Vec<(String, String, Type<'db>)> = Vec::new();
        let mut whole = HashSet::new();
        for i in captured {
            let l = i.local();
            let name = l.name(db).as_str().to_string();
            let changes = !matches!(i.kind(), ra_ap_hir::CaptureKind::SharedRef);
            let held = l.ty(db).is_mutable_reference() || l.is_mut(db);
            if changes || !held || !i.has_field_projections() || self.lists.contains(&name) {
                whole.insert(name);
                continue;
            }
            let text = i.display_place_source_code(db, ra_ap_syntax::Edition::CURRENT);
            let derefs = text.chars().filter(|c| *c == '*').count();
            // It says the borrow that the closure makes.
            let ty = i.captured_ty(db);
            let ty = ty.as_reference().map_or(ty.clone(), |t| t.0);
            let ty = (0..derefs).fold(ty, |t, _| t.add_reference(db, ra_ap_hir::Mutability::Shared));
            places.push((name, text.trim_start_matches(['*', '(']).trim_end_matches(')').to_string(), ty));
        }
        places.retain(|p| !whole.contains(&p.0));
        let mut out = HashSet::new();
        for (n, p, of) in places {
            if let Some(a) = self.aliases.iter().rev().find(|a| a.0 == p).cloned() {
                out.insert(n);
                captures.push(a.1.name);
                continue;
            }
            let mut parts = p.split('.');
            let first = parts.next().unwrap();
            let Some(l) = self.local(first).cloned().or_else(|| (first == "self").then(|| Local::new("self".into(), false))) else { continue };
            let v = parts.fold(l.name, |s, f| if f.starts_with(|c: char| c.is_ascii_digit()) { format!("{s}.{f}") } else { format!("{s}.{}", word(f)) });
            out.insert(n);
            let base = p.rsplit('.').next().unwrap().to_string();
            let base = if base.starts_with(|c: char| c.is_ascii_digit()) { "part".to_string() } else { base };
            let own = self.fresh(&base);
            let copies = of.is_copy(db);
            self.emit(format!("let {own} = {}{v};", if copies { "" } else { "&" }));
            captures.push(own.clone());
            self.aliases.push((p, Local::new(own, !copies)));
        }
        out
    }

    pub fn closure(&mut self, c: &ast::ClosureExpr) -> Val<'db> {
        let e = ast::Expr::ClosureExpr(c.clone());
        let ty = self.type_of(&e);
        let mut captures = Vec::new();
        let scopes = self.scopes.clone();
        let captured = ty.as_ref().and_then(|t| t.as_closure()).map(|k| k.captured_items(self.port.db)).unwrap_or_default();
        let mut seen = HashSet::new();
        let mut modes: Vec<(String, bool, bool, Option<Type<'db>>)> = Vec::new();
        let aliases = self.aliases.len();
        let alone = self.alone(&captured, &mut captures);
        for i in &captured {
            let l = i.local();
            if alone.contains(l.name(self.port.db).as_str()) {
                continue;
            }
            let name = l.name(self.port.db).as_str().to_string();
            let changes = matches!(i.kind(), ra_ap_hir::CaptureKind::MutableRef | ra_ap_hir::CaptureKind::UniqueSharedRef);
            let moves = matches!(i.kind(), ra_ap_hir::CaptureKind::Move);
            match modes.iter_mut().find(|m| m.0 == name) {
                Some(m) => {
                    m.1 |= changes;
                    m.2 |= moves;
                }
                None => modes.push((name, changes, moves, Some(l.ty(self.port.db)))),
            }
        }
        // With `move`, what is only looked at is still there afterwards, unless the closure can be called only once.
        let by_word = c.move_token().is_some() && ty.as_ref().and_then(|t| t.as_callable(self.port.db)).is_some() && !self.port.once(&ty);
        let mut helpers: Vec<(String, Local)> = Vec::new();
        for (name, changes, moves, ty) in modes {
            let moves = moves && !by_word;
            if !seen.insert(name.clone()) {
                continue;
            }
            let Some(l) = self.local(&name).cloned().or_else(|| (name == "self").then(|| Local::new("self".into(), false))) else {
                self.port.problem(format!("captured {name}"));
                continue;
            };
            if !l.given.is_empty() {
                helpers.push((name, l));
                continue;
            }
            let copies = l.behind || ty.as_ref().is_some_and(|t| t.is_copy(self.port.db) && !t.is_closure());
            let is_exclusive = ty.as_ref().is_some_and(|t| t.is_mutable_reference() && !t.strip_references().is_str() && t.strip_references().as_slice().is_none());
            let is_exclusive_ref = is_exclusive;
            let (mode, behind) = if is_exclusive_ref && !changes && !moves { ("&", false) } else if changes || is_exclusive { ("&mut ", !is_exclusive) } else if copies || moves { ("", l.behind) } else { ("&", true) };
            captures.push(format!("{mode}{}", l.name));
            self.scopes.push((name, Local::new(l.name, behind)));
        }
        // What was a closure and is a function now: what it gets first is captured instead.
        for (name, l) in helpers {
            let mut given = Vec::new();
            for (value, base) in &l.given {
                let bare = |c: &str| c.trim_start_matches("&mut ").trim_start_matches('&').to_string();
                let want = if value.starts_with("&mut") { "&mut " } else if value.starts_with('&') { "&" } else { "" };
                let at = captures.iter().position(|c| bare(c) == *base);
                let mode = match at {
                    Some(i) => {
                        if want == "&mut " && !captures[i].starts_with("&mut") {
                            captures[i] = format!("&mut {base}");
                        }
                        captures[i].strip_suffix(base.as_str()).unwrap().to_string()
                    }
                    None => {
                        captures.push(format!("{want}{base}"));
                        want.to_string()
                    }
                };
                // Inside, a variable that is captured with a borrow is one.
                let value = if value == &format!("&{base}") && mode != "" { base.clone() } else if value == &format!("&mut {base}") { format!("&mut *{base}") } else if value == base && mode == "&" && !self.types.get(base).is_some_and(|t| t.starts_with('&')) { format!("*{base}") } else { value.clone() };
                given.push((value, base.clone()));
            }
            self.scopes.push((name, Local { given, ..l }));
        }
        let leave = std::mem::replace(&mut self.leave, Leave::Function);
        let loops = std::mem::take(&mut self.loops);
        let ret = self.ret.take();
        let is_text = std::mem::replace(&mut self.is_text, false);
        let collects = std::mem::replace(&mut self.collects, false);
        let item = self.item.clone();
        let callable = ty.as_ref().and_then(|t| t.as_callable(self.port.db));
        self.ret = callable.as_ref().map(|c| c.return_type()).filter(|t| !self.is_writing(t));
        self.is_text = callable.as_ref().is_some_and(|c| self.is_writing(&c.return_type()));
        if let Some(r) = self.ret.clone().filter(|r| self.port.ty(r).is_none())
            && let Some(item) = self.item_of(&r)
        {
            self.collects = true;
            self.item = self.port.ty(&item);
        }
        let own_item = std::mem::replace(&mut self.item, item.clone());
        let iterates = self.collects.then(|| own_item.clone()).flatten();
        self.item = own_item;
        let takes: Vec<Type<'db>> = callable.as_ref().map(|c| c.params().iter().map(|p| p.ty().clone()).collect()).unwrap_or_default();
        let gives = self.gives.take();
        let mut params = Vec::new();
        let body = c.body().unwrap();
        let unit = self.ret.as_ref().is_none_or(|t| t.is_unit() || t.is_never());
        let mut said = None;
        let text = self.block(|s| {
            for (i, p) in c.param_list().into_iter().flat_map(|l| l.params()).enumerate() {
                let pat = p.pat().unwrap();
                let t = p.ty().map(|t| s.port.written(&t)).filter(|t| !t.contains('_') || t.contains("__")).or_else(|| takes.get(i).and_then(|t| s.port.ty(t)).map(|t| s.port.taken(&t))).or_else(|| s.port.sema.type_of_pat(&pat).and_then(|t| s.port.ty(&t.original)).map(|t| s.port.taken(&t))).unwrap_or_else(|| "_".into());
                let mut start = Vec::new();
                let own = s.parameter(&pat, &t, i, &mut start);
                for l in start {
                    s.emit(l);
                }
                params.push(format!("{own}: {t}"));
            }
            let dest = if unit { Dest::Discard } else { Dest::Return };
            match &body {
                ast::Expr::BlockExpr(b) if b.label().is_none() => s.statements(b, &dest),
                e => s.into(e, &dest),
            }
            said = s.declared(&body);
        });
        let given = self.ret.take();
        // What the elements are of what the function gives.
        let inner = |t: &str| t.split_once('[').and_then(|x| x.1.strip_suffix(']')).map(str::to_string);
        let result = given.as_ref().filter(|_| !unit).map(|t| self.port.ty(t).unwrap_or_else(|| iterates.as_ref().map_or("_".into(), |i| format!("{}[{i}]", self.port.library("alloc.vec.IntoIter"))))).map(|t| {
            if !borrows(&t) {
                return t;
            }
            if let Some(d) = said.clone().filter(|d| loose(d) == loose(&t) && d.contains("static ")) {
                return d;
            }
            gives.iter().chain(&self.expected).chain(&self.item).flat_map(|e| [Some(e.clone()), inner(e)]).flatten().find(|e| loose(e) == loose(&t)).unwrap_or(t)
        });
        self.leave = leave;
        self.loops = loops;
        self.ret = ret;
        self.is_text = is_text;
        self.collects = collects;
        self.item = item;
        self.gives = gives;
        self.scopes = scopes;
        self.aliases.truncate(aliases);
        // What it stores behind an exclusive borrow can come from every other parameter.
        let types: Vec<(String, String, bool)> = params.iter().zip(&takes).map(|(p, t)| {
            let n = p.split(':').next().unwrap().to_string();
            (n, p.clone(), t.as_reference().map_or(false, |(i, _)| self.port.borrows(&i)))
        }).collect();
        for (i, p) in params.iter_mut().enumerate() {
            if takes.get(i).is_some_and(|t| t.as_reference().is_some_and(|(i, m)| m.is_mut() && i.as_adt().is_some_and(|a| self.port.is_ours(a)) && self.port.borrows(&i))) {
                let from: Vec<String> = types.iter().enumerate().filter(|(k, _)| *k != i).filter(|(k, _)| takes.get(*k).is_some_and(|t| self.port.borrows(t))).flat_map(|(_, (n, _, inner))| if *inner { vec![n.clone(), format!("*{n}")] } else { vec![n.clone()] }).collect();
                if !from.is_empty() {
                    *p += &crate::items::clause(from);
                }
            }
        }
        let captures = if captures.is_empty() { String::new() } else { format!("[{}] ", captures.join(", ")) };
        let result = result.map_or(String::new(), |r| format!(" -> {r}"));
        Val { s: format!("fn {captures}({}){result} {text}", params.join(", ")), ty, atom: true }
    }

    /// Whether what a function of the library belongs to is one of these.
    pub fn is_library(&self, f: ra_ap_hir::Function) -> bool {
        !f.krate(self.port.db).display_name(self.port.db).is_some_and(|n| n.to_string().starts_with("opoka"))
    }
    pub fn arguments_of(c: &impl HasArgList) -> Vec<ast::Expr> {
        c.arg_list().into_iter().flat_map(|l| l.args()).collect()
    }
}

pub fn one_char(c: char) -> String {
    match c {
        '\n' => "'\\n'".into(),
        '\t' => "'\\t'".into(),
        '\r' => "'\\r'".into(),
        '\0' => "'\\0'".into(),
        '\'' => "'\\''".into(),
        '\\' => "'\\\\'".into(),
        c if (c as u32) < 0x20 || (0x7f..0xa0).contains(&(c as u32)) || matches!(c as u32, 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2069 | 0xfeff | 0x61c) => format!("'\\u{{{:x}}}'", c as u32),
        c => format!("'{c}'"),
    }
}

pub fn escaped(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\'' => out.push('\''),
            '"' => out += "\\\"",
            c => {
                let o = one_char(c);
                out += &o[1..o.len() - 1];
            }
        }
    }
    out
}
pub fn quoted(text: &str) -> String {
    format!("\"{}\"", escaped(text))
}
