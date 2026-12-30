//! Documentation of modules: what others can use of them, with the comments above it. As pages for people, as data for
//! tools and agents, and as programs that show whether the examples in the comments are right.

pub mod examples;
mod markdown;
pub mod pages;

use opoka_diag::Lines;
use opoka_syntax::print::{print_flat, print_fragment};
use opoka_tree::{field as f, Kind as K, Node, Trivia};
use serde_json::{json, Value};

/// A module to describe.
pub struct Source<'t> {
    pub path: &'t str,
    pub text: &'t str,
}

/// Something that others can use.
#[derive(Debug, Default)]
pub struct Item {
    pub kind: &'static str,
    pub name: String,
    /// Its address: `module.Name`, or `module.Type.member`.
    pub path: String,
    pub signature: String,
    /// The comment above it, as Markdown.
    pub about: String,
    pub line: usize,
    pub members: Vec<Item>,
    /// The traits that a type implements.
    pub implements: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Module {
    pub path: String,
    pub about: String,
    pub items: Vec<Item>,
    /// What it offers from other modules.
    pub offers: Vec<String>,
    /// What names of other modules stand for in it.
    pub imports: Vec<(String, String)>,
}

/// The text of comments without their marks.
fn unmarked(lines: impl Iterator<Item = String>, mark: &str) -> String {
    let lines: Vec<String> = lines.map(|l| { let l = l.trim_start().trim_start_matches(mark); l.strip_prefix(' ').unwrap_or(l).to_string() }).collect();
    lines.join("\n").trim().to_string()
}

fn about(n: &Node) -> String {
    unmarked(n.trivia.leading.iter().filter(|c| c.starts_with("///")).flat_map(|c| c.lines()).map(String::from), "///")
}

fn name(n: &Node) -> &str {
    n.kind.info().fields.iter().position(|x| x.name == "name").and_then(|i| n.text(i)).unwrap_or("")
}

fn word(k: K) -> &'static str {
    match k {
        K::Fn => "function",
        K::Struct => "struct",
        K::Enum => "enum",
        K::Union => "union",
        K::Trait => "trait",
        K::TypeAlias | K::AssocType => "type",
        K::Const => "constant",
        K::Static => "static",
        _ => "declaration",
    }
}

fn item(n: &Node, around: &str, lines: &Lines) -> Item {
    let mut bare = n.clone();
    bare.trivia = Trivia { end: std::mem::take(&mut bare.trivia.end), ..Trivia::default() };
    let path = format!("{around}.{}", name(n));
    let members = if n.kind == K::Trait { n.list(f::TRAIT_MEMBERS).iter().map(|m| item(m, &path, lines)).collect() } else { Vec::new() };
    Item {
        kind: if n.kind == K::Fn && !lines.text.is_empty() && n.params(f::FN_PARAMS).next().is_some_and(|p| p.kind == K::ParamSelf) { "method" } else { word(n.kind) },
        name: name(n).to_string(),
        path,
        signature: print_fragment(&bare).trim().to_string(),
        about: about(n),
        line: lines.position(n.span.start as usize).0,
        members,
        implements: Vec::new(),
    }
}

/// The name of the type that an implementation is for.
fn target(n: &Node) -> String {
    let text = n.node(f::IMPL_TARGET).map(print_flat).unwrap_or_default();
    let word = text.trim_start_matches('&').trim_start_matches("mut ");
    word[..word.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(word.len())].to_string()
}

/// What others can use of a module.
pub fn describe(s: &Source) -> Module {
    let file = opoka_library::public(s.text);
    let lines = Lines::new(s.text);
    let mut out = Module { path: s.path.to_string(), about: unmarked(opoka_library::about(s.text).lines().map(String::from), "//!"), ..Module::default() };
    if let Ok(whole) = opoka_syntax::module(s.text) {
        for n in whole.list(f::FILE_ITEMS).iter().filter(|n| n.kind == K::Use) {
            let path = n.texts(f::USE_PATH);
            let name = n.text(f::USE_ALIAS).or(path.last().map(String::as_str)).unwrap_or("");
            out.imports.push((name.to_string(), path.join(".")));
        }
    }
    for n in file.list(f::FILE_ITEMS) {
        match n.kind {
            K::Use => out.offers.push(n.texts(f::USE_PATH).join(".")),
            K::Impl => {}
            _ => out.items.push(item(n, s.path, &lines)),
        }
    }
    for n in file.list(f::FILE_ITEMS).iter().filter(|n| n.kind == K::Impl) {
        let of = target(n);
        let at = out.items.iter().position(|i| i.name == of);
        if let Some(t) = n.node(f::IMPL_TRAIT) {
            if let Some(i) = at {
                out.items[i].implements.push(print_flat(t));
            }
            continue;
        }
        // Methods for a type from elsewhere have a place of their own.
        let at = at.unwrap_or_else(|| {
            out.items.push(Item { kind: "methods of", name: of.clone(), path: format!("{}.{of}", s.path), line: lines.position(n.span.start as usize).0, ..Item::default() });
            out.items.len() - 1
        });
        let around = out.items[at].path.clone();
        let header = n.list(f::IMPL_GENERICS).is_empty();
        for m in n.list(f::IMPL_MEMBERS) {
            let mut i = item(m, &around, &lines);
            // Methods that only some types have say for which.
            if !header && !print_flat(n).is_empty() {
                let mut head = n.clone();
                head.set(f::IMPL_MEMBERS, opoka_tree::Value::List(Vec::new()));
                head.trivia = Trivia::default();
                let head = print_fragment(&head);
                let head = head.trim().trim_end_matches(['{', '}', '\n', ' ']).to_string();
                if head.contains(':') {
                    i.signature = format!("// {head}\n{}", i.signature);
                }
            }
            out.items[at].members.push(i);
        }
    }
    out.items.retain(|i| i.kind != "methods of" || !i.members.is_empty());
    out
}

impl Item {
    pub fn json(&self) -> Value {
        let mut v = json!({"kind": self.kind, "name": self.name, "path": self.path, "signature": self.signature, "line": self.line});
        if !self.about.is_empty() {
            v["about"] = json!(self.about);
        }
        if !self.members.is_empty() {
            v["members"] = self.members.iter().map(Item::json).collect();
        }
        if !self.implements.is_empty() {
            v["implements"] = json!(self.implements);
        }
        v
    }
}

impl Module {
    pub fn json(&self) -> Value {
        json!({"module": self.path, "about": self.about, "items": self.items.iter().map(Item::json).collect::<Vec<_>>(), "offers": self.offers})
    }
}

/// A module as text for a model: its declarations with their comments.
pub fn text(s: &Source) -> String {
    format!("module {}\n\n{}\n\n{}", s.path, opoka_library::about(s.text), opoka_syntax::print::print(&opoka_library::public(s.text))).replace("\n\n\n", "\n\n")
}
