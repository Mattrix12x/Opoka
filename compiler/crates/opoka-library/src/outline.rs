//! What a module offers, without how it does it: for whoever writes a program and has to know the names.

use crate::MODULES;
use opoka_syntax::print::{print, print_flat};
use opoka_tree::{field as f, Kind as K, Node, Trivia, Value};

/// The description of a module, and its public declarations with their comments and without bodies.
pub fn outline(path: &str) -> Option<String> {
    let text = crate::text(path)?;
    Some(format!("module {path}\n\n{}\n\n{}", about(text), print(&public(text))))
}

/// The comment at the beginning of a module.
pub fn about(text: &str) -> String {
    let about: Vec<&str> = text.lines().take_while(|l| l.starts_with("//!")).collect();
    about.join("\n")
}

/// The tree of a module with what others can use, without bodies.
pub fn public(text: &str) -> Node {
    let mut file = opoka_syntax::tree::build(&opoka_syntax::parser::parse(text), text).root;
    // Types that nobody outside can name.
    let hidden: Vec<String> = file.list(f::FILE_ITEMS).iter().filter(|n| !is_public(n)).filter_map(|n| name(n).map(String::from)).collect();
    let items = list(&mut file, f::FILE_ITEMS).into_iter().filter_map(|n| shown(n, &hidden)).collect();
    file.set(f::FILE_ITEMS, Value::List(items));
    file.trivia = Trivia::default();
    file
}

/// The modules that programs use, with their texts.
pub fn for_programs() -> impl Iterator<Item = (&'static str, &'static str)> {
    let own = |path: &str| matches!(path, "core.support" | "std.sys" | "std.socket" | "std.rt" | "crypto.field25519" | "unicode.tables" | "unicode.tables_nf");
    MODULES.iter().copied().filter(move |m| !own(m.0))
}

/// The modules that programs use, each with the first sentence about it.
pub fn list_of_modules() -> String {
    let mut out = String::from("`opc guide PATH` shows what a module has, such as `opc guide core.math`.\n\n");
    for (path, text) in for_programs() {
        let about: Vec<&str> = text.lines().take_while(|l| l.starts_with("//!")).map(|l| l[3..].trim()).take_while(|l| !l.is_empty()).collect();
        let about = about.join(" ");
        let first = about.split_once(". ").map_or(about.as_str(), |x| x.0).trim_end_matches(['.', ':']);
        out += &format!("- `{path}`: {first}\n");
    }
    out
}

/// The names of the types, functions and so on, by kind: where the name and the visibility are.
fn slots(k: K) -> Option<(usize, usize)> {
    Some(match k {
        K::Fn => (f::FN_VIS, f::FN_NAME),
        K::Struct => (f::STRUCT_VIS, f::STRUCT_NAME),
        K::Enum => (f::ENUM_VIS, f::ENUM_NAME),
        K::Union => (f::UNION_VIS, f::UNION_NAME),
        K::Trait => (f::TRAIT_VIS, f::TRAIT_NAME),
        K::TypeAlias => (f::TYPE_ALIAS_VIS, f::TYPE_ALIAS_NAME),
        K::Const => (f::CONST_VIS, f::CONST_NAME),
        K::Static => (f::STATIC_VIS, f::STATIC_NAME),
        K::Field => (f::FIELD_VIS, f::FIELD_NAME),
        _ => return None,
    })
}

fn is_public(n: &Node) -> bool {
    match n.kind {
        K::Use => n.word(f::USE_VIS) == Some("pub"),
        K::Impl => true,
        k => slots(k).is_some_and(|s| n.word(s.0) == Some("pub")),
    }
}

fn name(n: &Node) -> Option<&str> {
    n.text(slots(n.kind)?.1)
}

fn list(n: &mut Node, field: usize) -> Vec<Node> {
    match std::mem::replace(&mut n.fields[field], Value::Absent) {
        Value::List(v) => v,
        _ => Vec::new(),
    }
}

fn shown(mut n: Node, hidden: &[String]) -> Option<Node> {
    if !is_public(&n) {
        return None;
    }
    plain(&mut n);
    match n.kind {
        K::Fn => n.set(f::FN_BODY, Value::Absent),
        K::Struct => {
            let all = list(&mut n, f::STRUCT_FIELDS);
            let before = all.len();
            let fields: Vec<Node> = all.into_iter().filter(is_public).map(|mut x| (plain(&mut x), x).1).collect();
            if fields.len() < before {
                n.trivia.end.push(if fields.is_empty() { "// private fields".into() } else { "// and private fields".into() });
            }
            n.set(f::STRUCT_FIELDS, Value::List(fields));
        }
        K::Trait => {
            let members = list(&mut n, f::TRAIT_MEMBERS).into_iter().map(member).collect();
            n.set(f::TRAIT_MEMBERS, Value::List(members));
        }
        K::Impl => {
            let target = print_flat(n.node(f::IMPL_TARGET)?);
            let word = target.trim_start_matches('&').trim_start_matches("mut ");
            let word = &word[..word.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(word.len())];
            if hidden.iter().any(|h| h == word) {
                return None;
            }
            let all = list(&mut n, f::IMPL_MEMBERS);
            let of_trait = n.node(f::IMPL_TRAIT).is_some();
            let members: Vec<Node> = all.into_iter().filter(|m| !of_trait && is_public(m)).map(member).collect();
            if members.is_empty() && !of_trait {
                return None;
            }
            n.set(f::IMPL_MEMBERS, Value::List(members));
        }
        _ => {}
    }
    Some(n)
}

fn member(mut n: Node) -> Node {
    plain(&mut n);
    if n.kind == K::Fn {
        n.set(f::FN_BODY, Value::Absent);
    }
    n
}

/// Leaves only the comments that describe something.
fn plain(n: &mut Node) {
    n.trivia.leading.retain(|c| c.starts_with("///"));
    n.trivia.trailing = None;
    n.trivia.end.clear();
}
