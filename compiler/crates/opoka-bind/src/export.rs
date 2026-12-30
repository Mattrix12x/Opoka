//! A header for C with the functions that modules of Opoka export, and with the types that they use.

use crate::names::{camel, upper, Names};
use opoka_mir::Layouts;
use opoka_tree::{field as f, Kind as K, Node};
use opoka_types::cx::{Cx, DefKind, Field, Layout, Res};
use opoka_types::ty::{Arg, Const, DefId, Int, Ty, TyKind};
use opoka_types::Program;
use std::collections::HashSet;

/// A type as it stands in a module, if it stands somewhere: names such as `core.c.Int` say more than the type itself.
type Written<'a> = Option<(&'a Node, usize)>;

type Shown = Result<String, String>;

struct Maker<'p, 'a> {
    cx: &'p Cx<'a>,
    layouts: Layouts<'p, 'a>,
    names: Names,
    /// Names of structs and unions, which come first so that pointers can lead to them.
    forward: Vec<String>,
    types: Vec<String>,
    started: HashSet<Ty>,
    typedefs: HashSet<DefId>,
    /// Types that only pointers lead to so far.
    later: Vec<Ty>,
}

/// Words of C and C++ that a parameter or a field cannot have for a name.
const WORDS: &[&str] = &[
    "alignas", "alignof", "auto", "bool", "break", "case", "catch", "char", "class", "const", "constexpr", "continue", "default", "delete", "do", "double",
    "else", "enum", "explicit", "export", "extern", "false", "float", "for", "friend", "goto", "if", "inline", "int", "long", "mutable", "namespace", "new",
    "nullptr", "operator", "private", "protected", "public", "register", "restrict", "return", "short", "signed", "sizeof", "static", "static_assert",
    "struct", "switch", "template", "this", "throw", "true", "try", "typedef", "typeid", "typename", "typeof", "union", "unsigned", "using", "virtual",
    "void", "volatile", "while",
];

fn word(name: &str) -> String {
    if WORDS.contains(&name) { format!("{name}_") } else { name.into() }
}

/// What C calls the types of the module `core.c`.
fn of_c(alias: &str) -> Option<&'static str> {
    Some(match alias {
        "Char" => "char",
        "SChar" => "signed char",
        "UChar" => "unsigned char",
        "Short" => "short",
        "UShort" => "unsigned short",
        "Int" => "int",
        "UInt" => "unsigned int",
        "Long" => "long",
        "ULong" => "unsigned long",
        "LongLong" => "long long",
        "ULongLong" => "unsigned long long",
        "WChar" => "wchar_t",
        "Void" => "void",
        _ => return None,
    })
}

fn number(i: Int) -> String {
    match i {
        Int::Usize => "size_t".into(),
        Int::Isize => "ptrdiff_t".into(),
        i if i.bits() == 128 => if i.signed() { "__int128".into() } else { "unsigned __int128".into() },
        i => format!("{}int{}_t", if i.signed() { "" } else { "u" }, i.bits()),
    }
}

/// What a comment in front of an item says, as a comment of C. `more` stands at its end.
fn comment(n: &Node, more: Option<&str>, indent: &str) -> String {
    let mut lines: Vec<String> = n.trivia.leading.iter().filter_map(|l| l.strip_prefix("///")).map(|l| l.trim_end().replace("*/", "* /")).collect();
    if let Some(m) = more {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(format!(" {m}"));
    }
    match &lines[..] {
        [] => String::new(),
        [one] => format!("{indent}/**{one} */\n"),
        _ => format!("{indent}/**\n{}{indent} */\n", lines.iter().map(|l| format!("{indent} *{l}\n")).collect::<String>()),
    }
}

/// A name with a type in front of it: `int x`, `char *x`.
fn joined(ty: &str, fixed: bool, inner: &str) -> String {
    let before = if fixed && !ty.starts_with("const ") { "const " } else { "" };
    if inner.is_empty() { format!("{before}{ty}") } else { format!("{before}{ty} {inner}") }
}

impl<'a> Maker<'_, 'a> {
    /// A declaration of something with a type. `inner` is what stands around the name so far, `fixed` says that it
    /// cannot be changed, and `behind` that there is a pointer in between, which needs no complete type.
    fn declare(&mut self, ty: Ty, at: Written<'a>, inner: String, fixed: bool, behind: bool) -> Shown {
        if let Some(name) = self.alias(at)? {
            return Ok(joined(&name, fixed, &inner));
        }
        let cx = self.cx;
        let ty = cx.types.plain(cx.norm(ty, &[]));
        // The type arguments as they are written, if this is no name for something else.
        let arg = |i: usize| at.and_then(|(n, m)| Some((n.list(f::TYPE_PATH_SEGMENTS).last().filter(|_| n.kind == K::TypePath)?.list(f::SEGMENT_ARGS).get(i)?, m)));
        match &*cx.types.kind(ty) {
            TyKind::Never => Ok(joined("void", fixed, &inner)),
            TyKind::Tuple(e) if e.is_empty() => Ok(joined("void", fixed, &inner)),
            TyKind::Bool => Ok(joined("bool", fixed, &inner)),
            TyKind::Float(n) => Ok(joined(if *n == 32 { "float" } else { "double" }, fixed, &inner)),
            TyKind::Int(i) => Ok(joined(&number(*i), fixed, &inner)),
            TyKind::Ptr(e) | TyKind::PtrMut(e) => {
                let inner = format!("*{}{inner}", if fixed { "const " } else { "" });
                let reads = matches!(&*cx.types.kind(ty), TyKind::Ptr(_));
                self.pointer(*e, arg(0), inner, reads)
            }
            TyKind::Array(e, Const::Value(n)) => {
                let inner = if inner.starts_with('*') { format!("({inner})[{n}]") } else { format!("{inner}[{n}]") };
                let elem = at.filter(|x| x.0.kind == K::TypeArray).and_then(|(x, m)| Some((x.node(f::TYPE_ARRAY_ELEM)?, m)));
                self.declare(*e, elem, inner, fixed, false)
            }
            TyKind::Fn(s) if s.c => {
                let at = at.filter(|x| x.0.kind == K::TypeExternFn);
                let mut params = Vec::new();
                for (i, p) in s.params.iter().enumerate() {
                    let node = at.and_then(|(x, m)| Some((x.list(f::TYPE_EXTERN_FN_PARAMS).get(i)?, m)));
                    params.push(self.declare(*p, node, String::new(), false, true)?);
                }
                let params = if params.is_empty() { "void".into() } else { params.join(", ") };
                let ret = at.and_then(|(x, m)| Some((x.node(f::TYPE_EXTERN_FN_RET)?, m)));
                self.declare(s.ret, ret, format!("(*{}{inner})({params})", if fixed { "const " } else { "" }), false, true)
            }
            TyKind::Adt(d, args) if cx.is_lang(*d, "Option") => self.declare(args[0].ty().expect("a type"), arg(0), inner, fixed, behind),
            TyKind::Adt(d, args) => Ok(joined(&self.named(ty, *d, args, behind)?, fixed, &inner)),
            _ => Err(format!("C has no type like `{}`", cx.show(ty))),
        }
    }

    /// Something behind a pointer. C sees nothing of what it has no type for.
    fn pointer(&mut self, ty: Ty, at: Written<'a>, inner: String, fixed: bool) -> Shown {
        let cx = self.cx;
        let t = cx.types.plain(cx.norm(ty, &[]));
        let known = match &*cx.types.kind(t) {
            TyKind::Adt(d, _) if cx.def(*d).kind == DefKind::Alias => false,
            TyKind::Adt(d, args) => cx.foreign_safe(t) || args.is_empty() && !cx.modules[cx.def(*d).module].library,
            TyKind::Array(..) | TyKind::Tuple(_) | TyKind::Never => matches!(&*cx.types.kind(t), TyKind::Tuple(e) if e.is_empty()) || cx.foreign_safe(self.element(t)) && !matches!(&*cx.types.kind(t), TyKind::Tuple(_)),
            _ => cx.foreign_safe(t),
        };
        if known { self.declare(ty, at, inner, fixed, true) } else { Ok(joined("void", fixed, &inner)) }
    }
    fn element(&self, mut t: Ty) -> Ty {
        while let TyKind::Array(e, _) = &*self.cx.types.kind(t) {
            t = self.cx.types.plain(*e);
        }
        t
    }

    /// The name that a type is written with, if it is one of `core.c` or a `type` of the program. The program's become
    /// a `typedef`.
    fn alias(&mut self, at: Written<'a>) -> Result<Option<String>, String> {
        let Some((n, module)) = at.filter(|x| x.0.kind == K::TypePath) else { return Ok(None) };
        let cx = self.cx;
        let path: Vec<&str> = n.list(f::TYPE_PATH_SEGMENTS).iter().filter_map(|s| s.text(f::SEGMENT_NAME)).collect();
        let Some((Res::Def(d), used)) = cx.resolve(module, &path) else { return Ok(None) };
        let def = cx.def(d);
        if used != path.len() || def.kind != DefKind::Alias {
            return Ok(None);
        }
        let m = &cx.modules[def.module];
        if m.library && m.path == "core.c" {
            return Ok(of_c(def.name).map(String::from));
        }
        if !cx.generics(d).params.is_empty() {
            return Ok(None);
        }
        let name = self.names.get(&cx.path(d), || def.name.to_string());
        if self.typedefs.insert(d) {
            let value = def.node.node(f::TYPE_ALIAS_VALUE).ok_or("a name for no type")?;
            let ty = cx.lower(value, &cx.scope(d));
            let text = self.declare(ty, Some((value, def.module)), name.clone(), false, true)?;
            self.types.push(format!("{}typedef {text};", comment(def.node, None, "")));
        }
        Ok(Some(name))
    }

    /// A struct, a union or an enum by its name.
    fn named(&mut self, ty: Ty, d: DefId, args: &[Arg], behind: bool) -> Shown {
        let cx = self.cx;
        let def = cx.def(d);
        let shown = cx.show(ty);
        let name = self.names.get(&format!("{} {shown}", cx.path(d)), || if args.is_empty() { def.name.to_string() } else { camel(&shown.replace(|c: char| !c.is_ascii_alphanumeric(), "_")) });
        let layout = cx.layout(d);
        let number_only = def.kind == DefKind::Enum && cx.variants(d).iter().all(|v| v.fields.is_empty());
        if !number_only && self.started.insert(ty) {
            let word = if def.kind == DefKind::Union { "union" } else { "struct" };
            let opaque = layout.is_none();
            let about = if opaque { "/* C sees only pointers to it. */\n" } else { "" };
            self.forward.push(format!("{about}typedef {word} {name} {name};"));
            if !opaque {
                self.later.push(ty);
            }
        }
        if number_only {
            if self.started.insert(ty) {
                let text = self.choice(d, &name, &name, layout);
                self.types.push(text);
            }
        } else if !behind {
            self.define(ty)?;
        }
        Ok(name)
    }

    /// An enum without payloads: C's own if it is an `int`, or else a number with names for its values. They begin with
    /// `prefix`.
    fn choice(&self, d: DefId, name: &str, prefix: &str, layout: Option<Layout>) -> String {
        let cx = self.cx;
        let (n, tags, variants) = (cx.def(d).node, cx.tags(d), cx.variants(d));
        let constant = |i: usize| format!("{}_{}", upper(prefix), variants[i].name.to_ascii_uppercase());
        let list = |keep: &dyn Fn(u128) -> bool| -> String {
            let nodes = n.list(f::ENUM_VARIANTS);
            (0..tags.len()).filter(|i| keep(tags[*i])).map(|i| format!("{}    {} = {},\n", comment(&nodes[i], None, "    "), constant(i), tags[i])).collect()
        };
        let about = comment(n, None, "");
        let Some(Layout::Tag(int)) = layout else { return format!("{about}typedef enum {name} {{\n{}}} {name};", list(&|_| true)) };
        let small = |v: u128| v <= i32::MAX as u128;
        let mut out = format!("{about}typedef {} {name};", number(int));
        if tags.iter().any(|v| small(*v)) {
            out += &format!("\nenum {{\n{}}};", list(&small));
        }
        for i in (0..tags.len()).filter(|i| !small(tags[*i])) {
            out += &format!("\n#define {} (({name}){:#x}{})", constant(i), tags[i], if int.signed() { "LL" } else { "ULL" });
        }
        out
    }

    /// Writes what is in a struct or a union, behind everything that it holds.
    fn define(&mut self, ty: Ty) -> Result<(), String> {
        let Some(i) = self.later.iter().position(|t| *t == ty) else { return Ok(()) };
        self.later.remove(i);
        let cx = self.cx;
        let TyKind::Adt(d, args) = &*cx.types.kind(ty) else { return Ok(()) };
        let (def, layout) = (cx.def(*d), cx.layout(*d));
        let name = self.named(ty, *d, args, true)?;
        // A type argument has no place in the declaration.
        let at = |n: &'a Node| args.is_empty().then_some((n, def.module));
        let variants = cx.variants(*d);
        let mut body = String::new();
        match (def.kind, layout) {
            (DefKind::Enum, _) => {
                let tag = format!("{name}Tag");
                let choice = self.choice(*d, &tag, &name, None);
                self.types.push(choice);
                body += &format!("    {tag} tag;\n");
                let mut parts = String::new();
                for (i, v) in def.node.list(f::ENUM_VARIANTS).iter().enumerate().filter(|(i, _)| !variants[*i].fields.is_empty()) {
                    let payload = v.node(f::VARIANT_PAYLOAD).ok_or("a payload that is not there")?;
                    let nodes: Vec<&'a Node> = match payload.kind {
                        K::PayloadNamed => payload.list(f::PAYLOAD_NAMED_FIELDS).iter().filter_map(|x| x.node(f::PAYLOAD_FIELD_TYPE)).collect(),
                        _ => payload.list(f::PAYLOAD_POSITIONAL_TYPES).iter().collect(),
                    };
                    let names: Vec<String> = variants[i].fields.iter().enumerate().map(|(k, x)| if variants[i].positional { format!("_{k}") } else { word(&x.name) }).collect();
                    let fields = cx.fields(*d, i as u32, args);
                    parts += "        struct {\n";
                    for ((x, n), field) in fields.iter().zip(&nodes).zip(names) {
                        parts += &format!("            {};\n", self.declare(x.ty, at(n), field, false, false)?);
                    }
                    parts += &format!("        }} {};\n", word(&variants[i].name));
                }
                body += &format!("    union {{\n{parts}    }} as;\n");
            }
            (_, Some(Layout::Bits(int))) => {
                let of = |signed: bool| number(match int {
                    Int::I(n) | Int::U(n) => if signed { Int::I(n) } else { Int::U(n) },
                    other => other,
                });
                for (x, n) in cx.fields(*d, 0, args).iter().zip(def.node.list(f::STRUCT_FIELDS)) {
                    let signed = matches!(&*cx.types.kind(cx.types.plain(x.ty)), TyKind::Int(i) if i.signed());
                    let field = if x.name == "_" { String::new() } else { word(&x.name) + " " };
                    body += &format!("{}    {} {field}: {};\n", comment(n, None, "    "), of(signed), self.layouts.bits(cx.types.plain(x.ty)));
                }
            }
            (kind, _) => {
                let nodes = def.node.list(if kind == DefKind::Union { f::UNION_FIELDS } else { f::STRUCT_FIELDS });
                let fields: Vec<Field> = cx.fields(*d, 0, args);
                for (x, n) in fields.iter().zip(nodes) {
                    let written = n.node(f::FIELD_TYPE).and_then(at);
                    let text = self.declare(x.ty, written, word(&x.name), false, false).map_err(|e| format!("{e}, in `{}`", cx.show(ty)))?;
                    body += &format!("{}    {text};\n", comment(n, None, "    "));
                }
            }
        }
        let size = self.layouts.of(ty).map_err(|_| "a type without a size")?.size;
        let mut marks = Vec::new();
        if layout == Some(Layout::Packed) {
            marks.push("packed".to_string());
        }
        if self.layouts.alignment(*d) > 1 {
            marks.push(format!("aligned({})", self.layouts.alignment(*d)));
        }
        let marks = if marks.is_empty() { String::new() } else { format!("__attribute__(({})) ", marks.join(", ")) };
        let word = if def.kind == DefKind::Union { "union" } else { "struct" };
        let check = format!("static_assert(sizeof({name}) == {size}, \"{name} has another size for this compiler\");");
        self.types.push(format!("{}{word} {marks}{name} {{\n{body}}};\n{check}", comment(def.node, None, "")));
        Ok(())
    }

    fn variable(&mut self, d: DefId, symbol: &str) -> Shown {
        let def = self.cx.def(d);
        let ty = self.cx.const_type(d);
        let written = def.node.node(f::STATIC_TYPE).map(|t| (t, def.module));
        let fixed = !def.node.flag(f::STATIC_MUTABLE) && !self.layouts.changes_when_shared(ty);
        let text = self.declare(ty, written, symbol.into(), fixed, false)?;
        Ok(format!("{}extern {text};", comment(def.node, None, "")))
    }

    fn function(&mut self, d: DefId, symbol: &str) -> Shown {
        let cx = self.cx;
        let (def, sig) = (cx.def(d), cx.sig(d));
        let mut params = Vec::new();
        for ((name, ty), n) in sig.names.iter().zip(&sig.ty.params).zip(def.node.list(f::FN_PARAMS)) {
            let written = n.node(f::PARAM_TYPE).map(|t| (t, def.module));
            params.push(self.declare(*ty, written, word(name), false, false)?);
        }
        let params = if params.is_empty() { "void".into() } else { params.join(", ") };
        let ret = def.node.node(f::FN_RET).map(|t| (t, def.module));
        let text = self.declare(sig.ty.ret, ret, format!("{symbol}({params})"), false, false)?;
        let never = if matches!(&*cx.types.kind(sig.ty.ret), TyKind::Never) { " __attribute__((noreturn))" } else { "" };
        let safety = def.node.text(f::FN_SAFETY).map(|s| format!("Safety: {}.", s.trim_matches('"').replace("\\\"", "\"")));
        Ok(format!("{}{text}{never};", comment(def.node, safety.as_deref(), "")))
    }
}

/// Makes the header for what some modules export. `from` says where they are from.
pub fn header(p: &Program, modules: &[&str], from: &str) -> Result<String, String> {
    let cx = &*p.cx;
    let mut m = Maker {
        cx,
        layouts: Layouts::new(cx),
        names: Names::of_types(),
        forward: Vec::new(),
        types: Vec::new(),
        started: HashSet::new(),
        typedefs: HashSet::new(),
        later: Vec::new(),
    };
    let mut exports = Vec::new();
    for d in cx.marked("export").into_iter().filter(|d| modules.contains(&cx.modules[cx.def(*d).module].path)) {
        let given = cx.attribute(d, "export").and_then(|a| a.list(f::ATTR_ARGS).first()?.text(f::ATTR_STR_VALUE));
        let symbol = given.unwrap_or("").trim_matches('"');
        let made = if cx.def(d).kind == DefKind::Static { m.variable(d, symbol) } else { m.function(d, symbol) };
        exports.push(made.map_err(|e| format!("`{}` cannot be written for C: {e}", cx.path(d)))?);
    }
    if exports.is_empty() {
        return Err("nothing is exported here; `@export(\"name\")` in front of a `pub extern \"c\" fn` does that".into());
    }
    while let Some(ty) = m.later.first().copied() {
        m.define(ty)?;
    }
    let mut out = format!("/* Made by `opc header` from {from}. What is changed here is lost when it is made again. */\n#pragma once\n\n");
    out += "#include <assert.h>\n#include <stdbool.h>\n#include <stddef.h>\n#include <stdint.h>\n\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n";
    if !m.forward.is_empty() {
        out += &format!("\n{}\n", m.forward.join("\n"));
    }
    out += &m.types.iter().chain(&exports).map(|t| format!("\n{t}\n")).collect::<String>();
    Ok(out + "\n#ifdef __cplusplus\n}\n#endif\n")
}
