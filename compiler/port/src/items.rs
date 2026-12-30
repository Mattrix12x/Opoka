//! Items: what a module declares.
use crate::body::Body;
use crate::names::{snake, word};
use crate::Port;
use ra_ap_hir::{Module, ModuleDef, PathResolution};
use ra_ap_syntax::ast::{self, AstNode, HasAttrs, HasGenericArgs, HasGenericParams, HasModuleItem, HasName, HasTypeBounds};
use ra_ap_syntax::{SyntaxKind, SyntaxNode};
use std::collections::BTreeSet;

/// Which borrows a type has in it: the names of their lifetimes, and `_` for one that has none.
fn lifetimes(port: &Port, t: &SyntaxNode, out: &mut BTreeSet<String>) {
    for n in t.descendants() {
        // What a callable takes and gives is not held by it.
        if n.ancestors().take_while(|a| a != t).any(|a| a.kind() == SyntaxKind::PARENTHESIZED_ARG_LIST) {
            continue;
        }
        if let Some(r) = ast::RefType::cast(n.clone()) {
            if port.written(&ast::Type::RefType(r.clone())).starts_with("static ") {
                continue;
            }
            out.insert(r.lifetime().map_or("_".into(), |l| l.text().to_string()));
        } else if let Some(l) = ast::LifetimeArg::cast(n.clone()) {
            let list = n.parent().and_then(ast::GenericArgList::cast);
            let at = list.as_ref().and_then(|x| x.generic_args().position(|a| a.syntax() == &n));
            let path = n.ancestors().find_map(ast::Path::cast);
            if let (Some(at), Some(path)) = (at, path)
                && let Some(PathResolution::Def(ModuleDef::Adt(a))) = port.sema.resolve_path(&path)
                && port.lifetimes_of(a).get(at) == Some(&true)
            {
                continue;
            }
            let l = l.lifetime().map(|l| l.text().to_string()).unwrap_or_default();
            out.insert(if l == "'_" { "_".into() } else { l });
        } else if let Some(p) = ast::PathType::cast(n)
            && let Some(path) = p.path()
            && let Some(PathResolution::Def(ModuleDef::Adt(a))) = port.sema.resolve_path(&path)
            && port.is_ours(a)
            && port.holds(a)
            && !path.syntax().descendants().any(|d| d.kind() == SyntaxKind::LIFETIME_ARG)
        {
            out.insert("_".into());
        }
    }
    out.remove("'static");
    out.retain(|l| !port.is_of_trees(l));
}

/// How a parameter is passed that has no type of its own in Rust.
#[derive(Clone)]
pub enum Passing<'db> {
    Plain,
    /// `impl Into<T>`: a `T`, which the caller makes.
    Into(Option<ra_ap_hir::Type<'db>>, String),
    /// `impl Iterator<Item = T>`: a list of `T`.
    Items(String),
    /// A callable, borrowed or not.
    Callable,
}

struct Param {
    name: String,
    /// The type, and those of its borrows that somebody could store into.
    outer: BTreeSet<String>,
    inner: BTreeSet<String>,
    mutable: bool,
}

/// The borrow around a type, and what is in the type.
fn parts(port: &Port, t: &ast::Type) -> (BTreeSet<String>, BTreeSet<String>, bool) {
    let (mut outer, mut inner) = (BTreeSet::new(), BTreeSet::new());
    if let ast::Type::RefType(r) = t {
        let text = r.ty().map(|t| matches!(t, ast::Type::SliceType(_)) || matches!(t.syntax().text().to_string().as_str(), "str" | "Path")).unwrap_or(false);
        if !port.written(t).starts_with("static ") {
            outer.insert(r.lifetime().map_or("_".into(), |l| l.text().to_string()));
        }
        if let Some(t) = r.ty() {
            lifetimes(port, t.syntax(), &mut inner);
        }
        return (outer, inner, r.mut_token().is_some() && !text);
    }
    lifetimes(port, t.syntax(), &mut outer);
    (outer, inner, false)
}

impl<'db> Port<'db> {
    /// How the parameters of a function of the program are passed, without `self`.
    pub fn passing(&self, f: ra_ap_hir::Function) -> Vec<Passing<'db>> {
        let Some(source) = self.sema.source(f) else { return Vec::new() };
        source.value.param_list().into_iter().flat_map(|l| l.params()).map(|p| p.ty().map_or(Passing::Plain, |t| self.passed(&t))).collect()
    }
    fn passed(&self, t: &ast::Type) -> Passing<'db> {
        if self.changing_closure(t).is_some() {
            return Passing::Callable;
        }
        let ast::Type::ImplTraitType(i) = t else { return Passing::Plain };
        for b in i.type_bound_list().into_iter().flat_map(|l| l.bounds()).filter_map(|b| b.ty()) {
            if self.callable(&b).is_some() {
                return Passing::Callable;
            }
            let ast::Type::PathType(p) = &b else { continue };
            let Some(segment) = p.path().and_then(|p| p.segment()) else { continue };
            match segment.name_ref().map(|n| n.text().to_string()).as_deref() {
                Some("Into") => {
                    if let Some(t) = segment.generic_arg_list().and_then(|l| l.generic_args().next()).and_then(|a| if let ast::GenericArg::TypeArg(t) = a { t.ty() } else { None }) {
                        return Passing::Into(self.sema.resolve_type(&t), self.written(&t));
                    }
                }
                Some("Iterator" | "IntoIterator" | "DoubleEndedIterator" | "ExactSizeIterator") => return Passing::Items(self.item_of(i)),
                _ => {}
            }
        }
        Passing::Plain
    }

    /// What makes a type from another one, as `From` does in Rust.
    pub fn conversion(&self, from: &str) -> String {
        let words: Vec<String> = from.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && *w != "static").map(snake).collect();
        format!("from_{}", words.join("_").replace("__", "_"))
    }

    /// Whether something is written by hand, which then is what goes there.
    fn replaced(&self, path: &str, out: &mut String) -> bool {
        let full = format!("{}.{path}", self.here.borrow());
        let Some(text) = self.by_hand.get(&full) else { return false };
        self.replaced.borrow_mut().insert(full);
        *out += text;
        true
    }

    fn member(&self, head: String, body: &str) {
        let mut all = self.members.borrow_mut();
        match all.iter_mut().find(|m| m.0 == head) {
            Some(m) => m.1 += body,
            None => all.push((head, body.to_string())),
        }
    }

    pub fn module(&self, m: Module, out: &mut String) {
        let node = self.sema.module_definition_node(m).value;
        let items: Vec<ast::Item> = match ast::SourceFile::cast(node.clone()) {
            Some(f) => f.items().collect(),
            None => node.children().filter_map(ast::ItemList::cast).flat_map(|l| l.items().collect::<Vec<_>>()).collect(),
        };
        for i in items {
            self.one(&i, out);
            *out += &self.beside.take();
        }
    }

    /// Items inside of the functions of an item.
    fn inner(&self, n: &SyntaxNode, out: &mut String) {
        // Those in them come when it is their turn.
        let nearest = |d: &SyntaxNode| d.ancestors().skip(1).find(|a| ast::Item::can_cast(a.kind()) && !ast::AssocItem::can_cast(a.kind()) || a == n).is_some_and(|a| &a == n);
        for d in n.descendants().filter(|d| d != n && nearest(d) && d.parent().is_some_and(|p| p.kind() == SyntaxKind::STMT_LIST)).filter_map(ast::Item::cast) {
            self.one(&d, out);
        }
    }

    /// The type of a field as it is declared.
    pub fn field_type(&self, f: ra_ap_hir::Field) -> Option<String> {
        match self.sema.source(f)?.value {
            ra_ap_hir::FieldSource::Named(f) => f.ty().map(|t| self.written(&t)),
            ra_ap_hir::FieldSource::Pos(f) => f.ty().map(|t| self.written(&t)),
        }
    }

    fn is_test(i: &impl HasAttrs) -> bool {
        i.attrs().any(|a| {
            let t = a.syntax().text().to_string().replace(' ', "");
            t == "#[test]" || t.starts_with("#[cfg(test") || t.starts_with("#[cfg(any(test")
        })
    }

    fn one(&self, i: &ast::Item, out: &mut String) {
        use ast::Item as I;
        match i {
            I::Fn(f) if !Self::is_test(f) => {
                self.function(f, None, out);
                self.inner(i.syntax(), out)
            }
            I::Struct(s) => self.structure(s, out),
            I::Enum(e) => self.enumeration(e, out),
            I::Impl(m) if !Self::is_test(m) => {
                self.implementation(m, out);
                self.inner(i.syntax(), out)
            }
            I::Trait(t) => self.a_trait(t, out),
            I::Const(c) if !Self::is_test(c) => {
                let name = self.sema.to_const_def(c).and_then(|d| self.item(d)).unwrap_or_else(|| "_".into());
                self.constant("const", &name, c.ty(), c.body(), out);
            }
            I::Static(s) => {
                let name = self.sema.to_static_def(s).and_then(|d| self.item(d)).unwrap();
                self.constant("static", &name, s.ty(), s.body(), out);
            }
            I::TypeAlias(t) => {
                let name = self.sema.to_type_alias_def(t).and_then(|d| self.item(d)).unwrap();
                if self.replaced(&name, out) {
                    return;
                }
                let generics = self.generics(t.generic_param_list(), None, &mut Vec::new());
                let what = self.written(&t.ty().unwrap());
                let generics = if what.contains("Cell[") { generics } else { generics.replace('[', "[ref ").replace(", ", ", ref ") };
                *out += &format!("pub type {name}{generics} = {what};\n\n");
            }
            I::MacroCall(m) => match self.sema.expand_macro_call(m) {
                Some(n) => {
                    for c in n.value.descendants().filter_map(ast::MacroItems::cast).take(1) {
                        for i in c.items() {
                            self.one(&i, out);
                        }
                    }
                }
                None => self.problem(format!("macro {}", m.path().map_or(String::new(), |p| p.syntax().text().to_string()))),
            },
            _ => {}
        }
    }

    fn constant(&self, word: &str, name: &str, ty: Option<ast::Type>, body: Option<ast::Expr>, out: &mut String) {
        if name == "_" || self.replaced(name, out) {
            return;
        }
        self.fixed.set(true);
        let ty = ty.map_or("_".into(), |t| self.written(&t));
        self.fixed.set(false);
        let body_is_table = body.as_ref().is_some_and(|b| b.syntax().ancestors().skip(1).find(|a| ast::Item::can_cast(a.kind())).is_some_and(|i| !ast::Impl::can_cast(i.kind()) && (i.parent().is_some_and(|p| p.kind() == SyntaxKind::STMT_LIST) || i.ancestors().skip(1).all(|a| !ast::Impl::can_cast(a.kind()) && !ast::Trait::can_cast(a.kind())))));
        let mut b = Body::new(self);
        b.constant = true;
        b.expected.push(ty.clone());
        let value = body.map(|e| b.argument(&e).s).unwrap_or_default();
        if !b.out.is_empty() {
            self.problem(format!("constant {name} needs statements: {}", b.out[0]));
        }
        // A table is one thing that everybody looks at.
        let word = if ty.starts_with('[') && body_is_table { "static" } else { word };
        *out += &format!("pub {word} {name}: {ty} = {value};\n\n");
    }

    pub fn generics(&self, list: Option<ast::GenericParamList>, wheres: Option<ast::WhereClause>, extra: &mut Vec<String>) -> String {
        let mut all = Vec::new();
        for p in list.into_iter().flat_map(|l| l.type_or_const_params()) {
            match p {
                ast::TypeOrConstParam::Type(t) => {
                    let name = t.name().unwrap().text().to_string();
                    let mut bounds = self.bounds(&t);
                    for w in wheres.iter().flat_map(|w| w.predicates()) {
                        if w.ty().is_some_and(|x| x.syntax().text() == name.as_str()) {
                            bounds.extend(self.bounds(&w));
                        }
                    }
                    all.push(if bounds.is_empty() { name } else { format!("{name}: {}", bounds.join(" + ")) });
                }
                ast::TypeOrConstParam::Const(c) => all.push(format!("const {}: {}", c.name().unwrap().text(), self.written(&c.ty().unwrap()))),
            }
        }
        all.append(extra);
        if all.is_empty() { String::new() } else { format!("[{}]", all.join(", ")) }
    }

    fn derives(&self, i: &impl HasAttrs, also: &[&str]) -> String {
        let text: String = i.attrs().map(|a| a.syntax().text().to_string()).filter(|t| t.starts_with("#[derive")).collect();
        let mut all: Vec<&str> = ["PartialEq", "Eq", "PartialOrd", "Ord", "Hash", "Clone", "Copy", "Default"].into_iter().filter(|d| text.split(|c: char| !c.is_alphanumeric()).any(|w| w == *d)).collect();
        all.retain(|d| !also.contains(d));
        if all.is_empty() { String::new() } else { format!("@derive({})\n", all.join(", ")) }
    }

    /// `Default` of a struct with a field for which the derive has nothing.
    fn default_of(&self, s: &ast::Struct, name: &str, out: &mut String) -> bool {
        let Some(ast::FieldList::RecordFieldList(l)) = s.field_list() else { return false };
        let fields: Vec<(String, String)> = l.fields().map(|f| (word(&f.name().unwrap().text()), self.written(&f.ty().unwrap()))).collect();
        // Text, a view, or the target that this runs on.
        let special = |t: &str| {
            let t = t.trim_start_matches("static ");
            match t {
                "&Target" => Some("Target.host()"),
                "str" => Some("\"\""),
                t if t.starts_with("Span[") => Some("[].span()"),
                _ => None,
            }
        };
        let holds = self.sema.to_struct_def(s).is_some_and(|d| self.holds(d.into()));
        if !holds && !fields.iter().any(|f| special(&f.1).is_some()) {
            return false;
        }
        let values: Vec<String> = fields.iter().map(|(n, t)| format!("{n}: {}", special(t).map_or_else(|| format!("{}()", self.library("core.default.make")), String::from))).collect();
        if holds {
            // Not of the trait, whose result borrows nothing.
            self.member(format!("impl {name}"), &format!("pub fn default() {} -> static {name} {{\nreturn {name}({});\n}}\n\n", crate::types::EFFECTS, values.join(", ")));
        } else {
            *out += &format!("impl Default for {name} {{\n    fn default() {} -> {name} {{\n        return {name}({});\n    }}\n}}\n\n", crate::types::EFFECTS, values.join(", "));
        }
        true
    }

    fn structure(&self, s: &ast::Struct, out: &mut String) {
        let Some(def) = self.sema.to_struct_def(s) else { return };
        let name = self.item(def).unwrap();
        if self.replaced(&name, out) {
            return;
        }
        let holds = if self.holds(def.into()) { "ref " } else { "" };
        let has = s.attrs().any(|a| a.syntax().text().to_string().contains("Default"));
        let made = has && self.default_of(s, &name, out);
        *out += &self.derives(s, if made { &["Default"] } else { &[] });
        *out += &format!("pub {holds}struct {name}{} {{\n", self.generics(s.generic_param_list(), s.where_clause(), &mut Vec::new()));
        match s.field_list() {
            Some(ast::FieldList::RecordFieldList(l)) => {
                for f in l.fields() {
                    *out += &format!("    pub {}: {},\n", word(&f.name().unwrap().text()), self.written(&f.ty().unwrap()));
                }
            }
            Some(ast::FieldList::TupleFieldList(l)) => {
                for (i, f) in l.fields().enumerate() {
                    *out += &format!("    pub n{i}: {},\n", self.written(&f.ty().unwrap()));
                }
            }
            None => {}
        }
        *out += "}\n\n";
    }

    fn enumeration(&self, e: &ast::Enum, out: &mut String) {
        let Some(def) = self.sema.to_enum_def(e) else { return };
        let name = self.item(def).unwrap();
        if self.replaced(&name, out) {
            return;
        }
        let holds = if self.holds(def.into()) { "ref " } else { "" };
        let mut first = None;
        let mut text = format!("pub {holds}enum {name}{} {{\n", self.generics(e.generic_param_list(), e.where_clause(), &mut Vec::new()));
        for v in e.variant_list().into_iter().flat_map(|l| l.variants()) {
            let own = snake(&v.name().unwrap().text());
            if v.attrs().any(|a| a.syntax().text() == "#[default]") {
                first = Some(own.clone());
            }
            let payload = match v.field_list() {
                Some(ast::FieldList::RecordFieldList(l)) => format!("({})", l.fields().map(|f| format!("{}: {}", word(&f.name().unwrap().text()), self.written(&f.ty().unwrap()))).collect::<Vec<_>>().join(", ")),
                Some(ast::FieldList::TupleFieldList(l)) => format!("({})", l.fields().map(|f| self.written(&f.ty().unwrap())).collect::<Vec<_>>().join(", ")),
                None => String::new(),
            };
            text += &format!("    {own}{payload},\n");
        }
        // The names of the variants, as Rust shows them to who looks for a mistake.
        let debug = e.attrs().any(|a| a.syntax().text().to_string().contains("Debug"));
        if debug && self.is_choice(def.into()) {
            let arms: String = e.variant_list().into_iter().flat_map(|l| l.variants()).map(|v| format!("{name}.{} => \"{}\",\n", snake(&v.name().unwrap().text()), v.name().unwrap().text())).collect();
            self.member(format!("impl {name}"), &format!("pub fn shown(self) -> static str {{\nreturn match self {{\n{arms}}};\n}}\n\n"));
        }
        *out += &self.derives(e, &["Default"]);
        *out += &text;
        *out += "}\n\n";
        if let Some(v) = first {
            *out += &format!("impl Default for {name} {{\n    fn default() effects [] -> {name} {{\n        return {name}.{v};\n    }}\n}}\n\n");
        }
    }

    fn a_trait(&self, t: &ast::Trait, out: &mut String) {
        let name = self.sema.to_trait_def(t).and_then(|d| self.item(d)).unwrap();
        *out += &format!("pub trait {name}{} {{\n", self.generics(t.generic_param_list(), t.where_clause(), &mut Vec::new()));
        for i in t.assoc_item_list().into_iter().flat_map(|l| l.assoc_items()) {
            match i {
                ast::AssocItem::Fn(f) => self.function(&f, Some("trait"), out),
                ast::AssocItem::TypeAlias(a) => *out += &format!("    type ref {};\n", a.name().unwrap().text()),
                other => self.problem(format!("in a trait: {}", other.syntax().kind() as u16)),
            }
        }
        *out += "}\n\n";
    }

    fn implementation(&self, i: &ast::Impl, out: &mut String) {
        let ty = i.self_ty().unwrap();
        if matches!(ty, ast::Type::RefType(_)) {
            return;
        }
        let of = i.trait_().map(|t| t.syntax().text().to_string());
        let short = of.as_deref().map(|t| t.split('<').next().unwrap().rsplit("::").next().unwrap().trim().to_string());
        let generics = self.generics(i.generic_param_list(), i.where_clause(), &mut Vec::new());
        let me = self.written(&ty);
        let me = me.strip_prefix("static ").unwrap_or(&me).to_string();
        let own = me.split('[').next().unwrap().to_string();
        // Traits that Opoka does not have: their functions belong to the type.
        let inherent = matches!(short.as_deref(), None | Some("Display" | "From" | "FromStr" | "Extend" | "FromIterator" | "BitOr" | "BitOrAssign" | "BitAnd" | "BitAndAssign" | "Add" | "AddAssign" | "Sub" | "SubAssign" | "Mul" | "Not" | "Neg"));
        if matches!(short.as_deref(), Some("Error" | "Debug")) || short.as_deref().is_some_and(|t| self.replaced(&format!("{t} for {own}"), out)) {
            return;
        }
        let head = if inherent { format!("impl{generics} {me}") } else {
            let t = short.as_deref().unwrap();
            let known = match t {
                "Deref" | "DerefMut" | "Index" | "IndexMut" => self.library(&format!("core.ops.{t}")),
                _ => self.written(&i.trait_().unwrap()),
            };
            format!("impl{generics} {known} for {me}")
        };
        let mut body = String::new();
        for a in i.assoc_item_list().into_iter().flat_map(|l| l.assoc_items()) {
            match a {
                ast::AssocItem::Fn(f) if !Self::is_test(&f) => {
                    let name = f.name().unwrap().text().to_string();
                    if inherent && short.is_none() && self.replaced(&format!("{own}.{name}"), &mut body) {
                        continue;
                    }
                    self.function(&f, Some(short.as_deref().unwrap_or("")), &mut body)
                }
                ast::AssocItem::Const(c) => {
                    let name = c.name().unwrap().text().to_string();
                    self.constant("const", &name, c.ty(), c.body(), &mut body);
                }
                ast::AssocItem::TypeAlias(a) if !inherent => body += &format!("    type {} = {};\n\n", a.name().unwrap().text(), self.written(&a.ty().unwrap())),
                _ => {}
            }
        }
        if short.as_deref() == Some("Display") {
            body += &format!("pub fn shown(&self) {} -> String {{\nvar out: String = String.new();\nself.show_in(&mut out);\nreturn out;\n}}\n\n", crate::types::EFFECTS);
        }
        if inherent {
            self.member(head, &body);
        } else {
            *out += &format!("{head} {{\n{body}}}\n\n");
        }
    }

    /// `within` is the trait that is implemented, `trait` in the declaration of one, and empty for a type's own functions.
    pub fn function(&self, f: &ast::Fn, within: Option<&str>, out: &mut String) {
        let raw = f.name().unwrap().text().to_string();
        if std::env::var("PORT_LOG").is_ok() {
            eprintln!("{} {raw}", self.here.borrow());
        }
        let def = self.sema.to_fn_def(f);
        let mut b = Body::new(self);
        let name = match within {
            None => def.and_then(|d| self.item(ModuleDef::Function(d))).unwrap_or(raw.clone()),
            Some("Display") => "show_in".into(),
            Some("From") => {
                let t = f.param_list().and_then(|l| l.params().next()).and_then(|p| p.ty()).and_then(|t| self.sema.resolve_type(&t)).and_then(|t| self.ty(&t)).unwrap_or_default();
                self.conversion(&t)
            }
            Some("Deref") => "target".into(),
            Some("DerefMut") => "target_mut".into(),
            Some("Index") => "at".into(),
            Some("IndexMut") => "at_mut".into(),
            Some(_) => word(&raw),
        };
        if within.is_none() && self.replaced(&name, out) {
            return;
        }
        let mut params: Vec<Param> = Vec::new();
        let mut types: Vec<String> = Vec::new();
        let mut extra = Vec::new();
        let mut start = Vec::new();
        let list = f.param_list().unwrap();
        // The borrows that the type of `self` holds.
        let mut of_self = BTreeSet::new();
        if let Some(i) = f.syntax().ancestors().find_map(ast::Impl::cast)
            && let Some(t) = i.self_ty()
        {
            lifetimes(self, t.syntax(), &mut of_self);
        }
        if let Some(s) = list.self_param() {
            let (by, mutable) = (s.amp_token().is_some(), s.mut_token().is_some());
            types.push(if by { format!("&{}self", if mutable { "mut " } else { "" }) } else { "self".into() });
            let own: BTreeSet<String> = [s.lifetime().map_or("_".into(), |l| l.text().to_string())].into();
            params.push(if by { Param { name: "self".into(), outer: own, inner: of_self.clone(), mutable } } else { Param { name: "self".into(), outer: of_self.clone(), inner: BTreeSet::new(), mutable: false } });
            if !by && mutable {
                b.changing_self = true;
            }
        }
        for (i, p) in list.params().enumerate() {
            let (Some(pat), Some(ty)) = (p.pat(), p.ty()) else { continue };
            let mut list_of = None;
            let mut changing = None;
            let text = if let Some(bound) = self.changing_closure(&ty) {
                extra.push(format!("F{i}: {bound}"));
                changing = Some(bound);
                format!("&mut F{i}")
            } else {
                match (&ty, self.passed(&ty)) {
                    (_, Passing::Into(_, t)) => t,
                    (_, Passing::Items(t)) => {
                        list_of = Some(format!("Vec[{t}]"));
                        format!("Vec[{t}]")
                    }
                    (ast::Type::ImplTraitType(t), _) => {
                        let bounds = t.type_bound_list().map(|l| l.bounds().filter_map(|b| b.ty()).filter(|t| !matches!(t.syntax().text().to_string().as_str(), "Send" | "Sync")).map(|t| self.callable(&t).unwrap_or_else(|| self.written(&t))).collect::<Vec<_>>().join(" + ")).unwrap_or_default();
                        extra.push(format!("F{i}: {bounds}"));
                        format!("F{i}")
                    }
                    (t, _) => self.written(t),
                }
            };
            let (outer, inner, mutable) = parts(self, &ty);
            let own = b.parameter(&pat, &text, i, &mut start);
            if list_of.is_some() && !ty.syntax().text().to_string().contains("IntoIterator") {
                // In the function it is an iterator.
                if let ast::Pat::IdentPat(p) = &pat {
                    b.lists.push(p.name().unwrap().text().to_string());
                }
            }
            if let Some(bound) = changing {
                b.callables.insert(own.clone(), bound);
            }
            types.push(format!("{own}: {text}"));
            b.types.insert(own.clone(), text.clone());
            params.push(Param { name: own, outer, inner, mutable });
        }
        // What a function stores behind an exclusive borrow may come from every other value with this lifetime.
        for i in 0..params.len() {
            if !params[i].mutable {
                continue;
            }
            let named: Vec<&String> = params[i].inner.iter().filter(|l| l.starts_with('\'')).collect();
            let mut from: Vec<String> = Vec::new();
            for (j, p) in params.iter().enumerate().filter(|x| x.0 != i) {
                let _ = j;
                if named.iter().any(|l| p.outer.contains(*l)) {
                    from.push(p.name.clone());
                } else if named.iter().any(|l| p.inner.contains(*l)) {
                    from.push(format!("*{}", p.name));
                }
            }
            if !from.is_empty() {
                types[i] += &clause(from);
            }
        }
        let ret = f.ret_type().and_then(|r| r.ty());
        let is_text = matches!(within, Some("Display")) || ret.as_ref().is_some_and(|t| matches!(t.syntax().text().to_string().as_str(), "fmt::Result" | "std::fmt::Result"));
        b.gives = ret.as_ref().map(|t| self.written(t));
        let mut result = String::new();
        if let Some(t) = ret.as_ref().filter(|_| !is_text) {
            let text = match t {
                ast::Type::ImplTraitType(i) => {
                    // The values, all at once.
                    let item = self.item_of(i);
                    b.collects = true;
                    b.item = Some(item.clone());
                    format!("{}[{item}]", self.library("alloc.vec.IntoIter"))
                }
                t => self.written(t),
            };
            let mut held = BTreeSet::new();
            lifetimes(self, t.syntax(), &mut held);
            if t.syntax().text().to_string().split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == "Self") {
                held.extend(of_self.iter().filter(|l| *l != "_").cloned());
            }
            let mut from = Vec::new();
            if !held.is_empty() && !text.starts_with("static ") {
                for p in &params {
                    let elided = held.contains("_");
                    let me = params[0].name == "self" && p.name == "self";
                    let others = params[0].name != "self";
                    if p.outer.iter().any(|l| l != "_" && held.contains(l)) || elided && p.outer.contains("_") && (me || others) {
                        from.push(p.name.clone());
                    }
                    if p.inner.iter().any(|l| l != "_" && held.contains(l)) || elided && !me && others && p.inner.contains("_") && p.outer.is_empty() {
                        from.push(format!("*{}", p.name));
                    }
                }
            }
            // Text from a type parameter that may borrow.
            result = if text == "()" { String::new() } else { format!(" -> {text}{}", if from.is_empty() { String::new() } else { clause(from) }) };
        }
        let generics = self.generics(f.generic_param_list(), f.where_clause(), &mut extra);
        let effects = match (within, raw.as_str()) {
            (Some("Drop" | "Deref" | "DerefMut" | "PartialEq" | "Ord" | "PartialOrd" | "Hash" | "Index" | "IndexMut"), _) => match raw.as_str() {
                "drop" | "deref" | "deref_mut" => " effects []",
                _ => "",
            },
            _ if f.const_token().is_some() => "",
            _ => " effects [alloc, trap]",
        };
        let unsafe_ = if f.unsafe_token().is_some() { "unsafe " } else { "" };
        let shown = if !matches!(within, Some("trait" | "Deref" | "DerefMut" | "PartialEq" | "Eq" | "Ord" | "PartialOrd" | "Hash" | "Index" | "IndexMut" | "Drop" | "Default" | "Clone" | "Iterator" | "IntoIterator")) && !within.is_some_and(|w| self.is_trait_of_ours(f, w)) { "pub " } else { "" };
        *out += &format!("{shown}{unsafe_}fn {name}{generics}({}){effects}{result}", types.join(", "));
        let Some(body) = f.body() else {
            *out += ";\n\n";
            return;
        };
        b.is_text = is_text;
        b.ret = def.map(|d| d.ret_type(self.db));
        b.me = def.and_then(|d| d.self_param(self.db)).map(|p| p.ty(self.db));
        let text = b.function(&body, start);
        *out += &format!(" {{\n{text}}}\n\n");
    }

    /// What an `impl Iterator<Item = T>` gives.
    pub fn item_of(&self, i: &ast::ImplTraitType) -> String {
        i.syntax().descendants().filter_map(ast::AssocTypeArg::cast).find_map(|a| a.ty()).map_or("()".into(), |t| self.written(&t))
    }
    /// Whether a function implements one of a trait that is written too.
    fn is_trait_of_ours(&self, f: &ast::Fn, _: &str) -> bool {
        let Some(i) = f.syntax().ancestors().find_map(ast::Impl::cast) else { return false };
        let Some(ast::Type::PathType(p)) = i.trait_() else { return false };
        matches!(p.path().and_then(|p| self.sema.resolve_path(&p)), Some(PathResolution::Def(d @ ModuleDef::Trait(_))) if self.names.get(&d).is_some())
    }
}

pub fn clause(mut from: Vec<String>) -> String {
    from.sort_by_key(|f| f.starts_with('*'));
    from.dedup();
    if from.len() == 1 { format!(" in {}", from[0]) } else { format!(" in [{}]", from.join(", ")) }
}
