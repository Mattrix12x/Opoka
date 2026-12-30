//! What `@derive` writes (TYP-39, CMP-8). Derived implementations are ordinary declarations, made as
//! text and then read, so that nothing after this treats them differently. They name everything by its
//! full path, and call methods through their traits, so nothing in the module can come in between.

use crate::parser::parse;
use crate::print::{print, print_flat};
use crate::tree::build;
use opoka_tree::{field as f, Kind, Node, Span};
use std::fmt::Write;

/// The implementations that a module's `@derive` attributes ask for, as a module of their own. Each
/// node has the span of the attribute, so that a problem in it is shown there.
pub fn expand(file: &Node) -> Option<Node> {
    let mut items = Vec::new();
    for item in file.list(f::FILE_ITEMS) {
        let (attrs, name) = match item.kind {
            Kind::Struct => (item.list(f::STRUCT_ATTRS), item.text(f::STRUCT_NAME)),
            Kind::Enum => (item.list(f::ENUM_ATTRS), item.text(f::ENUM_NAME)),
            Kind::Union => (item.list(f::UNION_ATTRS), item.text(f::UNION_NAME)),
            _ => continue,
        };
        let Some(name) = name else { continue };
        for a in attrs.iter().filter(|a| a.text(f::ATTR_NAME) == Some("derive")) {
            for word in a.list(f::ATTR_ARGS).iter().filter_map(|w| if w.kind == Kind::AttrWord { w.text(f::ATTR_WORD_NAME) } else { None }) {
                let Some(text) = implementation(item, name, word) else { continue };
                let built = build(&parse(&text), &text);
                debug_assert!(built.issues.is_empty() && !built.root.has_errors(), "{text}");
                for n in built.root.list(f::FILE_ITEMS) {
                    let mut n = n.clone();
                    place(&mut n, a.span);
                    items.push(n);
                }
            }
        }
    }
    if items.is_empty() {
        return None;
    }
    let mut out = Node::new(Kind::File);
    out.set(f::FILE_ITEMS, opoka_tree::Value::List(items));
    Some(out)
}

/// The derived implementations of a module as canonical text.
pub fn expanded_text(file: &Node) -> String {
    expand(file).map_or(String::new(), |n| print(&n))
}

fn place(n: &mut Node, span: Span) {
    n.span = span;
    for v in &mut n.fields {
        match v {
            opoka_tree::Value::Node(x) => place(x, span),
            opoka_tree::Value::List(x) => x.iter_mut().for_each(|x| place(x, span)),
            _ => {}
        }
    }
}

struct Case<'t> {
    /// `Shape.circle`, or the name of the struct.
    path: String,
    fields: Vec<&'t str>,
    positional: usize,
    /// The fields of a packed struct or of a bit layout cannot be borrowed.
    copied: bool,
    /// Which fields are views of static data. A copy of such a view borrows nothing, unlike a clone of the view.
    fixed: Vec<bool>,
}

/// Whether a field is `static str`, a static span or a static borrow.
fn is_fixed(field: &Node, ty: usize) -> bool {
    let Some(t) = field.node(ty).filter(|t| t.kind == Kind::TypeStatic) else { return false };
    is_view(t)
}

fn is_view(t: &Node) -> bool {
    let text = print_flat(t);
    ["static str", "static Span[", "static &"].iter().any(|x| text.starts_with(x)) && !text.starts_with("static &mut")
}

impl Case<'_> {
    /// Takes a struct apart: `a0`, `a1` and so on borrow its fields, or copies of them.
    fn take(&self, from: &str, prefix: &str) -> String {
        if !self.copied {
            return format!("let {} = {from};\n", self.pattern(prefix));
        }
        let all = |each: &dyn Fn(usize) -> String| (0..self.count()).map(each).collect::<Vec<_>>().join(", ");
        let (copies, fields) = (all(&|i| format!("of_{prefix}{i}")), all(&|i| format!("{from}.{}", self.fields[i])));
        let (names, borrows) = (all(&|i| format!("{prefix}{i}")), all(&|i| format!("&of_{prefix}{i}")));
        format!("let ({copies}, _) = ({fields}, ());\nlet ({names}, _) = ({borrows}, ());\n")
    }
    fn count(&self) -> usize {
        self.fields.len() + self.positional
    }
    /// A pattern that binds the fields to `a0`, `a1` and so on.
    fn pattern(&self, prefix: &str) -> String {
        let binds: Vec<String> = match self.positional {
            0 => self.fields.iter().enumerate().map(|(i, x)| format!("{x}: {prefix}{i}")).collect(),
            n => (0..n).map(|i| format!("{prefix}{i}")).collect(),
        };
        if binds.is_empty() { self.path.clone() } else { format!("{}({})", self.path, binds.join(", ")) }
    }
    /// A value made from one expression for each field.
    fn value(&self, each: impl Fn(usize) -> String) -> String {
        let parts: Vec<String> = match self.positional {
            0 => self.fields.iter().enumerate().map(|(i, x)| format!("{x}: {}", each(i))).collect(),
            n => (0..n).map(each).collect(),
        };
        format!("{}({})", self.path, parts.join(", "))
    }
}

fn cases<'t>(item: &'t Node, name: &str) -> Vec<Case<'t>> {
    if item.kind == Kind::Union {
        return Vec::new();
    }
    if item.kind == Kind::Struct {
        // The reserved bits of a bit layout have no name and no value of their own.
        let named = || item.list(f::STRUCT_FIELDS).iter().filter(|x| x.text(f::FIELD_NAME).is_some_and(|x| x != "_"));
        let fields = named().filter_map(|x| x.text(f::FIELD_NAME)).collect();
        let fixed = named().map(|x| is_fixed(x, f::FIELD_TYPE)).collect();
        let copied = item.list(f::STRUCT_ATTRS).iter().any(|a| {
            let first = a.list(f::ATTR_ARGS).first().and_then(|x| x.text(f::ATTR_WORD_NAME));
            a.text(f::ATTR_NAME) == Some("layout") && matches!(first, Some("packed" | "bits"))
        });
        return vec![Case { path: name.to_string(), fields, positional: 0, copied, fixed }];
    }
    item.list(f::ENUM_VARIANTS).iter().map(|v| variant(name, v)).collect()
}

/// The case that a variant is.
fn variant<'t>(name: &str, v: &'t Node) -> Case<'t> {
    let path = format!("{name}.{}", v.text(f::VARIANT_NAME).unwrap_or(""));
    match v.node(f::VARIANT_PAYLOAD) {
        Some(p) if p.kind == Kind::PayloadNamed => {
            Case { path, fields: p.list(f::PAYLOAD_NAMED_FIELDS).iter().filter_map(|x| x.text(f::PAYLOAD_FIELD_NAME)).collect(), positional: 0, copied: false, fixed: p.list(f::PAYLOAD_NAMED_FIELDS).iter().map(|x| is_fixed(x, f::PAYLOAD_FIELD_TYPE)).collect() }
        }
        Some(p) => Case { path, fields: Vec::new(), positional: p.list(f::PAYLOAD_POSITIONAL_TYPES).len(), copied: false, fixed: p.list(f::PAYLOAD_POSITIONAL_TYPES).iter().map(|t| t.kind == Kind::TypeStatic && is_view(t)).collect() },
        None => Case { path, fields: Vec::new(), positional: 0, copied: false, fixed: Vec::new() },
    }
}

fn implementation(item: &Node, name: &str, of: &str) -> Option<String> {
    let is_enum = item.kind == Kind::Enum;
    let (generics, modifier) = match item.kind {
        Kind::Enum => (item.list(f::ENUM_GENERICS), item.word(f::ENUM_MODIFIER)),
        Kind::Union => (item.list(f::UNION_GENERICS), None),
        _ => (item.list(f::STRUCT_GENERICS), item.word(f::STRUCT_MODIFIER)),
    };
    let (mut params, mut args, mut borrows) = (Vec::new(), Vec::new(), matches!(modifier, Some("ref" | "ref_linear")));
    for g in generics {
        match g.kind {
            Kind::GenericType => {
                let p = g.text(f::GENERIC_TYPE_NAME)?;
                let mut bounds: Vec<String> = g.list(f::GENERIC_TYPE_BOUNDS).iter().map(print_flat).collect();
                bounds.push(trait_path(of).to_string());
                let words = [(g.flag(f::GENERIC_TYPE_REF), "ref "), (g.flag(f::GENERIC_TYPE_LINEAR), "linear ")];
                let words: String = words.iter().filter(|w| w.0).map(|w| w.1).collect();
                borrows |= g.flag(f::GENERIC_TYPE_REF);
                params.push(format!("{words}{p}: {}", bounds.join(" + ")));
                args.push(p.to_string());
            }
            Kind::GenericItem => params.push(print_flat(g)),
            Kind::GenericConst => {
                params.push(print_flat(g));
                args.push(g.text(f::GENERIC_CONST_NAME)?.to_string());
            }
            _ => return None,
        }
    }
    let list = |x: &[String]| if x.is_empty() { String::new() } else { format!("[{}]", x.join(", ")) };
    let me = format!("{name}{}", list(&args));
    let cases = cases(item, name);
    let body = match of {
        // Nothing says which field of a union has a value, so its bytes are copied (TYP-39).
        "Clone" if item.kind == Kind::Union => format!("fn clone(&self) -> {me} {{\nreturn *self;\n}}\n"),
        "Default" if item.kind == Kind::Union => {
            let why = "a union has no field that needs a value";
            format!("fn default() effects [alloc, trap] -> {me} {{\nunsafe(\"{why}\") {{\nreturn core.mem.zeroed();\n}}\n}}\n")
        }
        _ if item.kind == Kind::Union => return None,
        "PartialEq" => equality(&me, &cases, is_enum),
        "PartialOrd" => order(&me, &cases, is_enum, true),
        "Ord" => order(&me, &cases, is_enum, false),
        "Hash" => hash(&cases, is_enum),
        "Clone" => clone(&me, &cases, is_enum, borrows),
        "Format" => format_(&cases, is_enum),
        "Default" if !is_enum => {
            format!("fn default() effects [alloc, trap] -> {me} {{\nreturn {};\n}}\n", cases[0].value(|_| "core.default.make()".into()))
        }
        "Encode" => encode(item, &cases, is_enum),
        "Decode" => decode(item, &me, &cases, is_enum),
        "Eq" => String::new(),
        _ => return None,
    };
    let of = trait_path(of);
    Some(format!("impl{} {of} for {me} {{\n{body}}}\n", list(&params)))
}

/// How derived code names a trait: those of the prelude by their name, and others by their path.
fn trait_path(of: &str) -> &str {
    match of {
        "Encode" => "alloc.codec.Encode",
        "Decode" => "alloc.codec.Decode",
        _ => of,
    }
}

/// What `@encoded` says about a field or a variant, and its name in a format, in quotes (ATT-16).
struct Encoded {
    name: String,
    skip: bool,
    default: bool,
}

fn encoded(item: &Node, attrs: &[Node], name: &str) -> Encoded {
    let args = |attrs: &[Node]| -> Vec<Node> { attrs.iter().filter(|a| a.text(f::ATTR_NAME) == Some("encoded")).flat_map(|a| a.list(f::ATTR_ARGS).to_vec()).collect() };
    let own = args(attrs);
    let has = |word: &str| own.iter().any(|a| a.kind == Kind::AttrWord && a.text(f::ATTR_WORD_NAME) == Some(word));
    let given = own.iter().find(|a| a.kind != Kind::AttrWord).map(print_flat);
    let style = args(item.list(if item.kind == Kind::Enum { f::ENUM_ATTRS } else { f::STRUCT_ATTRS }));
    let style = style.first().and_then(|a| a.text(f::ATTR_WORD_NAME)).unwrap_or("");
    let capital = |w: &str| w[..1.min(w.len())].to_ascii_uppercase() + &w[1.min(w.len())..];
    let words: Vec<&str> = name.split('_').filter(|w| !w.is_empty()).collect();
    let spelled = match style {
        "camel_case" => words.iter().enumerate().map(|(i, w)| if i == 0 { w.to_string() } else { capital(w) }).collect(),
        "pascal_case" => words.iter().map(|w| capital(w)).collect(),
        "kebab_case" => words.join("-"),
        "upper_case" => name.to_ascii_uppercase(),
        _ => name.to_string(),
    };
    Encoded { name: given.unwrap_or(format!("\"{spelled}\"")), skip: has("skip"), default: has("default") }
}

/// The names, types and attributes of the fields of each case.
fn encoded_fields(item: &Node) -> Vec<Vec<(Encoded, String)>> {
    if item.kind == Kind::Struct {
        let fields = item.list(f::STRUCT_FIELDS).iter().filter(|x| x.text(f::FIELD_NAME) != Some("_"));
        return vec![fields.map(|x| (encoded(item, x.list(f::FIELD_ATTRS), x.text(f::FIELD_NAME).unwrap_or("")), x.node(f::FIELD_TYPE).map_or(String::new(), print_flat))).collect()];
    }
    let of = |v: &Node| match v.node(f::VARIANT_PAYLOAD) {
        Some(p) if p.kind == Kind::PayloadNamed => p.list(f::PAYLOAD_NAMED_FIELDS).iter().map(|x| {
            (encoded(item, &[], x.text(f::PAYLOAD_FIELD_NAME).unwrap_or("")), x.node(f::PAYLOAD_FIELD_TYPE).map_or(String::new(), print_flat))
        }).collect(),
        Some(p) => p.list(f::PAYLOAD_POSITIONAL_TYPES).iter().map(|t| (Encoded { name: String::new(), skip: false, default: false }, print_flat(t))).collect(),
        None => Vec::new(),
    };
    item.list(f::ENUM_VARIANTS).iter().map(of).collect()
}

fn encode(item: &Node, cases: &[Case], is_enum: bool) -> String {
    const TO: &str = "alloc.codec.Encoder";
    let fields = encoded_fields(item);
    let map = |fields: &[(Encoded, String)]| {
        let there: Vec<usize> = (0..fields.len()).filter(|i| !fields[*i].0.skip).collect();
        let mut out = format!("{TO}.begin_map(to, {});\n", there.len());
        for i in there {
            let _ = writeln!(out, "{TO}.text(to, {});\nalloc.codec.Encode.encode(a{i}, to);", fields[i].0.name);
        }
        out + &format!("{TO}.end_map(to);\n")
    };
    if !is_enum {
        let c = &cases[0];
        let take = if c.count() > 0 { c.take("self", "a") } else { String::new() };
        return format!("fn encode[ref E: {TO}](&self, to: &mut E) effects [alloc, trap] {{\n{take}{}}}\n", map(&fields[0]));
    }
    let mut body = String::from("match self {\n");
    for ((c, v), fields) in cases.iter().zip(item.list(f::ENUM_VARIANTS)).zip(&fields) {
        let name = encoded(item, v.list(f::VARIANT_ATTRS), v.text(f::VARIANT_NAME).unwrap_or("")).name;
        let inner = match (c.positional, c.fields.len()) {
            (0, 0) => {
                let _ = writeln!(body, "{} => {{\n{TO}.text(to, {name});\n}}", c.path);
                continue;
            }
            (1, _) => "alloc.codec.Encode.encode(a0, to);\n".into(),
            (0, _) => map(fields),
            (n, _) => format!("{TO}.begin_list(to, {n});\n{}{TO}.end_list(to);\n", (0..n).map(|i| format!("alloc.codec.Encode.encode(a{i}, to);\n")).collect::<String>()),
        };
        let _ = writeln!(body, "{} => {{\n{TO}.begin_map(to, 1);\n{TO}.text(to, {name});\n{inner}{TO}.end_map(to);\n}}", c.pattern("a"));
    }
    format!("fn encode[ref E: {TO}](&self, to: &mut E) effects [alloc, trap] {{\n{body}}}\n}}\n")
}

fn decode(item: &Node, me: &str, cases: &[Case], is_enum: bool) -> String {
    const FROM: &str = "alloc.codec.Decoder";
    let fields = encoded_fields(item);
    // Reads the fields of a map, in whatever order they come, and gives the value of the case.
    let map = |c: &Case, fields: &[(Encoded, String)]| {
        let mut out = String::new();
        for (i, (_, ty)) in fields.iter().enumerate().filter(|(_, x)| !x.0.skip) {
            let _ = writeln!(out, "var a{i}: Option[{ty}] = Option.none;");
        }
        let _ = writeln!(out, "try {FROM}.begin_map(from);\nwhile try {FROM}.more(from) {{\nlet key: String = try {FROM}.text(from);\nmatch key.as_str() {{");
        for (i, (e, _)) in fields.iter().enumerate().filter(|(_, x)| !x.0.skip) {
            let _ = writeln!(out, "{} => {{\na{i} = Option.some(try alloc.codec.field(from, {}));\n}}", e.name, e.name);
        }
        let _ = writeln!(out, "_ => {{\ntry {FROM}.skip(from);\n}}\n}}\n}}");
        let value = c.value(|i| {
            let e = &fields[i].0;
            match (e.skip, e.default) {
                (true, _) => "core.default.make()".into(),
                (_, true) => format!("(a{i} orelse core.default.make())"),
                _ => format!("try alloc.codec.found(a{i}, &*from, {})", e.name),
            }
        });
        (out, if c.count() == 0 { format!("{}()", c.path) } else { value })
    };
    let head = format!("fn decode[ref D: {FROM}](from: &mut D) fails alloc.codec.DecodeError effects [alloc, trap] -> {me} {{\n");
    if !is_enum {
        let (read, value) = map(&cases[0], &fields[0]);
        return format!("{head}{read}return {value};\n}}\n");
    }
    let mut body = String::from("let (name, holds) = try alloc.codec.variant(from);\nmatch (name.as_str(), holds) {\n");
    let mut known = Vec::new();
    for ((c, v), fields) in cases.iter().zip(item.list(f::ENUM_VARIANTS)).zip(&fields) {
        let name = encoded(item, v.list(f::VARIANT_ATTRS), v.text(f::VARIANT_NAME).unwrap_or("")).name;
        known.push(name.trim_matches('"').to_string());
        let (read, value) = match (c.positional, c.fields.len()) {
            (0, 0) => {
                let _ = writeln!(body, "({name}, false) => {{\nreturn {};\n}}", c.path);
                continue;
            }
            (1, _) => (String::new(), format!("{}(try alloc.codec.field(from, {name}))", c.path)),
            (0, _) => map(c, fields),
            (n, _) => {
                let mut read = format!("try {FROM}.begin_list(from);\n");
                for (i, (_, ty)) in fields.iter().enumerate() {
                    let _ = writeln!(read, "let a{i}: {ty} = try alloc.codec.element(from, {i});");
                }
                read += "try alloc.codec.end(from);\n";
                (read, format!("{}({})", c.path, (0..n).map(|i| format!("a{i}")).collect::<Vec<_>>().join(", ")))
            }
        };
        let _ = writeln!(body, "({name}, true) => {{\n{read}let out: {me} = {value};\ntry alloc.codec.end(from);\nreturn out;\n}}");
    }
    let _ = writeln!(body, "_ => {{\nfail alloc.codec.no_variant(&*from, name.as_str(), \"{}\");\n}}\n}}", known.join(", "));
    format!("{head}{body}}}\n")
}

/// A `match` on `self` with one arm for each case, or the arm alone for a struct.
fn each_case(cases: &[Case], is_enum: bool, arm: impl Fn(&Case) -> String) -> String {
    let mut out = String::new();
    if !is_enum {
        let c = &cases[0];
        if c.count() > 0 {
            out += &c.take("self", "a");
        }
        return out + &arm(c);
    }
    out.push_str("match self {\n");
    for c in cases {
        let _ = writeln!(out, "{} => {{\n{}}}", c.pattern("a"), arm(c));
    }
    out + "}\n"
}

/// A `match` on two values of the same case.
fn both(cases: &[Case], arm: impl Fn(&Case) -> String, otherwise: &str) -> String {
    if let [c] = cases && c.copied {
        return c.take("self", "a") + &c.take("other", "b") + &arm(c);
    }
    let mut out = String::from("match (self, other) {\n");
    for c in cases {
        let _ = writeln!(out, "({}, {}) => {{\n{}}}", c.pattern("a"), c.pattern("b"), arm(c));
    }
    if cases.len() > 1 {
        let _ = writeln!(out, "_ => {{\n{otherwise}}}");
    }
    out + "}\n"
}

fn equality(me: &str, cases: &[Case], is_enum: bool) -> String {
    let arm = |c: &Case| {
        let parts: Vec<String> = (0..c.count()).map(|i| format!("*a{i} == *b{i}")).collect();
        format!("return {};\n", if parts.is_empty() { "true".into() } else { parts.join(" and ") })
    };
    let body = if is_enum && cases.is_empty() { "match self {\n}\n".into() } else if !is_enum && cases[0].count() == 0 { "let _ = other;\nreturn true;\n".into() } else { both(cases, arm, "return false;\n") };
    format!("fn eq(&self, other: &{me}) -> bool {{\n{body}}}\n")
}

fn order(me: &str, cases: &[Case], is_enum: bool, partial: bool) -> String {
    let (of, method, ret) = if partial { ("PartialOrd", "partial_cmp", "Option[core.cmp.Ordering]") } else { ("Ord", "cmp", "core.cmp.Ordering") };
    let equal = if partial { "Option.some(core.cmp.Ordering.equal)" } else { "core.cmp.Ordering.equal" };
    let arm = |c: &Case| {
        let mut out = String::new();
        for i in 0..c.count() {
            let _ = writeln!(out, "let c{i}: {ret} = core.cmp.{of}.{method}(a{i}, b{i});\nif c{i} != {equal} {{\nreturn c{i};\n}}");
        }
        out + &format!("return {equal};\n")
    };
    let otherwise = format!("return core.mem.variant_index(self).{method}(&core.mem.variant_index(other));\n");
    let body = if is_enum && cases.is_empty() { "match self {\n}\n".into() } else if !is_enum && cases[0].count() == 0 { format!("let _ = other;\nreturn {equal};\n") } else { both(cases, arm, &otherwise) };
    format!("fn {method}(&self, other: &{me}) -> {ret} {{\n{body}}}\n")
}

fn hash(cases: &[Case], is_enum: bool) -> String {
    let mut body = String::new();
    if is_enum {
        body.push_str("state.write_u64(u64.from(core.mem.variant_index(self)));\n");
    } else if cases[0].count() == 0 {
        body.push_str("let _ = state;\n");
    }
    body += &each_case(cases, is_enum, |c| (0..c.count()).map(|i| format!("core.hash.Hash.hash(a{i}, state);\n")).collect());
    format!("fn hash[H: core.hash.Hasher](&self, state: &mut H) {{\n{body}}}\n")
}

fn clone(me: &str, cases: &[Case], is_enum: bool, borrows: bool) -> String {
    let arm = |c: &Case| if c.count() == 0 && is_enum { format!("return {};\n", c.path) } else { format!("return {};\n", c.value(|i| if c.fixed[i] { format!("*a{i}") } else { format!("core.clone.Clone.clone(a{i})") })) };
    let from = if borrows { " in *self" } else { "" };
    format!("fn clone(&self) effects [alloc, trap] -> {me}{from} {{\n{}}}\n", each_case(cases, is_enum, arm))
}

fn format_(cases: &[Case], is_enum: bool) -> String {
    let arm = |c: &Case| {
        if c.count() == 0 {
            return format!("out.write_str(\"{}{}\");\n", c.path, if is_enum { "" } else { "()" });
        }
        let mut out = String::new();
        for i in 0..c.count() {
            let before = if i == 0 { format!("{}(", c.path) } else { ", ".into() };
            let label = c.fields.get(i).map_or(String::new(), |x| format!("{x}: "));
            let _ = writeln!(out, "out.write_str(\"{before}{label}\");\ncore.fmt.Format.format(a{i}, out);");
        }
        out + "out.write_str(\")\");\n"
    };
    format!("fn format(&self, out: &mut core.fmt.Formatter) {{\n{}}}\n", each_case(cases, is_enum, arm))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_code_is_ordinary_code() {
        let text = "@derive(PartialEq, Copy, Format)\nstruct P {\n    x: i32,\n}\n\n@derive(Clone, Ord)\nenum E[ref T, const N: usize] {\n    a(T),\n    b(n: u8),\n    c,\n}\n";
        let tree = crate::check::check("m", text).tree;
        let out = expanded_text(&tree);
        let again = crate::check::check("m", &out);
        assert!(again.structure.is_empty(), "{out}\n{:?}", again.structure);
        assert_eq!(print(&again.tree), out);
        assert!(out.contains("impl PartialEq for P {") && out.contains("impl[ref T: Clone, const N: usize] Clone for E[T, N] {"), "{out}");
        assert!(out.contains("-> E[T, N] in *self") && !out.contains("Copy"), "{out}");
        assert!(expand(&tree).unwrap().list(f::FILE_ITEMS).iter().all(|n| text[n.span.start as usize..n.span.end as usize].starts_with("@derive")));
        // A union has only these two.
        let tree = crate::check::check("m", "@derive(Copy, Clone)\nunion U[T: Copy] {\n    a: T,\n    b: u8,\n}\n").tree;
        assert_eq!(expanded_text(&tree), "impl[T: Copy + Clone] Clone for U[T] {\n    fn clone(&self) -> U[T] {\n        return *self;\n    }\n}\n");
    }
}
