//! What can come where the cursor is.

use opoka_syntax::names::PRELUDE;
use opoka_syntax::print::print_fragment;
use opoka_tree::{field as f, hash, Span};
use opoka_types::cx::{Cx, DefKind, Res};
use opoka_types::ty::{Arg, DefId, TraitRef, Ty, TyKind};
use opoka_types::Program;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Choice {
    pub name: String,
    /// The number that the Language Server Protocol has for its kind.
    pub kind: u32,
    pub detail: String,
    pub about: String,
}

pub const METHOD: u32 = 2;
pub const FUNCTION: u32 = 3;
pub const FIELD: u32 = 5;
pub const VARIABLE: u32 = 6;
pub const CLASS: u32 = 7;
pub const INTERFACE: u32 = 8;
pub const MODULE: u32 = 9;
pub const ENUM: u32 = 13;
pub const KEYWORD: u32 = 14;
pub const VARIANT: u32 = 20;
pub const CONSTANT: u32 = 21;
pub const STRUCT: u32 = 22;

/// Where the cursor is.
#[derive(Debug, PartialEq, Eq)]
pub enum Place {
    /// Behind a dot: the text before it, from where its expression starts.
    Member { start: usize, end: usize },
    /// In an import, behind these names.
    Import(Vec<String>),
    /// A name that stands alone.
    Name,
    /// In a comment or a text.
    Nowhere,
}

/// Finds out what is asked for, and gives a text that can be checked: the unfinished word is left out.
pub fn place(text: &str, offset: usize) -> (Place, String) {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let start = text[..offset].rfind(|c| !is_word(c)).map_or(0, |i| i + 1);
    let end = text[offset..].find(|c| !is_word(c)).map_or(text.len(), |i| i + offset);
    let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let line = &text[line_start..start];
    let without = |from: usize| {
        // What is left has to be a statement, if the line ends here.
        let rest = text[end..].lines().next().unwrap_or("").trim();
        let tail = if rest.is_empty() && !text[..from].trim_end().ends_with([';', '{', '}']) { ";" } else { "" };
        format!("{}{tail}{}", &text[..from], &text[end..])
    };
    if line.contains("//") || line.matches('"').count() % 2 == 1 && !line.contains('{') {
        return (Place::Nowhere, text.to_string());
    }
    let words = line.trim_start().trim_start_matches("pub ").trim_start_matches("internal ");
    if let Some(path) = words.strip_prefix("use ") {
        let line_end = text[end..].find('\n').map_or(text.len(), |i| i + end);
        return (Place::Import(path.split('.').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect()), format!("{}{}", &text[..line_start], &text[line_end..]));
    }
    let before = text[..start].trim_end();
    if before.ends_with('.') && !before.ends_with("..") {
        let to = before.len() - 1;
        return match receiver(&text[..to]) {
            Some(from) => (Place::Member { start: from, end: text[..to].trim_end().len() }, without(to)),
            None => (Place::Nowhere, text.to_string()),
        };
    }
    (Place::Name, without(start))
}

/// Where the expression starts that a text ends with: names, calls and indices with dots between them.
fn receiver(text: &str) -> Option<usize> {
    let b = text.as_bytes();
    let mut i = text.trim_end().len();
    loop {
        // One part, with its brackets behind it.
        while i > 0 && matches!(b[i - 1], b')' | b']') {
            let mut depth = 0;
            while i > 0 {
                i -= 1;
                match b[i] {
                    b')' | b']' => depth += 1,
                    b'(' | b'[' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    break;
                }
            }
            if depth != 0 {
                return None;
            }
        }
        if i > 0 && b[i - 1] == b'"' {
            i = text[..i - 1].rfind('"')?;
        }
        while i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_') {
            i -= 1;
        }
        let before = text[..i].trim_end();
        if before.ends_with('.') && !before.ends_with("..") {
            i = before[..before.len() - 1].trim_end().len();
        } else {
            return (i < text.trim_end().len()).then_some(i);
        }
    }
}

fn of(cx: &Cx, d: DefId, kind: u32) -> Choice {
    let def = cx.def(d);
    let mut n = hash::interface_form(def.node);
    let about: Vec<String> = n.trivia.leading.iter().flat_map(|c| c.lines()).filter_map(|l| l.trim_start().strip_prefix("///")).map(|l| l.trim().to_string()).collect();
    n.trivia = Default::default();
    Choice { name: def.name.to_string(), kind, detail: print_fragment(&n).trim().trim_end_matches(';').to_string(), about: about.join("\n") }
}

fn kind_of(cx: &Cx, d: DefId) -> u32 {
    match cx.def(d).kind {
        DefKind::Fn => FUNCTION,
        DefKind::Struct | DefKind::Union => STRUCT,
        DefKind::Enum => ENUM,
        DefKind::Trait => INTERFACE,
        DefKind::Const | DefKind::Static => CONSTANT,
        _ => CLASS,
    }
}

/// What comes behind the dot after an expression, or after the path of a module or a type.
pub fn members(p: &Program, module: &str, start: usize, end: usize) -> Vec<Choice> {
    let cx = &p.cx;
    let Some(m) = cx.modules.iter().position(|s| s.path == module) else { return Vec::new() };
    let text = cx.modules[m].text;
    let mut out = Vec::new();
    // The type of the expression that stands there.
    cx.wanted.set(Some((m, Span { start: start as u32, end: end as u32 })));
    let around = |d: &DefId| cx.def(*d).module == m && !cx.def(*d).derived && cx.def(*d).node.span.start as usize <= start && end <= cx.def(*d).node.span.end as usize;
    cx.all().filter(around).for_each(|d| drop(p.body(d)));
    if let Some((t, d)) = cx.seen.get() {
        of_value(cx, t, d, m, &mut out);
    } else {
        let path = text.get(start..end).unwrap_or("");
        // `Vec[u32]` is `Vec` here.
        let plain: String = path.split('[').next().unwrap_or("").chars().filter(|c| !c.is_whitespace()).collect();
        let words: Vec<&str> = plain.split('.').collect();
        match cx.resolve(m, &words) {
            Some((res, used)) if used == words.len() => of_path(cx, res, m, &mut out),
            _ => {}
        }
    }
    finish(out)
}

fn finish(mut out: Vec<Choice>) -> Vec<Choice> {
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

fn of_value(cx: &Cx, t: Ty, d: DefId, m: usize, out: &mut Vec<Choice>) {
    let env = cx.preds(d);
    let mut t = cx.types.plain(t);
    let mut names = cx.method_names();
    names.sort();
    // Through borrows and boxes, as a call of a method goes.
    for _ in 0..6 {
        if let TyKind::Adt(d, args) = &*cx.types.kind(t)
            && matches!(cx.def(*d).kind, DefKind::Struct | DefKind::Union)
        {
            let own = cx.def(*d).module;
            out.extend(cx.fields(*d, 0, args).iter().filter(|x| cx.sees_field(x, own, m)).map(|x| Choice { name: x.name.clone(), kind: FIELD, detail: format!("{}: {}", x.name, cx.show(x.ty)), about: String::new() }));
        }
        let takes = |x: DefId| cx.def(x).kind == DefKind::Fn && cx.sig(x).receiver.is_some() && cx.visible(x, m);
        out.extend(names.iter().filter_map(|n| cx.inherent(t, n)).filter(|x| takes(x.0)).map(|x| of(cx, x.0, METHOD)));
        out.extend(opoka_types::methods_of(cx, t).into_iter().map(|(name, detail)| Choice { name, kind: METHOD, detail, about: String::new() }));
        // Methods of the traits that the module can use here.
        for r in cx.all().filter(|r| cx.def(*r).kind == DefKind::Trait && cx.in_scope(*r, m)) {
            let g = cx.generics(r);
            if g.identity(&cx.types).len() == 1 && cx.prove(&TraitRef { def: r, args: vec![Arg::Ty(t)] }, &env).is_some() {
                out.extend(cx.def(r).members.iter().copied().filter(|x| cx.def(*x).kind == DefKind::Fn && cx.sig(*x).receiver.is_some()).map(|x| of(cx, x, METHOD)));
            }
        }
        t = match &*cx.types.kind(t) {
            TyKind::Ref(x) | TyKind::RefMut(x) => cx.types.plain(*x),
            TyKind::Adt(d, args) if ["Box", "Rc", "Arc"].contains(&cx.def(*d).name) && cx.modules[cx.def(*d).module].library => match args.first().and_then(Arg::ty) {
                Some(x) => cx.types.plain(x),
                None => break,
            },
            _ => break,
        };
    }
}

fn of_path(cx: &Cx, res: Res, m: usize, out: &mut Vec<Choice>) {
    match res {
        Res::Module(x) => {
            let path = cx.modules[x].path;
            out.extend(cx.all().filter(|d| cx.def(*d).module == x && cx.def(*d).parent.is_none() && !cx.def(*d).name.is_empty() && cx.visible(*d, m)).map(|d| of(cx, d, kind_of(cx, d))));
            out.extend(below(cx, path));
        }
        Res::Def(d) => {
            let def = cx.def(d);
            if def.kind == DefKind::Enum {
                out.extend(def.node.list(f::ENUM_VARIANTS).iter().filter_map(|v| {
                    let mut v = v.clone();
                    v.trivia = Default::default();
                    Some(Choice { name: v.text(f::VARIANT_NAME)?.to_string(), kind: VARIANT, detail: print_fragment(&v).trim().trim_end_matches(',').to_string(), about: String::new() })
                }));
            }
            let own = |i: DefId| matches!(&*cx.types.kind(cx.header(i).self_ty), TyKind::Adt(x, _) if *x == d);
            let free = |x: &DefId| cx.def(*x).kind != DefKind::Fn || cx.sig(*x).receiver.is_none();
            for i in cx.all().filter(|i| cx.def(*i).kind == DefKind::Impl && !cx.def(*i).derived && own(*i)) {
                out.extend(cx.def(i).members.iter().copied().filter(|x| free(x) && (cx.header(i).trait_ref.is_some() || cx.visible(*x, m))).map(|x| of(cx, x, kind_of(cx, x))));
            }
            if def.kind == DefKind::Trait {
                out.extend(def.members.iter().copied().map(|x| of(cx, x, kind_of(cx, x))));
            }
        }
        Res::Prim(t) => {
            let whole = matches!(&*cx.types.kind(t), TyKind::Int(_));
            for name in ["from", "try_from", "truncate", "saturate", "try_truncate", "MIN", "MAX", "BITS"].iter().filter(|_| whole) {
                out.push(Choice { name: name.to_string(), kind: if name.starts_with(char::is_uppercase) { CONSTANT } else { FUNCTION }, detail: format!("{}.{name}", cx.show(t)), about: String::new() });
            }
        }
        Res::Trap | Res::Assert => {}
    }
}

/// The modules right below a path. The empty path has the packages.
fn below(cx: &Cx, path: &str) -> Vec<Choice> {
    let mut names: Vec<&str> = cx.modules.iter().filter_map(|m| if path.is_empty() { Some(m.path) } else { m.path.strip_prefix(path)?.strip_prefix('.') }).filter_map(|r| r.split('.').next()).collect();
    names.extend(opoka_library::MODULES.iter().filter_map(|m| if path.is_empty() { Some(m.0) } else { m.0.strip_prefix(path)?.strip_prefix('.') }).filter_map(|r| r.split('.').next()));
    names.sort();
    names.dedup();
    names.into_iter().map(|n| Choice { name: n.to_string(), kind: MODULE, detail: format!("module {path}{}{n}", if path.is_empty() { "" } else { "." }), about: String::new() }).collect()
}

/// What an import can name behind a path.
pub fn imports(p: &Program, module: &str, path: &[String]) -> Vec<Choice> {
    let cx = &p.cx;
    let full = path.join(".");
    let mut out = below(cx, &full);
    let from = cx.modules.iter().position(|s| s.path == module).unwrap_or(0);
    if let Some(x) = cx.modules.iter().position(|s| s.path == full) {
        out.extend(cx.all().filter(|d| cx.def(*d).module == x && cx.def(*d).parent.is_none() && !cx.def(*d).name.is_empty() && cx.visible(*d, from)).map(|d| of(cx, d, kind_of(cx, d))));
    }
    finish(out)
}

const WORDS: &[&str] = &[
    "and", "as", "await", "break", "catch", "const", "continue", "defer", "effects", "else", "enum", "extern", "fail", "fails", "false", "fn", "for", "if", "impl", "in", "internal", "is", "let", "loop", "match", "mut", "not", "or",
    "orelse", "pub", "return", "static", "struct", "todo", "trait", "true", "try", "type", "unsafe", "use", "var", "while",
];

/// The names that can stand alone at a place: variables, what the module has and imports, and the prelude.
pub fn names(p: &Program, module: &str, offset: usize) -> Vec<Choice> {
    let cx = &p.cx;
    let Some(m) = cx.modules.iter().position(|s| s.path == module) else { return Vec::new() };
    let mut out = Vec::new();
    for d in cx.all().filter(|d| cx.def(*d).module == m && !cx.def(*d).derived && cx.def(*d).node.span.start as usize <= offset && offset <= cx.def(*d).node.span.end as usize) {
        let Some(b) = p.body(d) else { continue };
        out.extend(b.locals.iter().filter(|l| !l.name.is_empty() && l.span.end as usize <= offset).map(|l| Choice { name: l.name.clone(), kind: VARIABLE, detail: format!("{}: {}", l.name, cx.show(l.ty)), about: String::new() }));
    }
    out.extend(cx.all().filter(|d| cx.def(*d).module == m && cx.def(*d).parent.is_none() && !cx.def(*d).name.is_empty()).map(|d| of(cx, d, kind_of(cx, d))));
    for n in cx.modules[m].tree.list(f::FILE_ITEMS).iter().filter(|n| n.kind == opoka_tree::Kind::Use) {
        let path: Vec<&str> = n.texts(f::USE_PATH).iter().map(String::as_str).collect();
        let name = n.text(f::USE_ALIAS).or(path.last().copied()).unwrap_or("").to_string();
        match cx.follow(&path, m) {
            Some((Res::Def(d), _)) => out.push(Choice { name, ..of(cx, d, kind_of(cx, d)) }),
            Some((Res::Module(_), _)) => out.push(Choice { name, kind: MODULE, detail: format!("module {}", path.join(".")), about: String::new() }),
            _ => {}
        }
    }
    let mut out = finish(out);
    let known = |out: &[Choice], n: &str| out.iter().any(|c| c.name == n);
    for n in PRELUDE.iter().chain(&["Box", "String", "Vec"]) {
        if !known(&out, n) {
            out.push(cx.lang(n).map_or_else(|| Choice { name: n.to_string(), kind: FUNCTION, detail: String::new(), about: String::new() }, |d| Choice { name: n.to_string(), ..of(cx, d, kind_of(cx, d)) }));
        }
    }
    out.extend(["bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32", "f64"].map(|n| Choice { name: n.into(), kind: CLASS, detail: String::new(), about: String::new() }));
    out.extend(WORDS.iter().map(|n| Choice { name: n.to_string(), kind: KEYWORD, detail: String::new(), about: String::new() }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> (Place, String) {
        let offset = text.find('^').unwrap();
        place(&text.replace('^', ""), offset)
    }

    #[test]
    fn places_are_recognised() {
        let (p, t) = at("fn f() {\n    let a = v.span().ge^\n}\n");
        assert_eq!((p, t.as_str()), (Place::Member { start: 21, end: 29 }, "fn f() {\n    let a = v.span();\n}\n"));
        assert_eq!(at("fn f() {\n    g(a.^);\n}").0, Place::Member { start: 15, end: 16 });
        assert_eq!(at("use core.nu^\n").0, Place::Import(vec!["core".into()]));
        assert_eq!(at("fn f() {\n    pri^\n}").0, Place::Name);
        assert_eq!(at("// a.^").0, Place::Nowhere);
        assert_eq!(at("let a: str = \"x.^\";").0, Place::Nowhere);
        assert_eq!(at("for i in 0..^").0, Place::Name);
        assert_eq!(receiver("x + a.b(c, [1])[2]"), Some(4));
    }
}
