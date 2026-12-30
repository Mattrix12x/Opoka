//! What every name in the text of a program stands for.

use opoka_syntax::decl::{name_span, word_in};
use opoka_syntax::print::print_fragment;
use opoka_tree::{field as f, hash, Kind as K, Node, Span};
use opoka_types::cx::{Cx, DefKind, Res};
use opoka_types::hir::{walk, Body, Callee, Expr, ExprKind};
use opoka_types::ty::{DefId, TyKind};
use opoka_types::Program;
use std::collections::{BTreeMap, HashMap};

/// A declaration, a variant or a field.
#[derive(Clone, Debug)]
pub struct Symbol {
    pub path: String,
    pub name: String,
    pub kind: &'static str,
    pub module: String,
    /// Where its name is.
    pub at: Span,
    pub signature: String,
    pub about: String,
    /// The method of a trait that this one implements. Both have one name.
    pub of: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Symbol(usize),
    /// A variable, by where its name is declared.
    Local(Span),
    /// The first line of a module.
    Module(usize),
}

/// A name in a module.
#[derive(Clone, Debug)]
pub struct Name {
    pub at: Span,
    pub target: Target,
    /// The type of what it stands for, if that is a value.
    pub ty: Option<String>,
}

#[derive(Default, Debug)]
pub struct Index {
    pub symbols: Vec<Symbol>,
    pub modules: Vec<String>,
    /// The names of each module that is worked on, by place.
    pub names: BTreeMap<String, Vec<Name>>,
    /// Types of other expressions, the innermost last.
    pub types: BTreeMap<String, Vec<(Span, String)>>,
}

impl Index {
    /// The name at a place, or right before it.
    pub fn at(&self, module: &str, offset: usize) -> Option<&Name> {
        let all = self.names.get(module)?;
        let on = |n: &&Name| n.at.start as usize <= offset && offset <= n.at.end as usize;
        all.iter().rfind(|n| on(n) && offset < n.at.end as usize).or_else(|| all.iter().rfind(on))
    }

    /// What counts as the same thing: a method of a trait and all that implement it.
    fn root(&self, t: Target) -> Target {
        match t {
            Target::Symbol(i) => Target::Symbol(self.symbols[i].of.unwrap_or(i)),
            t => t,
        }
    }

    /// Every name in the modules that are worked on which stands for the same thing, its declaration included.
    pub fn all_of(&self, module: &str, t: Target) -> Vec<(&str, Span)> {
        let root = self.root(t);
        let here = |m: &str| !matches!(root, Target::Local(_)) || m == module;
        self.names.iter().filter(|(m, _)| here(m)).flat_map(|(m, all)| all.iter().filter(|n| self.root(n.target) == root).map(|n| (m.as_str(), n.at))).collect()
    }
}

struct Maker<'p, 'a> {
    p: &'p Program<'a>,
    symbols: Vec<Symbol>,
    /// Symbols by declaration, and by the name of a field or a variant in it.
    known: HashMap<(DefId, String), usize>,
    names: Vec<Name>,
    types: Vec<(Span, String)>,
    module: usize,
}

/// Looks at the modules that are worked on.
pub fn index(p: &Program, own: &[&str]) -> Index {
    let mut m = Maker { p, symbols: Vec::new(), known: HashMap::new(), names: Vec::new(), types: Vec::new(), module: 0 };
    let mut out = Index { modules: p.cx.modules.iter().map(|m| m.path.to_string()).collect(), ..Index::default() };
    for (i, s) in p.cx.modules.iter().enumerate().filter(|x| own.contains(&x.1.path)) {
        m.module = i;
        for d in p.cx.all().filter(|d| p.cx.def(*d).module == i && !p.cx.def(*d).derived) {
            m.declaration(d);
            if let Some(b) = p.body(d) {
                let places = m.places(&b, &[]);
                m.body(&b, &places);
            }
        }
        // The first one that is found counts: a variable hides an item with its name.
        m.tree(s.tree);
        let mut names = std::mem::take(&mut m.names);
        names.sort_by_key(|n| (n.at.start, n.at.end));
        names.dedup_by_key(|n| n.at);
        out.names.insert(s.path.to_string(), names);
        out.types.insert(s.path.to_string(), std::mem::take(&mut m.types));
    }
    out.symbols = m.symbols;
    out
}

fn comment(n: &Node) -> String {
    let lines: Vec<&str> = n.trivia.leading.iter().flat_map(|c| c.lines()).filter_map(|l| l.trim_start().strip_prefix("///")).map(|l| l.strip_prefix(' ').unwrap_or(l)).collect();
    lines.join("\n").trim().to_string()
}

fn signature(n: &Node) -> String {
    let mut n = hash::interface_form(n);
    n.trivia = Default::default();
    print_fragment(&n).trim().trim_end_matches(';').to_string()
}

fn word(k: DefKind) -> &'static str {
    match k {
        DefKind::Fn => "function",
        DefKind::Struct => "struct",
        DefKind::Enum => "enum",
        DefKind::Union => "union",
        DefKind::Trait => "trait",
        DefKind::Alias | DefKind::AssocType => "type",
        DefKind::Const => "constant",
        DefKind::Static => "static",
        DefKind::Impl | DefKind::Extern => "block",
    }
}

/// The word that a part of a text ends with, if it is this one.
fn at_end(text: &str, at: Span, word: &str) -> Option<Span> {
    let before = text.get(at.start as usize..at.end as usize)?.strip_suffix(word)?;
    before.ends_with(['.', ' ', '\n']).then_some(Span { start: at.end - word.len() as u32, end: at.end })
}

/// The words of a path in an expression, each with its place, if it is one: `a.b.c`, `Vec[u32].new`.
fn words(text: &str, n: &Node, out: &mut Vec<(String, Span)>) -> bool {
    match n.kind {
        K::Name => {
            let name = n.text(f::NAME_NAME).unwrap_or("");
            word_in(text, n.span, name).map(|at| out.push((name.to_string(), at))).is_some()
        }
        K::Dot => {
            let name = n.text(f::DOT_MEMBER).unwrap_or("");
            let Some(base) = n.node(f::DOT_BASE) else { return false };
            let ok = words(text, base, out);
            let at = word_in(text, Span { start: base.span.end, end: n.span.end }, name);
            ok && at.map(|at| out.push((name.to_string(), at))).is_some()
        }
        K::Index => n.node(f::INDEX_BASE).is_some_and(|b| words(text, b, out)),
        _ => false,
    }
}

impl<'p, 'a> Maker<'p, 'a> {
    fn cx(&self) -> &'p Cx<'a> {
        &self.p.cx
    }
    fn text(&self) -> &'a str {
        self.cx().modules[self.module].text
    }

    /// The symbol of a declaration.
    fn symbol(&mut self, d: DefId) -> usize {
        if let Some(i) = self.known.get(&(d, String::new())) {
            return *i;
        }
        let cx = self.cx();
        let def = cx.def(d);
        let module = &cx.modules[def.module];
        let i = self.symbols.len();
        self.known.insert((d, String::new()), i);
        self.symbols.push(Symbol {
            path: cx.path(d),
            name: def.name.to_string(),
            kind: word(def.kind),
            module: module.path.to_string(),
            at: name_span(module.text, def.node),
            signature: signature(def.node),
            about: comment(def.node),
            of: None,
        });
        let of = def.parent.filter(|p| cx.def(*p).kind == DefKind::Impl).and_then(|p| cx.header(p).trait_ref.clone()).and_then(|t| cx.def(t.def).members.iter().copied().find(|m| cx.def(*m).name == def.name));
        if let Some(t) = of {
            self.symbols[i].of = Some(self.symbol(t));
        }
        i
    }

    /// The symbol of a variant, or of a field of a struct or of a variant (`variant.field`).
    fn part(&mut self, d: DefId, name: &str) -> Option<usize> {
        if let Some(i) = self.known.get(&(d, name.to_string())) {
            return Some(*i);
        }
        let cx = self.cx();
        let def = cx.def(d);
        let list = match def.kind {
            DefKind::Struct => def.node.list(f::STRUCT_FIELDS),
            DefKind::Union => def.node.list(f::UNION_FIELDS),
            DefKind::Enum => def.node.list(f::ENUM_VARIANTS),
            _ => return None,
        };
        let (first, field) = name.split_once('.').map_or((name, None), |(a, b)| (a, Some(b)));
        let named = |n: &&Node, name: &str| n.kind.info().fields.iter().position(|x| x.name == "name").and_then(|i| n.text(i)) == Some(name);
        let mut n = list.iter().find(|n| named(n, first))?;
        if let Some(field) = field {
            n = n.children().flat_map(Node::children).find(|c| c.kind == K::PayloadField && named(c, field))?;
        }
        let module = &cx.modules[def.module];
        let i = self.symbols.len();
        self.symbols.push(Symbol {
            path: format!("{}.{name}", cx.path(d)),
            name: field.unwrap_or(first).to_string(),
            kind: if field.is_some() || def.kind != DefKind::Enum { "field" } else { "variant" },
            module: module.path.to_string(),
            at: name_span(module.text, n),
            signature: print_fragment(&{ let mut n = n.clone(); n.trivia = Default::default(); n }).trim().trim_end_matches(',').to_string(),
            about: comment(n),
            of: None,
        });
        self.known.insert((d, name.to_string()), i);
        Some(i)
    }

    fn note(&mut self, at: Span, target: Target, ty: Option<String>) {
        if at.end > at.start {
            self.names.push(Name { at, target, ty });
        }
    }
    fn note_symbol(&mut self, at: Span, i: usize) {
        self.note(at, Target::Symbol(i), None);
    }

    fn declaration(&mut self, d: DefId) {
        let def = self.cx().def(d);
        if matches!(def.kind, DefKind::Impl | DefKind::Extern) {
            return;
        }
        let i = self.symbol(d);
        self.note_symbol(self.symbols[i].at, i);
        let parts: Vec<String> = match def.kind {
            DefKind::Struct => def.node.list(f::STRUCT_FIELDS).iter().filter_map(|x| x.text(f::FIELD_NAME)).map(String::from).collect(),
            DefKind::Union => def.node.list(f::UNION_FIELDS).iter().filter_map(|x| x.text(f::FIELD_NAME)).map(String::from).collect(),
            DefKind::Enum => def.node.list(f::ENUM_VARIANTS).iter().filter_map(|x| x.text(f::VARIANT_NAME).map(|v| (v, x))).flat_map(|(v, x)| {
                let fields = x.children().flat_map(Node::children).filter(|c| c.kind == K::PayloadField).filter_map(move |c| Some(format!("{v}.{}", c.text(f::PAYLOAD_FIELD_NAME)?)));
                std::iter::once(v.to_string()).chain(fields)
            }).collect(),
            _ => Vec::new(),
        };
        for p in parts {
            if let Some(i) = self.part(d, &p) {
                self.note_symbol(self.symbols[i].at, i);
            }
        }
    }

    /// Notes each word of a path that leads somewhere. Returns the struct, or the enum with its variant, at its end.
    fn path(&mut self, words: &[(String, Span)]) -> Option<(DefId, String)> {
        let cx = self.cx();
        let all: Vec<&str> = words.iter().map(|w| w.0.as_str()).collect();
        let mut last = None;
        let mut k = 1;
        while k <= all.len() {
            match cx.resolve(self.module, &all[..k]) {
                Some((Res::Def(d), used)) if used == k => {
                    let i = self.symbol(d);
                    self.note_symbol(words[k - 1].1, i);
                    last = Some((d, String::new()));
                    if let Some((name, at)) = words.get(k) {
                        last = self.member(d, name, *at);
                    }
                    break;
                }
                Some((Res::Module(m), used)) if used == k => self.note(words[k - 1].1, Target::Module(m), None),
                _ => {}
            }
            k += 1;
        }
        last
    }

    /// Notes a variant, or a function or constant that belongs to a type or a trait.
    fn member(&mut self, d: DefId, name: &str, at: Span) -> Option<(DefId, String)> {
        let cx = self.cx();
        if cx.def(d).kind == DefKind::Enum && let Some(i) = self.part(d, name) {
            self.note_symbol(at, i);
            return Some((d, name.to_string()));
        }
        let own = |i: DefId| matches!(&*cx.types.kind(cx.header(i).self_ty), TyKind::Adt(x, _) if *x == d);
        let found = cx.members_named(name).into_iter().find(|(i, _)| own(*i)).map(|x| x.1).or_else(|| {
            let of_trait = cx.trait_members_named(name);
            of_trait.iter().find(|(t, _)| *t == d).or(of_trait.iter().find(|(t, _)| cx.impls_of(*t).into_iter().any(own))).map(|x| x.1)
        })?;
        let i = self.symbol(found);
        self.note_symbol(at, i);
        None
    }

    /// Looks at names that need no types: those in types, imports, patterns and paths.
    fn tree(&mut self, n: &Node) {
        let text = self.text();
        // Words that stand in a node one after the other.
        let listed = |names: &[String], at: Span| {
            let mut from = at.start;
            names.iter().map_while(|w| {
                let found = word_in(text, Span { start: from, end: at.end }, w)?;
                from = found.end;
                Some((w.clone(), found))
            }).collect::<Vec<_>>()
        };
        match n.kind {
            K::TypePath => {
                let words: Vec<_> = n.list(f::TYPE_PATH_SEGMENTS).iter().filter_map(|s| { let w = s.text(f::SEGMENT_NAME)?; Some((w.to_string(), word_in(text, s.span, w)?)) }).collect();
                self.path(&words);
            }
            K::Use => {
                let words = listed(n.texts(f::USE_PATH), n.span);
                // An import is followed from the packages, and not from what it brings itself.
                let all: Vec<&str> = words.iter().map(|w| w.0.as_str()).collect();
                for k in 1..=all.len() {
                    match self.cx().follow(&all[..k], self.module) {
                        Some((Res::Def(d), _)) => { let i = self.symbol(d); self.note_symbol(words[k - 1].1, i) }
                        Some((Res::Module(m), _)) => self.note(words[k - 1].1, Target::Module(m), None),
                        _ => {}
                    }
                }
            }
            K::Attr if n.text(f::ATTR_NAME) == Some("derive") => {
                for w in n.list(f::ATTR_ARGS) {
                    if let Some(at) = w.text(f::ATTR_WORD_NAME).filter(|_| w.kind == K::AttrWord).and_then(|name| Some((name.to_string(), word_in(text, w.span, name)?))) {
                        self.path(&[at]);
                    }
                }
            }
            K::PatPath => drop(self.path(&listed(n.texts(f::PAT_PATH_PATH), n.span))),
            K::PatCtor => {
                let end = self.path(&listed(n.texts(f::PAT_CTOR_PATH), n.span));
                for s in n.list(f::PAT_CTOR_SUBS).iter().filter(|s| s.kind == K::PatField) {
                    self.field_of(&end, s.text(f::PAT_FIELD_NAME), s.span);
                }
            }
            K::Dot | K::Name => {
                let mut found = Vec::new();
                if words(text, n, &mut found) {
                    self.path(&found);
                    // The arguments of types in it have names too.
                    let mut at = Some(n);
                    while let Some(x) = at {
                        if x.kind == K::Index {
                            x.list(f::INDEX_ARGS).iter().for_each(|a| self.tree(a));
                        }
                        at = if x.kind == K::Dot { x.node(f::DOT_BASE) } else if x.kind == K::Index { x.node(f::INDEX_BASE) } else { None };
                    }
                    return;
                }
            }
            K::Call => {
                let mut found = Vec::new();
                if let Some(c) = n.node(f::CALL_CALLEE).filter(|c| words(text, c, &mut found)) {
                    let _ = c;
                    let end = self.path(&found);
                    for a in n.list(f::CALL_ARGS).iter().filter(|a| a.text(f::ARG_NAME).is_some()) {
                        self.field_of(&end, a.text(f::ARG_NAME), a.span);
                    }
                }
            }
            _ => {}
        }
        n.children().for_each(|c| self.tree(c));
    }

    /// Notes the name of a field in a constructor or a pattern.
    fn field_of(&mut self, of: &Option<(DefId, String)>, name: Option<&str>, at: Span) {
        let (Some((d, variant)), Some(name)) = (of, name) else { return };
        let part = if variant.is_empty() { name.to_string() } else { format!("{variant}.{name}") };
        if let (Some(i), Some(at)) = (self.part(*d, &part), word_in(self.text(), at, name)) {
            self.note_symbol(at, i);
        }
    }

    /// Where the variables of a body are declared. Those that a closure captures are those of the function around it.
    fn places(&self, b: &Body, captured: &[Option<Span>]) -> Vec<Option<Span>> {
        b.locals.iter().enumerate().map(|(i, l)| match captured.get(i) {
            Some(Some(at)) => Some(*at),
            _ => word_in(self.text(), l.span, &l.name),
        }).collect()
    }

    fn body(&mut self, b: &Body, places: &[Option<Span>]) {
        let cx = self.cx();
        for (i, l) in b.locals.iter().enumerate().skip(b.captures) {
            if let Some(at) = places[i] {
                self.note(at, Target::Local(at), Some(cx.show(l.ty)));
            }
        }
        let mut inner = Vec::new();
        walk(b, &mut |e| self.expr(e, b, places, &mut inner));
        for (id, captured) in inner {
            let body = cx.closures.borrow()[id as usize].body.clone();
            if let Some(b) = body {
                let places = self.places(&b, &captured);
                self.body(&b, &places);
            }
        }
    }

    fn expr(&mut self, e: &Expr, b: &Body, places: &[Option<Span>], inner: &mut Vec<(u32, Vec<Option<Span>>)>) {
        let cx = self.cx();
        let text = self.text();
        if !matches!(*e.kind, ExprKind::Error | ExprKind::Coerce(..)) {
            self.types.push((e.span, cx.show(e.ty)));
        }
        fn root(e: &Expr) -> Option<u32> {
            match &*e.kind {
                ExprKind::Local(l) => Some(*l),
                ExprKind::Ref(_, x) | ExprKind::Deref(x) | ExprKind::Receiver(x) | ExprKind::Coerce(_, x) => root(x),
                _ => None,
            }
        }
        match &*e.kind {
            ExprKind::Local(l) => {
                let name = &b.locals[*l as usize].name;
                if let (Some(to), Some(at)) = (places[*l as usize], word_in(text, e.span, name)) {
                    self.note(at, Target::Local(to), Some(cx.show(b.locals[*l as usize].ty)));
                }
            }
            ExprKind::Field(x, i) => {
                let t = cx.types.plain(x.ty);
                let found = match &*cx.types.kind(t) {
                    TyKind::Adt(d, args) => cx.fields(*d, 0, args).into_iter().nth(*i as usize).map(|f| (*d, f.name)),
                    _ => None,
                };
                if let Some((d, name)) = found
                    && let (Some(i), Some(at)) = (self.part(d, &name), at_end(text, e.span, &name))
                {
                    self.note(at, Target::Symbol(i), Some(cx.show(e.ty)));
                }
            }
            ExprKind::Call(Callee::Fn(d, _) | Callee::Method(_, d, _), args, _) => {
                let name = cx.def(*d).name;
                // Behind the receiver of a method, or at the end of a path.
                let from = args.first().map(|a| a.span).filter(|a| a.start == e.span.start && a.end < e.span.end).map_or(e.span.start, |a| a.end);
                let open = Span { start: from, end: e.span.end };
                if let Some(at) = word_in(text, open, name).filter(|at| from == e.span.start || text[from as usize..at.start as usize].trim() == ".") {
                    let i = self.symbol(*d);
                    self.note(at, Target::Symbol(i), None);
                }
            }
            ExprKind::Closure(id, _, captured) => {
                for c in captured {
                    if let Some(l) = root(c) && let (Some(to), Some(at)) = (places[l as usize], word_in(text, c.span, &b.locals[l as usize].name)) {
                        self.note(at, Target::Local(to), Some(cx.show(b.locals[l as usize].ty)));
                    }
                }
                inner.push((*id, captured.iter().map(|c| root(c).and_then(|l| places[l as usize])).collect()));
            }
            _ => {}
        }
    }
}
