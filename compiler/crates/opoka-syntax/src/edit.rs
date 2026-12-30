//! Edits by address (REP-16, REP-17) and the envelopes that carry them (REP-18).
//!
//! Every address of a batch refers to the module as it was before the batch, because that is the
//! module its author has seen. So the edits are resolved first, checked against each other, and then
//! applied from the last place in the module to the first, which leaves the earlier places where
//! they were.

use crate::comments::END_CONTAINERS;
use crate::decl::{self, Decl};
use crate::parser::can_start;
use crate::tree::{build_elements, build_fragment, FragmentError};
use opoka_tree::path::{child, child_mut, At, NodePath};
use opoka_tree::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    ReplaceDecl,
    InsertBefore,
    InsertAfter,
    InsertEnd,
    DeleteDecl,
    ReplaceNode,
    FillHole,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub op: Op,
    /// A DeclPath, or for `InsertEnd` the path of a module or of a block of members.
    pub target: String,
    /// The NodePath, for `ReplaceNode` and `FillHole`.
    pub node: String,
    pub text: String,
}

/// Why an edit cannot be applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The target does not exist, or the edit does not fit it.
    Target(String),
    /// The new text has an error.
    Text(Box<FragmentError>),
    /// Another edit of the batch, by its index, changes the same place.
    Overlap(usize),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Refusal::Target(m) => f.write_str(m),
            Refusal::Text(e) => write!(f, "in the new text, {e}"),
            Refusal::Overlap(other) => write!(f, "this edit changes the same place as edit {}", other + 1),
        }
    }
}

/// An edit that has been resolved: in the node at `parent`, replace what is in `field`.
struct Change {
    edit: usize,
    /// From the module's node.
    parent: Vec<At>,
    field: usize,
    /// For a list: the index, and how many elements go.
    at: Option<(usize, usize)>,
    nodes: Vec<Node>,
    /// Comments of the new text after its last node.
    rest: Vec<String>,
}

impl Change {
    /// Where the change starts, as a path that sorts in the order of the module.
    fn position(&self) -> Vec<At> {
        let mut p = self.parent.clone();
        p.push((self.field, self.at.map(|(i, _)| i)));
        p
    }
    /// Whether the change removes the node at `path`, or a node around it.
    fn removes(&self, path: &[At]) -> bool {
        let Some((&(field, index), above)) = path.get(self.parent.len()).map(|at| (at, &path[..self.parent.len()])) else { return false };
        above == self.parent
            && field == self.field
            && match (self.at, index) {
                (Some((at, n)), Some(i)) => (at..at + n).contains(&i),
                (None, _) => true,
                _ => false,
            }
    }
    fn overlaps(&self, other: &Change) -> bool {
        self.removes(&other.position()) && other.at.is_none_or(|(_, n)| n > 0)
            || self.removes(&other.parent)
    }
}

/// The result of a batch: the changed module, and for each edit the comments that were in the text
/// it replaced and are not in the new one.
#[derive(Debug)]
pub struct Applied {
    pub file: Node,
    pub lost_comments: Vec<(usize, Vec<String>)>,
}

/// Applies a batch to a module. If any edit is refused, nothing is applied, and every refusal is
/// returned with the index of its edit. The result is not canonical until it has been printed.
pub fn apply(module: &str, file: &Node, edits: &[Edit]) -> Result<Applied, Vec<(usize, Refusal)>> {
    let decls = decl::decls(module, file);
    let mut changes: Vec<Change> = Vec::new();
    let mut refusals: Vec<(usize, Refusal)> = Vec::new();
    for (i, e) in edits.iter().enumerate() {
        match resolve(module, file, &decls, i, e) {
            Ok(change) => match changes.iter().find(|c| c.overlaps(&change) || change.overlaps(c)) {
                Some(c) => refusals.push((i, Refusal::Overlap(c.edit))),
                None => changes.push(change),
            },
            Err(r) => refusals.push((i, r)),
        }
    }
    if !refusals.is_empty() {
        return Err(refusals);
    }
    // From the last place to the first. At one place, what is removed goes before what is
    // inserted there, and insertions go in backwards, so that they end up in the batch's order.
    changes.sort_by(|a, b| {
        let removes = |c: &Change| c.at.is_none_or(|(_, n)| n > 0);
        b.position().cmp(&a.position()).then(removes(b).cmp(&removes(a))).then(b.edit.cmp(&a.edit))
    });
    let mut file = file.clone();
    let mut lost_comments = Vec::new();
    for c in changes {
        let edit = c.edit;
        let lost = splice(&mut file, c);
        if !lost.is_empty() && !matches!(edits[edit].op, Op::DeleteDecl) {
            lost_comments.push((edit, lost));
        }
    }
    lost_comments.sort_by_key(|&(edit, _)| edit);
    Ok(Applied { file, lost_comments })
}

fn resolve(module: &str, file: &Node, decls: &[Decl], edit: usize, e: &Edit) -> Result<Change, Refusal> {
    let refuse = |m: String| Err(Refusal::Target(m));
    let change = |parent, field, at, (nodes, rest)| Ok(Change { edit, parent, field, at, nodes, rest });
    if e.op == Op::InsertEnd {
        let (parent, holder) = if e.target == module {
            (Vec::new(), file)
        } else {
            let d = find(decls, &e.target)?;
            (d.place.steps(file), d.node)
        };
        let field = match holder.kind {
            Kind::File => field::FILE_ITEMS,
            Kind::Impl => field::IMPL_MEMBERS,
            Kind::Trait => field::TRAIT_MEMBERS,
            Kind::ExternBlock => field::EXTERN_BLOCK_MEMBERS,
            k => return refuse(format!("`{}` is a `{}`, which has no members; `end` takes a module, an impl, a trait or an extern block", e.target, k.name())),
        };
        let at = (holder.list(field).len(), 0);
        return change(parent, field, Some(at), declarations(holder.kind, field, e)?);
    }
    let d = find(decls, &e.target)?;
    let mut parent = d.place.steps(file);
    if matches!(e.op, Op::ReplaceNode | Op::FillHole) {
        let path = NodePath::parse(&e.node).map_err(Refusal::Target)?;
        let place = path.place(d.node).map_err(|m| Refusal::Target(format!("in `{}`, {m}", e.target)))?;
        if e.op == Op::FillHole && path.get(d.node).map(|n| n.kind) != Ok(Kind::Todo) {
            return refuse(format!("`{}` {} is not a hole; `fill-hole` takes the place of a `todo`", e.target, e.node));
        }
        parent.extend(place.parent.iter().copied());
        let info = &place.parent_kind.info().fields[place.field];
        let new = new_nodes(place.parent_kind, place.field, &e.text)?;
        let (required, given) = (!info.optional && !info.list, new.0.len());
        if required && given != 1 || !info.list && given > 1 {
            return refuse(format!("`{}` {} needs exactly one node", e.target, e.node));
        }
        return change(parent, place.field, place.index.map(|i| (i, place.present as usize)), new);
    }
    let (field, index) = parent.pop().expect("a declaration is inside the module");
    let index = index.expect("declarations are in lists");
    let (at, removed) = match e.op {
        Op::InsertBefore => (index, 0),
        Op::InsertAfter => (index + 1, 0),
        _ => (index, 1),
    };
    let new = if e.op == Op::DeleteDecl {
        if !e.text.trim().is_empty() {
            return refuse("`delete-decl` takes no text".into());
        }
        (Vec::new(), Vec::new())
    } else {
        let holder = parent.iter().fold(file, |n, &at| child(n, at).expect("the steps lead to it"));
        let new = declarations(holder.kind, field, e)?;
        if e.op == Op::ReplaceDecl && new.0.len() != 1 {
            return refuse(format!("`replace-decl` takes exactly one declaration, and the text has {}; add others with `insert-decl`", new.0.len()));
        }
        new
    };
    change(parent, field, Some((at, removed)), new)
}

fn find<'d, 't>(decls: &'d [Decl<'t>], path: &str) -> Result<&'d Decl<'t>, Refusal> {
    let found: Vec<&Decl> = decls.iter().filter(|d| d.path == path).collect();
    match (found.first(), found.len()) {
        (Some(d), 1) => Ok(d),
        (Some(_), _) => Err(Refusal::Target(format!("`{path}` names more than one declaration, so it addresses none (REP-9)"))),
        (None, _) => {
            let last = path.rsplit('.').next().unwrap_or(path);
            let near: Vec<&str> = decls.iter().map(|d| d.path.as_str()).filter(|p| p.rsplit('.').next() == Some(last)).take(3).collect();
            let near = if near.is_empty() { String::new() } else { format!("; did you mean `{}`?", near.join("` or `")) };
            Err(Refusal::Target(format!("no declaration is named `{path}`{near}")))
        }
    }
}

/// One or more declarations for the list `field` of a `parent`.
fn declarations(parent: Kind, field: usize, e: &Edit) -> Result<(Vec<Node>, Vec<String>), Refusal> {
    let new = new_nodes(parent, field, &e.text)?;
    if new.0.is_empty() {
        return Err(Refusal::Target("the text has no declaration".into()));
    }
    Ok(new)
}

/// Parses the new text for a place, by the rule of the grammar that belongs there. Text without any
/// token gives no node, which empties an optional place or removes an element of a list.
fn new_nodes(parent: Kind, field: usize, text: &str) -> Result<(Vec<Node>, Vec<String>), Refusal> {
    let info = &parent.info().fields[field];
    let Some(rules) = rules(parent, field) else {
        return Err(Refusal::Target(format!(
            "field `{}` of `{}` cannot be written on its own; replace the `{}` around it",
            info.name,
            parent.name(),
            parent.name()
        )));
    };
    let blank = crate::lexer::lex(text).is_ok_and(|l| l.tokens.len() == 1 && l.comments.is_empty());
    if blank {
        return Ok((Vec::new(), Vec::new()));
    }
    let rule = rules.iter().find(|r| can_start(r, text)).unwrap_or(rules.last().unwrap());
    if info.list {
        build_elements(rule, parent, field, text).map_err(|e| Refusal::Text(Box::new(e)))
    } else {
        build_fragment(rule, text).map(|n| (vec![n], Vec::new())).map_err(|e| Refusal::Text(Box::new(e)))
    }
}

/// The grammar rules for what a field holds. When there are several, the first token decides.
fn rules(parent: Kind, field: usize) -> Option<&'static [&'static str]> {
    let info = &parent.info().fields[field];
    let FieldType::Node(allowed) = info.ty else { return None };
    let is = |category: &[Kind]| allowed == category;
    Some(match (allowed, info.list) {
        _ if parent == Kind::ExternBlock && info.list && field == opoka_tree::field::EXTERN_BLOCK_MEMBERS => &["extern_member*"],
        _ if parent == Kind::PatOr => return None, // separated by `|`
        ([Kind::Block], false) => &["block"],
        ([Kind::Arm], true) => &["match_arm_list"],
        ([Kind::Arg], true) => &["arg_list"],
        ([Kind::Field], true) => &["field_list"],
        ([Kind::Variant], true) => &["variant_list"],
        ([Kind::Attr], true) => &["attribute*"],
        ([Kind::Contract], true) => &["contract*"],
        ([Kind::Capture], true) => &["capture_items"],
        ([Kind::BoundSig], false) => &["fn_bound_sig"],
        ([Kind::Deps], false) => &["in_clause"],
        ([Kind::Effects], false) => &["effects_clause"],
        ([Kind::TypePath], false) => &["path_type"],
        (_, true) if is(CAT_ITEM) => &["item*"],
        (_, true) if is(CAT_MEMBER) && parent == Kind::Trait => &["trait_member*"],
        (_, true) if is(CAT_MEMBER) => &["impl_member*"],
        (_, true) if is(CAT_STMT) => &["stmt*"],
        (_, true) if is(CAT_EXPR) => &["array_more"],
        (_, true) if is(CAT_TYPE) => &["type_list"],
        (_, true) if is(CAT_TYPE_ARG) => &["type_arg_list"],
        (_, true) if is(CAT_PATTERN) => &["tuple_pat_more"],
        (_, true) if is(CAT_SUBPATTERN) => &["sub_pattern_list"],
        (_, true) if is(CAT_PARAM) => &["param_list"],
        (_, true) if is(CAT_GENERIC) => &["generic_list"],
        (_, true) if is(CAT_ATTR_ARG) => &["attr_arg_list"],
        (_, false) if is(CAT_EXPR) => &["expr"],
        (_, false) if is(CAT_INIT) => &["init"],
        (_, false) if is(CAT_RHS) => &["orelse_rhs"],
        (_, false) if is(CAT_HANDLER) => &["block", "orelse_rhs"],
        (_, false) if is(CAT_ARM_BODY) => &["block", "expr"],
        (_, false) if is(CAT_ELSE) => &["if_stmt", "block"],
        (_, false) if is(CAT_TYPE) => &["type"],
        (_, false) if is(CAT_ARRAY_LEN) => &["array_len"],
        (_, false) if is(CAT_PATTERN) => &["pattern"],
        (_, false) if is(CAT_PAYLOAD) => &["variant_payload"],
        // Parts that only make sense inside their list: path segments, bounds, the pieces of an
        // f-string, payload fields and `asm` operands.
        _ => return None,
    })
}

/// Makes one change and returns the comments that it removes.
fn splice(file: &mut Node, c: Change) -> Vec<String> {
    let parent = c.parent.iter().fold(file, |n, &at| child_mut(n, at).expect("resolved against this tree"));
    let kept: Vec<String> = c.nodes.iter().flat_map(comments).chain(c.rest.iter().cloned()).collect();
    let Some((at, removed)) = c.at else {
        let new = c.nodes.into_iter().next().map_or(Value::Absent, |n| Value::Node(Box::new(n)));
        let old = std::mem::replace(&mut parent.fields[c.field], new);
        let Value::Node(old) = old else { return Vec::new() };
        return comments(&old).into_iter().filter(|c| !kept.contains(c)).collect();
    };
    let holds_end = END_CONTAINERS.contains(&parent.kind);
    let members = matches!(parent.kind, Kind::Impl | Kind::Trait | Kind::ExternBlock);
    let Value::List(list) = &mut parent.fields[c.field] else { unreachable!("resolved as a list") };
    let count = c.nodes.len();
    let old: Vec<Node> = list.splice(at..at + removed, c.nodes).collect();
    if let (Some(o), true) = (old.first(), count > 0) {
        list[at].trivia.blank_before |= o.trivia.blank_before;
    }
    if members && removed == 0 {
        // Inserted members with bodies are set apart by blank lines, as the examples write them.
        let body = |n: &Node| n.kind == Kind::Fn && n.node(field::FN_BODY).is_some();
        for i in at.max(1)..(at + count + 1).min(list.len()) {
            if body(&list[i]) || body(&list[i - 1]) {
                list[i].trivia.blank_before = true;
            }
        }
    }
    // Comments after the last new node belong to what follows it.
    match list.get_mut(at + count) {
        Some(next) if next.kind.info().attachable => {
            next.trivia.leading.splice(0..0, c.rest);
        }
        _ if holds_end => parent.trivia.end.splice(0..0, c.rest).for_each(drop),
        _ => {
            if let Some(last) = list.last_mut() {
                last.trivia.leading.extend(c.rest);
            }
        }
    }
    old.iter().flat_map(comments).filter(|c| !kept.contains(c)).collect()
}

/// Every comment in a tree.
pub fn comments(n: &Node) -> Vec<String> {
    let mut out = Vec::new();
    path::walk(n, &mut |_, n| {
        let t = &n.trivia;
        out.extend(t.leading.iter().chain(&t.trailing).chain(&t.end).cloned());
    });
    out
}

/// Reads the edits of an envelope (REP-18). The error has the number of its line.
pub fn parse_envelope(text: &str) -> Result<Vec<Edit>, (usize, String)> {
    let mut edits = Vec::new();
    let mut lines = text.lines().enumerate().peekable();
    while let Some((n, line)) = lines.next() {
        let at = |m: String| Err((n + 1, m));
        // Models like to put their answer in a Markdown code fence.
        if line.trim().is_empty() || line.trim_start().starts_with("```") {
            continue;
        }
        let Some(header) = line.strip_prefix("@@") else {
            return at("this text is outside an edit; an edit starts with a line such as `@@ replace-decl geometry.area`".into());
        };
        let words: Vec<&str> = header.split_whitespace().collect();
        // The type in a DeclPath can hold spaces, as in `shapes.Pair[u8, u16].Format`.
        let (op, target, node) = match words.as_slice() {
            ["replace-decl", target @ ..] if !target.is_empty() => (Op::ReplaceDecl, target, ""),
            ["insert-decl", "before", target @ ..] if !target.is_empty() => (Op::InsertBefore, target, ""),
            ["insert-decl", "after", target @ ..] if !target.is_empty() => (Op::InsertAfter, target, ""),
            ["insert-decl", "end", target @ ..] if !target.is_empty() => (Op::InsertEnd, target, ""),
            ["delete-decl", target @ ..] if !target.is_empty() => (Op::DeleteDecl, target, ""),
            ["replace-node", target @ .., node] if !target.is_empty() => (Op::ReplaceNode, target, *node),
            ["fill-hole", target @ .., node] if !target.is_empty() => (Op::FillHole, target, *node),
            ["end"] => return at("`@@ end` without an edit before it".into()),
            [op, ..] => {
                let form = match *op {
                    "replace-decl" | "delete-decl" => format!("`@@ {op} DECL`"),
                    "insert-decl" => "`@@ insert-decl before DECL`, `@@ insert-decl after DECL` or `@@ insert-decl end MODULE`".into(),
                    "replace-node" | "fill-hole" => format!("`@@ {op} DECL NODE`"),
                    _ => return at(format!("`{op}` is not an edit; the edits are replace-decl, insert-decl, delete-decl, replace-node and fill-hole")),
                };
                return at(format!("the header should read {form}"));
            }
            [] => return at("the header names no edit".into()),
        };
        let mut body = String::new();
        let mut closed = false;
        while let Some((_, l)) = lines.peek() {
            if l.starts_with("@@") {
                closed = l.split_whitespace().eq(["@@", "end"]);
                if closed {
                    lines.next();
                }
                break;
            }
            body.push_str(l);
            body.push('\n');
            lines.next();
        }
        // A deletion has nothing to close.
        if !closed && (op != Op::DeleteDecl || !body.trim().is_empty()) {
            return at("this edit has no `@@ end` line".into());
        }
        edits.push(Edit { op, target: target.join(" "), node: node.into(), text: body });
    }
    if edits.is_empty() {
        return Err((1, "there is no edit in this text".into()));
    }
    Ok(edits)
}

/// The header line of an edit.
pub fn header(e: &Edit) -> String {
    match e.op {
        Op::ReplaceDecl => format!("@@ replace-decl {}", e.target),
        Op::InsertBefore => format!("@@ insert-decl before {}", e.target),
        Op::InsertAfter => format!("@@ insert-decl after {}", e.target),
        Op::InsertEnd => format!("@@ insert-decl end {}", e.target),
        Op::DeleteDecl => format!("@@ delete-decl {}", e.target),
        Op::ReplaceNode => format!("@@ replace-node {} {}", e.target, e.node),
        Op::FillHole => format!("@@ fill-hole {} {}", e.target, e.node),
    }
}
