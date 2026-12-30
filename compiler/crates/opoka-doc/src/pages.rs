//! The pages: one for each module, a first one that lists them, and a search that needs no server.

use crate::markdown::{escape, html};
use crate::{Item, Module};
use opoka_syntax::lexer::lex_all;
use std::collections::BTreeMap;

/// Where each address is described.
struct Places(BTreeMap<String, String>);

impl Places {
    fn new(modules: &[Module]) -> Places {
        let mut all = BTreeMap::new();
        for m in modules {
            all.insert(m.path.clone(), format!("{}.html", m.path));
            for i in &m.items {
                for x in std::iter::once(i).chain(&i.members) {
                    all.entry(x.path.clone()).or_insert_with(|| place(m, i, x));
                }
            }
        }
        // What a module offers from another one has two addresses.
        for m in modules {
            for o in &m.offers {
                let new = format!("{}.{}", m.path, o.rsplit('.').next().unwrap_or(o));
                if let Some(to) = all.get(o).cloned() {
                    all.entry(new).or_insert(to);
                }
            }
        }
        Places(all)
    }

    /// Where a name leads that stands in a module, inside of a type if there is one.
    fn of(&self, m: &Module, around: Option<&Item>, name: &str) -> Option<String> {
        let name = name.trim_end_matches("()").split(['[', '(']).next()?;
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.') {
            return None;
        }
        let (first, rest) = name.split_once('.').map_or((name, String::new()), |(a, b)| (a, format!(".{b}")));
        let imported = m.imports.iter().find(|i| i.0 == first).map(|i| format!("{}{rest}", i.1));
        let inside = around.map(|i| format!("{}.{name}", i.path));
        [inside, Some(format!("{}.{name}", m.path)), imported, Some(name.to_string())]
            .into_iter()
            .flatten()
            .find_map(|p| self.0.get(&p).cloned())
            .or_else(|| prelude(name).and_then(|p| self.0.get(p).cloned()))
    }
}

/// Where the names of the prelude come from that programs use most.
fn prelude(name: &str) -> Option<&'static str> {
    Some(match name {
        "Vec" => "alloc.vec.Vec",
        "String" => "alloc.string.String",
        "Box" => "alloc.boxed.Box",
        "Option" => "core.option.Option",
        "Result" => "core.result.Result",
        "Span" => "core.span.Span",
        "SpanMut" => "core.span.SpanMut",
        "Clone" => "core.clone.Clone",
        "Copy" => "core.marker.Copy",
        "Eq" => "core.cmp.Eq",
        "Ord" => "core.cmp.Ord",
        "PartialEq" => "core.cmp.PartialEq",
        "PartialOrd" => "core.cmp.PartialOrd",
        "Hash" => "core.hash.Hash",
        "Default" => "core.default.Default",
        "Drop" => "core.ops.Drop",
        "Iterator" => "core.iter.Iterator",
        "Format" => "core.fmt.Format",
        _ => return None,
    })
}

fn anchor(m: &Module, i: &Item) -> String {
    i.path.strip_prefix(m.path.as_str()).map_or(i.path.as_str(), |s| s.trim_start_matches('.')).to_string()
}

/// Where something is described that is `i` or a member of it. What a trait only declares has no entry of its own.
fn place(m: &Module, i: &Item, x: &Item) -> String {
    let x = if i.kind == "trait" && x.about.is_empty() { i } else { x };
    format!("{}.html#{}", m.path, anchor(m, x))
}

/// A program with its words marked, and links from names to what they are.
fn code(text: &str, link: &dyn Fn(&str) -> Option<String>) -> String {
    let (lexed, _) = lex_all(text);
    let mut parts: Vec<(usize, usize, String)> = Vec::new();
    for t in &lexed.tokens {
        let (start, end) = (t.start, t.end);
        let Some(word) = text.get(start..end).filter(|w| !w.is_empty()) else { continue };
        let kind = t.kind_name();
        let shown = match word.as_bytes()[0] {
            b'"' | b'\'' => format!("<i class=\"s\">{}</i>", escape(word)),
            b'0'..=b'9' => format!("<i class=\"n\">{word}</i>"),
            _ if kind == word && word.bytes().all(|b| b.is_ascii_lowercase()) => format!("<b>{word}</b>"),
            b if b.is_ascii_uppercase() || b.is_ascii_lowercase() => match link(word) {
                Some(to) => format!("<a href=\"{}\">{word}</a>", escape(&to)),
                None => continue,
            },
            _ => continue,
        };
        parts.push((start, end, shown));
    }
    parts.extend(lexed.comments.iter().filter_map(|c| Some((c.start, c.start + c.text.len(), format!("<i class=\"c\">{}</i>", escape(text.get(c.start..c.start + c.text.len())?))))));
    parts.sort();
    let (mut out, mut at) = (String::new(), 0);
    for (start, end, shown) in parts {
        if start < at {
            continue;
        }
        out += &escape(&text[at..start]);
        out += &shown;
        at = end;
    }
    out + &escape(&text[at..])
}

/// The first sentence of a comment.
fn first(about: &str) -> String {
    let text = about.split("\n\n").next().unwrap_or("").replace('\n', " ");
    text.split_once(". ").map_or(text.clone(), |x| format!("{}.", x.0)).trim_end_matches(':').to_string()
}

/// Every file of the documentation: its name and what is in it.
pub fn site(title: &str, modules: &[Module]) -> Vec<(String, String)> {
    let places = Places::new(modules);
    let mut out = vec![("style.css".to_string(), STYLE.to_string()), ("search.js".to_string(), search(modules))];
    let show = |m: &Module, around: Option<&Item>, text: &str| {
        let link = |name: &str| places.of(m, around, name);
        html(text, &link, &|c| code(c, &link))
    };
    let mut rows = String::new();
    for m in modules {
        rows += &format!("<tr><td><a href=\"{0}.html\"><code>{0}</code></a></td><td>{1}</td></tr>\n", m.path, unwrapped(&show(m, None, &first(&m.about))));
    }
    out.push(("index.html".to_string(), page(title, title, modules, "", &format!("<h1>{}</h1>\n<table class=\"list\">\n{rows}</table>\n", escape(title)))));
    for m in modules {
        let mut body = format!("<h1><small>module</small> {}</h1>\n{}", m.path, show(m, None, &m.about));
        if !m.offers.is_empty() {
            let list: Vec<String> = m.offers.iter().map(|o| unwrapped(&show(m, None, &format!("`{o}`")))).collect();
            body += &format!("<p class=\"also\">Also offers {}.</p>\n", list.join(", "));
        }
        for (kinds, heading) in [(&["struct", "enum", "union", "type", "methods of"][..], "Types"), (&["trait"], "Traits"), (&["function"], "Functions"), (&["constant", "static", "declaration"], "Values")] {
            let chosen: Vec<&Item> = m.items.iter().filter(|i| kinds.contains(&i.kind)).collect();
            if chosen.is_empty() {
                continue;
            }
            body += &format!("<h2>{heading}</h2>\n");
            for i in chosen {
                body += &entry(m, i, None, &places, &show);
            }
        }
        out.push((format!("{}.html", m.path), page(&m.path, title, modules, &m.path, &body)));
    }
    out
}

/// One paragraph without its marks, for the cell of a table.
fn unwrapped(html: &str) -> String {
    html.trim().trim_start_matches("<p>").trim_end_matches("</p>").to_string()
}

type Show<'s> = &'s dyn Fn(&Module, Option<&Item>, &str) -> String;

fn entry(m: &Module, i: &Item, around: Option<&Item>, places: &Places, show: Show) -> String {
    let id = anchor(m, i);
    let link = |name: &str| places.of(m, Some(i), name).filter(|to| !to.ends_with(&format!("#{id}"))).or_else(|| around.and_then(|a| places.of(m, Some(a), name)).filter(|to| !to.ends_with(&format!("#{id}"))));
    let tag = if around.is_some() { "h4" } else { "h3" };
    let mut out = format!("<section id=\"{0}\">\n<{tag}><a href=\"#{0}\">{1}</a> <small>{2}</small></{tag}>\n", escape(&id), escape(&i.name), i.kind);
    if !i.signature.is_empty() {
        out += &format!("<pre class=\"is\"><code>{}</code></pre>\n", code(&i.signature, &link));
    }
    out += &show(m, Some(around.unwrap_or(i)), &i.about);
    if !i.implements.is_empty() {
        let list: Vec<String> = i.implements.iter().map(|t| format!("<code>{}</code>", code(t, &link))).collect();
        out += &format!("<p class=\"also\">Implements {}.</p>\n", list.join(", "));
    }
    // The members of a trait stand in its declaration. They are repeated only if something is said about them.
    for x in i.members.iter().filter(|x| i.kind != "trait" || !x.about.is_empty()) {
        out += &entry(m, x, Some(i), places, show);
    }
    out + "</section>\n"
}

/// The list of all names for the search. It is a script, so that it works on pages that lie in a folder.
fn search(modules: &[Module]) -> String {
    let mut all = Vec::new();
    for m in modules {
        all.push(serde_json::json!([m.path, "module", format!("{}.html", m.path), first(&m.about)]));
        for i in &m.items {
            for x in std::iter::once(i).chain(&i.members) {
                all.push(serde_json::json!([x.path, x.kind, place(m, i, x), first(&x.about)]));
            }
        }
    }
    format!("const ALL = {};\n{SEARCH}", serde_json::Value::from(all).to_string().replace("</", "<\\/"))
}

fn page(title: &str, site: &str, modules: &[Module], here: &str, body: &str) -> String {
    let list: String = modules.iter().map(|m| format!("<li><a href=\"{0}.html\"{1}>{0}</a></li>\n", m.path, if m.path == here { " aria-current=\"page\"" } else { "" })).collect();
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<link rel=\"stylesheet\" href=\"style.css\">\n</head>\n<body>\n<nav>\n<a class=\"home\" href=\"index.html\">{}</a>\n<input type=\"search\" placeholder=\"Search\" aria-label=\"Search\">\n<ol class=\"found\" hidden></ol>\n<ul>\n{list}</ul>\n</nav>\n<main>\n{body}</main>\n<script src=\"search.js\"></script>\n</body>\n</html>\n",
        escape(title),
        escape(site)
    )
}

const STYLE: &str = include_str!("style.css");
const SEARCH: &str = include_str!("search.js");
