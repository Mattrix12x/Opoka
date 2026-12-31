//! Checks one module as far as its text and tree go, and reports what it finds as diagnostics with
//! addresses (chapter 14 §3).

use crate::cfg::{select, Build};
use crate::decl::{decls, Decl};
use crate::form;
use crate::lexer::LexError;
use crate::parser::{grammar, parse, ParseError, SyntaxError};
use crate::repair;
use crate::tree::{build, BuildIssue, FragmentError};
use crate::undefined;
use opoka_diag::{sort, Diagnostic};
use opoka_tree::{Kind, Node};
use std::collections::BTreeMap;

/// A module that has been read and checked.
#[derive(Debug)]
pub struct Checked {
    /// The module's tree. An item that has an error may be an error node (REP-7).
    pub tree: Node,
    /// Sorted by position.
    pub diagnostics: Vec<Diagnostic>,
    /// The problems of structure among them, by code and message: a text that does not parse, or
    /// two declarations with one address. With these the tree does not stand for the text.
    pub structure: Vec<(&'static str, String)>,
}

impl Checked {
    pub fn is_ok(&self) -> bool {
        self.diagnostics.is_empty()
    }
}

/// Reads and checks a module for the machine that the compiler runs on.
pub fn check(module: &str, text: &str) -> Checked {
    check_for(module, text, &Build::default())
}

/// Reads and checks a module. `module` is its path, such as `geometry` or `std.io`, and `target` says which
/// of its declarations have a meaning (CMP-7).
pub fn check_for(module: &str, text: &str, target: &Build) -> Checked {
    let target = &target.of(module);
    let parsed = parse(text);
    let built = build(&parsed, text);
    let mut out: Vec<Diagnostic> = Vec::new();
    let decls = decls(module, &built.root);
    // Behind a text without an end, the rest of the declaration is read as something else than what it is.
    let mut open: Vec<(usize, Option<String>)> = Vec::new();
    let behind = |open: &[(usize, Option<String>)], at: usize, decl: &Option<String>| open.iter().any(|(from, d)| *from < at && d == decl && d.is_some());
    let reading = std::cell::Cell::new(repair::READING);
    for e in &parsed.lex_errors {
        let decl = around(&decls, e.offset).map(|x| x.path.clone());
        if behind(&open, e.offset, &decl) {
            continue;
        }
        let unfinished = matches!(e.rule, "LEX-15" | "LEX-17") && e.message.starts_with("unterminated");
        out.push(Diagnostic { fixes: repair::lexical(text, &parsed, e, &reading), ..lexical(e) });
        if unfinished {
            open.push((e.offset, decl));
        }
    }
    let effort = std::cell::Cell::new(repair::EFFORT);
    for (e, region) in parsed.syntax_errors.iter().zip(&parsed.regions) {
        // An unclosed bracket is noticed after the declaration that has it.
        let start = parsed.tokens[region.first].start;
        let decl = around(&decls, start).map(|x| x.path.clone());
        if behind(&open, e.offset, &decl) {
            continue;
        }
        out.push(Diagnostic { fixes: repair::syntax(text, &parsed, e, region, &effort), decl, ..syntax(e) });
    }
    out.extend(built.issues.iter().map(issue));
    // What this target excludes has no part in what names mean.
    let selected = select(&built.root, target);
    match &selected {
        Some(tree) => unique(&crate::decl::decls(module, tree), &mut out),
        None => unique(&decls, &mut out),
    }
    let structure = out.iter().map(|d| (d.code, d.message.clone())).collect();
    out.extend(form::check(&built.root, &parsed.tokens, target));
    out.extend(undefined::check(text, selected.as_ref().unwrap_or(&built.root)));
    for d in &mut out {
        if d.decl.is_none() {
            d.decl = around(&decls, d.start).map(|x| x.path.clone());
        }
    }
    sort(&mut out);
    Checked { tree: built.root, diagnostics: out, structure }
}

/// Gives diagnostics that later checks found the addresses of their declarations and nodes, and puts
/// them in order among those that are there.
pub fn merge(module: &str, tree: &Node, found: Vec<Diagnostic>, into: &mut Vec<Diagnostic>) {
    let decls = decls(module, tree);
    // The form of a file and the meaning of a program can break one rule at one place. What a closure does not
    // capture, the form says once for all of its variables.
    let known: Vec<_> = into.iter().map(|d| (d.code, d.start)).collect();
    let captures = known.iter().any(|k| k.0 == "SYN-37");
    for mut d in found.into_iter().filter(|d| !known.contains(&(d.code, d.start)) && !(captures && d.code == "SYN-37")) {
        if let Some(x) = around(&decls, d.start) {
            d.decl = Some(x.path.clone());
            let mut at = None;
            opoka_tree::path::walk(x.node, &mut |path, n| {
                if at.is_none() && (n.span.start as usize, n.span.end as usize) == (d.start, d.end) {
                    at = Some(path.to_string());
                }
            });
            d.node = at.filter(|p| !p.is_empty());
        }
        into.push(d);
    }
    sort(into);
}

pub fn lexical(e: &LexError) -> Diagnostic {
    let mut d = Diagnostic::error(e.rule, e.offset, e.end, e.message.clone());
    if e.rule == "LEX-15" && e.message.starts_with("unterminated") {
        d.hint("a text ends on the line on which it begins: `\\n` in it is a line break, and `asm` takes one text for each line");
    }
    d
}

pub fn syntax(e: &SyntaxError) -> Diagnostic {
    let mut d = Diagnostic::error(e.rule, e.offset, e.end, e.message.clone());
    if !e.found.is_empty() {
        d.found = Some(e.found.clone());
        d.expected = grammar().expected_labels(&e.expected);
    }
    d.hint = e.hint.clone();
    d
}

pub fn issue(i: &BuildIssue) -> Diagnostic {
    Diagnostic::error(i.rule, i.offset, i.end, i.message.clone())
}

/// The problem in a text that was to become part of a tree. Positions are in that text.
pub fn fragment(e: &FragmentError) -> Diagnostic {
    match e {
        FragmentError::Parse(ParseError::Lexical(e)) => lexical(e),
        FragmentError::Parse(ParseError::Syntax(e)) => syntax(e),
        FragmentError::Build(i) => issue(i),
    }
}

/// The innermost declaration around an offset.
fn around<'d, 't>(decls: &'d [Decl<'t>], offset: usize) -> Option<&'d Decl<'t>> {
    let holds = |d: &&Decl| {
        let s = d.node.span;
        // An error at the end of an item is still in that item.
        (s.start as usize..=s.end as usize).contains(&offset)
    };
    decls.iter().filter(holds).min_by_key(|d| d.node.span.end - d.node.span.start)
}

/// Each declaration has one DeclPath and each DeclPath one declaration (MOD-7, MOD-8, REP-9).
fn unique(decls: &[Decl], out: &mut Vec<Diagnostic>) {
    let mut seen: BTreeMap<String, Kind> = BTreeMap::new();
    let mut in_order: Vec<&Decl> = decls.iter().collect();
    in_order.sort_by_key(|d| d.node.span.start);
    for d in in_order {
        // An import brings its name into the module's own namespace.
        let key = if d.node.kind == Kind::Use { imported(&d.path) } else { d.path.clone() };
        let name = key.rsplit('.').next().unwrap_or(&key).to_string();
        let Some(first) = seen.get(&key).copied() else {
            seen.insert(key, d.node.kind);
            continue;
        };
        let (code, what) = match (d.node.kind, first) {
            (Kind::Impl, _) => ("REP-9", format!("a second impl `{key}`; put all its members in one impl")),
            (Kind::Use, Kind::Use) => ("MOD-8", format!("`{name}` is imported twice")),
            (Kind::Use, _) | (_, Kind::Use) => {
                ("MOD-8", format!("`{name}` is both imported and declared; import it under another name with `as`, or rename the declaration"))
            }
            _ => ("MOD-7", format!("`{name}` is declared twice")),
        };
        let mut e = Diagnostic::error(code, d.node.span.start as usize, d.node.span.end as usize, what);
        e.decl = Some(d.path.clone());
        out.push(e);
    }
}

/// `geometry.use.Vec` as the item name `geometry.Vec`.
fn imported(path: &str) -> String {
    path.replacen(".use.", ".", 1)
}
