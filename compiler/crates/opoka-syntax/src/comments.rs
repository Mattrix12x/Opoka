//! Attaches comments and blank lines to the tree (REP-3, CAN-3, CAN-11).
//!
//! The rules depend only on tokens and node spans, and the printer writes every comment back in
//! a place where the same rule finds it again, so printing and parsing reproduce the tree:
//!
//! 1. `//!` comments before the first item belong to the module.
//! 2. A comment on the line where an attachable node ends, with only `,` and `;` between them, is
//!    the trailing comment of the outermost such node.
//! 3. Otherwise a comment leads the outermost attachable node that starts at the next token.
//! 4. Otherwise, if the next token is the closing brace of a block, a match or a body of
//!    declarations, the comment is an end comment of that node; at the end of the module, of the
//!    module.
//! 5. Otherwise the comment leads the innermost attachable node that contains it.
//!
//! A doc comment must end up in front of what it documents (LEX-5); `attach` reports the others.

use crate::lexer::{Comment, Token};
use opoka_tree::{Kind, Node, Value, CAT_ITEM, CAT_MEMBER};
use rustc_hash::FxHashMap as HashMap;

/// The kinds that hold end comments: the printer writes them before the closing brace.
pub const END_CONTAINERS: &[Kind] =
    &[Kind::File, Kind::Block, Kind::Struct, Kind::Union, Kind::Enum, Kind::Trait, Kind::Impl, Kind::ExternBlock, Kind::Match];

/// A node of the tree, by position. Nodes are listed parents first, siblings in order.
struct Info {
    kind: Kind,
    start: usize,
    end: usize,
    parent: usize,
    /// The field of the parent that holds the node, and its index if the field is a list.
    field: usize,
    index: Option<usize>,
    /// The element before it in the list.
    prev: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Leading,
    Trailing,
    End,
}

fn collect(n: &Node, info: Info, out: &mut Vec<Info>) {
    let me = out.len();
    out.push(info);
    for (field, v) in n.fields.iter().enumerate() {
        let (nodes, list) = match v {
            Value::Node(c) => (std::slice::from_ref(&**c), false),
            Value::List(items) => (items.as_slice(), true),
            _ => continue,
        };
        let mut prev = None;
        for (i, c) in nodes.iter().enumerate() {
            let info = Info {
                kind: c.kind,
                start: c.span.start as usize,
                end: c.span.end as usize,
                parent: me,
                field,
                index: list.then_some(i),
                prev,
            };
            prev = Some(out.len());
            collect(c, info, out);
        }
    }
}

fn node_at<'n>(root: &'n mut Node, infos: &[Info], at: usize) -> &'n mut Node {
    let mut path = Vec::new();
    let mut k = at;
    while k != 0 {
        path.push((infos[k].field, infos[k].index));
        k = infos[k].parent;
    }
    let mut n = root;
    for &(field, index) in path.iter().rev() {
        n = match (&mut n.fields[field], index) {
            (Value::Node(b), None) => b,
            (Value::List(v), Some(i)) => &mut v[i],
            _ => unreachable!("infos describe the tree"),
        };
    }
    n
}

/// Whether a comment is a doc comment for the declaration after it: `///`, but not `////`.
pub fn is_doc(comment: &str) -> bool {
    comment.strip_prefix("///").is_some_and(|rest| !rest.starts_with('/'))
}

/// One space after the comment marker and no trailing whitespace (CAN-2, CAN-11). A comment that
/// starts with more slashes than its marker is left as written.
pub fn normalize(comment: &str) -> String {
    let c = comment.trim_end();
    let marker = if is_doc(c) || c.starts_with("//!") { 3 } else { 2 };
    let (head, rest) = c.split_at(marker);
    if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('/') { c.to_string() } else { format!("{head} {rest}") }
}

/// Attaches the comments to `root`, a module or a fragment, and records blank lines. Returns the
/// doc comments that document nothing (LEX-5), as indexes into `comments` with a message.
pub fn attach(root: &mut Node, tokens: &[Token], comments: &[Comment], text: &str) -> Vec<(usize, &'static str)> {
    let mut infos = Vec::new();
    let whole = Info { kind: root.kind, start: root.span.start as usize, end: root.span.end as usize, parent: 0, field: 0, index: None, prev: None };
    collect(root, whole, &mut infos);
    let module = root.kind == Kind::File;
    // The module itself takes no leading or trailing comments, only rules 1 and 4.
    let candidate = |k: usize| infos[k].kind.info().attachable && !(module && k == 0);

    // The outermost candidates that end and that start at an offset, the end containers by their
    // closing brace, and the candidates by where they start.
    let (mut ending, mut starting, mut closing) = (HashMap::default(), HashMap::default(), HashMap::default());
    let mut by_start = Vec::new();
    for (k, i) in infos.iter().enumerate() {
        if candidate(k) {
            ending.entry(i.end).or_insert(k);
            starting.entry(i.start).or_insert(k);
            by_start.push(k);
        }
        if END_CONTAINERS.contains(&i.kind) && !(module && k == 0) {
            closing.insert(i.end, k);
        }
    }
    by_start.sort_by_key(|&k| infos[k].start); // stable, so inner nodes come after outer ones
    let first_item = infos.iter().find(|i| module && i.parent == 0 && i.index == Some(0)).map(|i| i.start);
    let errors: Vec<(usize, usize)> = infos.iter().filter(|i| i.kind == Kind::Error).map(|i| (i.start, i.end)).collect();

    let place = |c: &Comment| -> (usize, Slot) {
        // Rule 2: the tokens before the comment on its line, back to the first that is not a
        // separator. A node that ends later contains one that ends earlier, so the first one found
        // is the outermost.
        let before = tokens.partition_point(|t| t.end <= c.start);
        for t in tokens[..before].iter().rev().take_while(|t| t.line == c.line) {
            if let Some(&k) = ending.get(&t.end) {
                return (k, Slot::Trailing);
            }
            if !matches!(t.kind_name(), "," | ";") {
                break;
            }
        }
        let Some(next) = tokens.get(before).filter(|t| t.kind_name() != "EOF") else {
            // Rule 4 at the end of the text.
            let end = module || END_CONTAINERS.contains(&infos[0].kind);
            return (0, if end { Slot::End } else { Slot::Leading });
        };
        // Rule 3.
        if let Some(&k) = starting.get(&next.start) {
            return (k, Slot::Leading);
        }
        // Rule 4.
        if next.kind_name() == "}"
            && let Some(&k) = closing.get(&next.end) {
                return (k, Slot::End);
            }
        // Rule 5: the last candidate that starts before the comment, or the first node around it
        // that is still open there. In a fragment nothing may contain the comment.
        let last = by_start.partition_point(|&k| infos[k].start < c.start);
        let mut k = if last == 0 { 0 } else { by_start[last - 1] };
        while k != 0 && !(candidate(k) && c.start < infos[k].end) {
            k = infos[k].parent;
        }
        (k, Slot::Leading)
    };

    let mut placed: Vec<(usize, Slot, usize)> = Vec::new();
    let mut misplaced = Vec::new();
    for (ci, c) in comments.iter().enumerate() {
        if errors.iter().any(|&(s, e)| s < c.start && c.start < e) {
            continue; // already part of the error node's raw text (REP-7)
        }
        if module && c.text.starts_with("//!") && first_item.is_none_or(|s| c.start < s) {
            placed.push((0, Slot::Leading, ci));
            continue;
        }
        let (k, slot) = place(c);
        placed.push((k, slot, ci));
        let kind = infos[k].kind;
        let documents = slot == Slot::Leading
            && (CAT_ITEM.contains(&kind) || CAT_MEMBER.contains(&kind) || matches!(kind, Kind::Field | Kind::Variant));
        if c.text.starts_with("//!") {
            misplaced.push((ci, "a `//!` comment documents the module and goes before its first item; write `//` here, or `///` to document the declaration below"));
        } else if is_doc(&c.text) && !documents {
            misplaced.push((ci, "a `///` comment documents the item, member, field or variant after it, and none follows; write `//`, or move it in front of what it documents"));
        }
    }

    // Blank lines before the elements of lists, except between items, which are always
    // separated by one blank line (CAN-3). A blank line is an empty line between the end of the
    // previous element and the first leading comment of this one, or this one's first token.
    let mut top: HashMap<usize, usize> = HashMap::default();
    for &(k, slot, ci) in &placed {
        if slot == Slot::Leading {
            let start = comments[ci].start;
            top.entry(k).and_modify(|s| *s = (*s).min(start)).or_insert(start);
        }
    }
    let mut blanks: Vec<usize> = Vec::new();
    for (k, info) in infos.iter().enumerate() {
        let Some(prev) = info.prev else { continue };
        if !info.kind.info().attachable || (module && info.parent == 0) {
            continue;
        }
        let from = infos[prev].end;
        let to = top.get(&k).copied().unwrap_or(info.start).min(info.start);
        if from < to {
            let lines: Vec<&str> = text[from..to].split('\n').collect();
            if lines.len() > 2 && lines[1..lines.len() - 1].iter().any(|l| l.trim().is_empty()) {
                blanks.push(k);
            }
        }
    }

    for (k, slot, ci) in placed {
        let text = normalize(&comments[ci].text);
        let n = node_at(root, &infos, k);
        match slot {
            Slot::Leading => n.trivia.leading.push(text),
            Slot::Trailing => n.trivia.trailing = Some(text),
            Slot::End => n.trivia.end.push(text),
        }
    }
    for k in blanks {
        node_at(root, &infos, k).trivia.blank_before = true;
    }
    misplaced
}
