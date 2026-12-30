//! What the declarations of a module show: which of them nothing uses, and what they do not say.

use crate::Found;
use opoka_diag::{Fix, Grade, Replacement};
use opoka_syntax::names::uses;
use opoka_tree::{field as f, Kind as K, Node, Span};
use std::collections::{BTreeMap, BTreeSet};

pub fn check(found: &Found, chosen: &[bool]) {
    for (m, s) in found.cx.modules.iter().enumerate().filter(|x| chosen[x.0]) {
        // What is left out for this machine uses something too, so this looks at the whole file.
        if let Ok(file) = opoka_syntax::module(s.text) {
            unused(found, m, file.list(f::FILE_ITEMS));
        }
        for n in s.tree.list(f::FILE_ITEMS) {
            walk(found, m, n);
        }
    }
}

fn name_of(n: &Node) -> &str {
    n.kind.info().fields.iter().position(|x| x.name == "name").and_then(|i| n.text(i)).unwrap_or("")
}
fn visibility(n: &Node) -> Option<&str> {
    n.kind.info().fields.iter().position(|x| x.name == "vis").and_then(|i| n.word(i))
}
fn attributes(n: &Node) -> &[Node] {
    if n.kind.info().fields.first().is_some_and(|x| x.name == "attrs") { n.list(0) } else { &[] }
}
fn has(n: &Node, names: &[&str]) -> bool {
    attributes(n).iter().any(|a| names.contains(&a.text(f::ATTR_NAME).unwrap_or("")))
}

/// Imports and private declarations that nothing leads to. What another module can see is used for all that is
/// known here, and so is what somebody else calls: `main`, tests, exports and entry points.
fn unused(found: &Found, m: usize, items: &[Node]) {
    let module = &found.cx.modules[m];
    let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, n) in items.iter().enumerate() {
        let name = if n.kind == K::Use { n.text(f::USE_ALIAS).or(n.texts(f::USE_PATH).last().map(String::as_str)).unwrap_or("") } else { name_of(n) };
        if !name.is_empty() {
            by_name.entry(name).or_default().push(i);
        }
        if n.kind == K::ExternBlock {
            n.list(f::EXTERN_BLOCK_MEMBERS).iter().for_each(|x| by_name.entry(name_of(x)).or_default().push(i));
        }
    }
    // What each item names, and which methods it calls. What `@derive` writes belongs to the type.
    let whole: Vec<_> = items.iter().map(|n| uses(n, None)).collect();
    let named = |i: usize| whole[i].names.iter().filter_map(|u| by_name.get(u.path[0].as_str())).flatten().copied().filter(move |x| *x != i);
    let mut seen = vec![false; items.len()];
    let mut open: Vec<usize> = Vec::new();
    // An implementation counts as soon as its type does. For a type from elsewhere, it always does.
    let target = |n: &Node| {
        let t = n.node(f::IMPL_TARGET)?;
        by_name.get(t.list(f::TYPE_PATH_SEGMENTS).first().filter(|_| t.kind == K::TypePath)?.text(f::SEGMENT_NAME)?)?.first().copied()
    };
    for (i, n) in items.iter().enumerate() {
        let root = match n.kind {
            K::Use => visibility(n).is_some(),
            K::Impl => target(n).is_none_or(|t| items[t].kind == K::Use),
            K::Error => true,
            _ => visibility(n).is_some() || name_of(n) == "main" || has(n, &["test", "bench", "export", "entry", "trap_handler", "global_allocator", "interrupt", "section", "allow"]),
        };
        if root {
            seen[i] = true;
            open.push(i);
        }
    }
    while let Some(i) = open.pop() {
        let own = items.iter().enumerate().filter(|(_, n)| n.kind == K::Impl && target(n) == Some(i)).map(|x| x.0);
        for x in named(i).chain(own).collect::<Vec<_>>() {
            if !std::mem::replace(&mut seen[x], true) {
                open.push(x);
            }
        }
    }
    // The methods of an imported trait are called without its name, on a value or on a type.
    let called: BTreeSet<&str> = whole.iter().flat_map(|u| u.members.iter().chain(u.names.iter().flat_map(|p| &p.path[1..])).map(String::as_str)).collect();
    for (i, n) in items.iter().enumerate().filter(|(i, _)| !seen[*i]) {
        match n.kind {
            K::Use => {
                let path: Vec<&str> = n.texts(f::USE_PATH).iter().map(String::as_str).collect();
                let is_trait = found.cx.follow(&path, m).is_some_and(|(r, _)| {
                    let opoka_types::cx::Res::Def(d) = r else { return false };
                    let def = found.cx.def(d);
                    def.kind == opoka_types::cx::DefKind::Trait && def.members.iter().any(|x| called.contains(found.cx.def(*x).name))
                });
                // An import that only something unused needs goes when that goes.
                let needed = (0..items.len()).any(|j| j != i && named(j).any(|x| x == i));
                if !is_trait && !needed {
                    found.say("LNT-1", m, n.span, format!("nothing uses the import `{}`", path.join(".")), None, Some(without_line(module.text, n.span)));
                }
            }
            K::ExternBlock => {}
            K::Impl => {}
            _ => {
                let what = if n.kind == K::Fn { "function".into() } else { n.kind.name().replace('_', " ") };
                found.say("LNT-4", m, name_span(found, m, n), format!("nothing uses the {what} `{}`", name_of(n)), Some("remove it, or make it `pub` or `internal` if it is for others"), None);
            }
        }
    }
    // Private methods.
    for n in items.iter().filter(|n| n.kind == K::Impl && n.node(f::IMPL_TRAIT).is_none()) {
        for x in n.list(f::IMPL_MEMBERS).iter().filter(|x| x.kind == K::Fn && visibility(x).is_none() && !has(x, &["export", "test", "bench", "allow"])) {
            let name = name_of(x);
            if !called.contains(name) && target(n).is_none_or(|t| seen[t]) {
                found.say("LNT-4", m, name_span(found, m, x), format!("nothing calls the method `{name}`"), Some("remove it, or make it `pub` or `internal` if it is for others"), None);
            }
        }
    }
}

/// Where the name of a declaration is.
fn name_span(found: &Found, m: usize, n: &Node) -> Span {
    opoka_syntax::decl::name_span(found.cx.modules[m].text, n)
}

fn without_line(text: &str, at: Span) -> Fix {
    let end = at.end as usize;
    let end = if text[end..].starts_with('\n') { end + 1 } else { end };
    Fix { title: "remove it".into(), grade: Grade::Auto, replace: vec![Replacement { start: at.start as usize, end, text: String::new() }] }
}

/// What single nodes show.
fn walk(found: &Found, m: usize, n: &Node) {
    let doc = || !n.trivia.leading.is_empty();
    if found.on("LNT-19") && visibility(n) == Some("pub") && n.kind != K::Use && !doc() && !name_of(n).is_empty() {
        found.say("LNT-19", m, name_span(found, m, n), format!("`{}` is for others, and no comment says what it is", name_of(n)), Some("write `/// ..` above it"), None);
    }
    let reason = match n.kind {
        K::UnsafeBlock => n.text(f::UNSAFE_BLOCK_REASON),
        K::Impl => n.text(f::IMPL_UNSAFE_REASON),
        _ => None,
    };
    if let Some(r) = reason {
        let words: Vec<&str> = r.trim_matches('"').split_whitespace().collect();
        if words.len() < 3 {
            let at = Span { start: n.span.start, end: n.span.start + "unsafe".len() as u32 };
            found.say("LNT-15", m, at, format!("{r} does not say why this is sound"), Some("say what makes sure that the rules hold which the compiler cannot check here, such as `\"i is less than the length, which the loop checks\"`"), None);
        }
    }
    match n.kind {
        K::Todo => found.say("LNT-16", m, n.span, "this is still open", None, None),
        K::While if n.node(f::WHILE_COND).is_some_and(|c| c.kind == K::LitBool && c.flag(f::LIT_BOOL_VALUE)) => {
            let (cond, body) = (n.node(f::WHILE_COND).expect("just seen").span, n.node(f::WHILE_BODY).map_or(n.span, |b| b.span));
            let text = found.text(m, Span { start: n.span.start, end: cond.start });
            let start = n.span.start as usize + text.rfind("while").unwrap_or(0);
            let fix = Fix { title: "write `loop`".into(), grade: Grade::Auto, replace: vec![Replacement { start, end: body.start as usize, text: "loop ".into() }] };
            found.say("LNT-8", m, Span { start: start as u32, end: cond.end }, "a loop without a condition is written `loop`", None, Some(fix));
        }
        K::Binary if matches!(n.word(f::BINARY_OP), Some("eq" | "ne")) => {
            let (Some(a), Some(b)) = (n.node(f::BINARY_LHS), n.node(f::BINARY_RHS)) else { return };
            let (value, literal) = if b.kind == K::LitBool { (a, b) } else { (b, a) };
            if literal.kind == K::LitBool && value.kind != K::LitBool {
                let yes = literal.flag(f::LIT_BOOL_VALUE) == (n.word(f::BINARY_OP) == Some("eq"));
                let text = found.text(m, value.span);
                let simple = matches!(value.kind, K::Name | K::Dot | K::Call | K::Index);
                let new = match (yes, simple) {
                    (true, _) => text.to_string(),
                    (false, true) => format!("not {text}"),
                    (false, false) => format!("not ({text})"),
                };
                let grade = if simple { Grade::Auto } else { Grade::Review };
                let fix = Fix { title: format!("write `{}`", if new.len() < 60 { &new } else { "the value itself" }), grade, replace: vec![Replacement { start: n.span.start as usize, end: n.span.end as usize, text: new.clone() }] };
                found.say("LNT-8", m, n.span, "a `bool` says this by itself", None, Some(fix));
            }
        }
        K::Catch if n.text(f::CATCH_BINDER) == Some("_") => {
            let empty = n.node(f::CATCH_HANDLER).is_some_and(|h| h.kind == K::Block && h.list(f::BLOCK_STMTS).is_empty() && h.trivia.end.is_empty());
            if empty {
                found.say("LNT-9", m, n.span, "a failure here is forgotten without a word", Some("say what happens then, or write a comment into the block that says why nothing has to"), None);
            }
        }
        K::If => {
            let same = match (n.node(f::IF_THEN), n.node(f::IF_ELSE)) {
                (Some(a), Some(b)) => b.kind == K::Block && !a.list(f::BLOCK_STMTS).is_empty() && opoka_syntax::print::print_flat(a) == opoka_syntax::print::print_flat(b),
                _ => false,
            };
            if same {
                found.say("LNT-12", m, n.node(f::IF_COND).map_or(n.span, |c| c.span), "both ways do the same", Some("one of them was most likely meant to be different"), None);
            }
        }
        _ => {}
    }
    n.children().for_each(|c| walk(found, m, c));
}
