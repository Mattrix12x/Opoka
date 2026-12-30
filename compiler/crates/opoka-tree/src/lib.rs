//! OP-Tree, the semantic model of an Opoka program (specification chapter 13).
//!
//! The node kinds and their fields are generated from `specification/representation/kinds.txt`
//! by `build.rs`. A [`Node`] is schema-driven: its fields are stored in the order the schema
//! declares, so encoders, decoders, addresses and hashes are written once for every kind.

include!(concat!(env!("OUT_DIR"), "/kinds.rs"));

pub mod bin;
pub mod hash;
pub mod json;
pub mod path;

/// The language version this schema belongs to (REP-11, REP-13).
pub const LANGUAGE_VERSION: &str = "0.1";

/// The deepest a tree may be, counting its root as depth 1 (REP-20). Every recursive algorithm
/// over trees relies on it.
pub const MAX_DEPTH: usize = 256;

/// A problem found while decoding, at a byte offset of the input (REP-14).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
    pub offset: usize,
    pub message: String,
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "byte {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for DecodeError {}

/// The type of a field (REP-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    Ident,
    Lexeme,
    Flag,
    /// One word from a fixed set, stored as its position.
    Word(&'static [&'static str]),
    /// A node of one of these kinds.
    Node(&'static [Kind]),
}

#[derive(Debug)]
pub struct FieldInfo {
    pub name: &'static str,
    pub ty: FieldType,
    pub list: bool,
    pub optional: bool,
}

#[derive(Debug)]
pub struct KindInfo {
    pub name: &'static str,
    pub attachable: bool,
    pub fields: &'static [FieldInfo],
}

impl Kind {
    pub fn info(self) -> &'static KindInfo {
        &KIND_INFO[self as usize - 1]
    }
    pub fn name(self) -> &'static str {
        self.info().name
    }
    pub fn number(self) -> u16 {
        self as u16
    }
    pub fn from_number(n: u16) -> Option<Kind> {
        ALL_KINDS.get((n as usize).checked_sub(1)?).copied()
    }
    pub fn from_name(name: &str) -> Option<Kind> {
        ALL_KINDS.iter().copied().find(|k| k.name() == name)
    }
}

/// A byte range in the source text. Spans are not part of the tree (REP-4): equality, encodings
/// and hashes ignore them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

/// Comments and blank lines attached to a node (REP-3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trivia {
    pub leading: Vec<String>,
    pub trailing: Option<String>,
    pub end: Vec<String>,
    pub blank_before: bool,
}

impl Trivia {
    pub fn is_empty(&self) -> bool {
        self.leading.is_empty() && self.trailing.is_none() && self.end.is_empty() && !self.blank_before
    }
}

/// The value of one field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Absent,
    Node(Box<Node>),
    List(Vec<Node>),
    /// An identifier or a lexeme.
    Text(String),
    /// A list of identifiers or lexemes, such as a `use` path.
    Texts(Vec<String>),
    Flag(bool),
    /// The position of a word in the field's word set.
    Word(u8),
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: Kind,
    pub fields: Vec<Value>,
    pub trivia: Trivia,
    pub span: Span,
}

/// Dropping is iterative, so a tree of any depth can be dropped, even one that is rejected for
/// being too deep.
impl Drop for Node {
    fn drop(&mut self) {
        let mut stack = Vec::new();
        take_children(self, &mut stack);
        while let Some(mut n) = stack.pop() {
            take_children(&mut n, &mut stack);
        }
    }
}

fn take_children(n: &mut Node, out: &mut Vec<Node>) {
    for v in &mut n.fields {
        match std::mem::replace(v, Value::Absent) {
            Value::Node(b) => out.push(*b),
            Value::List(items) => out.extend(items),
            _ => {}
        }
    }
}

impl PartialEq for Node {
    fn eq(&self, other: &Node) -> bool {
        self.kind == other.kind && self.fields == other.fields && self.trivia == other.trivia
    }
}
impl Eq for Node {}

impl Node {
    /// A node of `kind` with every field at its empty value: absent, an empty list, an empty
    /// text, `false` or the first word.
    pub fn new(kind: Kind) -> Node {
        let fields = kind
            .info()
            .fields
            .iter()
            .map(|f| match (f.optional, f.list, f.ty) {
                (true, _, _) => Value::Absent,
                (false, true, FieldType::Ident | FieldType::Lexeme) => Value::Texts(Vec::new()),
                (false, true, _) => Value::List(Vec::new()),
                (false, false, FieldType::Ident | FieldType::Lexeme) => Value::Text(String::new()),
                (false, false, FieldType::Flag) => Value::Flag(false),
                (false, false, FieldType::Word(_)) => Value::Word(0),
                (false, false, FieldType::Node(_)) => Value::Absent,
            })
            .collect();
        Node { kind, fields, trivia: Trivia::default(), span: Span::default() }
    }

    pub fn get(&self, field: usize) -> &Value {
        &self.fields[field]
    }
    pub fn set(&mut self, field: usize, value: Value) {
        self.fields[field] = value;
    }
    pub fn text(&self, field: usize) -> Option<&str> {
        match &self.fields[field] {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }
    /// A text of a node, if the node is of this kind.
    pub fn text_if(&self, kind: Kind, field: usize) -> Option<&str> {
        if self.kind == kind { self.text(field) } else { None }
    }
    pub fn node(&self, field: usize) -> Option<&Node> {
        match &self.fields[field] {
            Value::Node(n) => Some(n),
            _ => None,
        }
    }
    pub fn list(&self, field: usize) -> &[Node] {
        match &self.fields[field] {
            Value::List(v) => v,
            _ => &[],
        }
    }
    /// The parameters in a list, without the `...` that has no parts.
    pub fn params(&self, field: usize) -> impl DoubleEndedIterator<Item = &Node> + Clone {
        self.list(field).iter().filter(|p| p.kind != Kind::ParamMore)
    }
    pub fn texts(&self, field: usize) -> &[String] {
        match &self.fields[field] {
            Value::Texts(v) => v,
            _ => &[],
        }
    }
    pub fn flag(&self, field: usize) -> bool {
        matches!(self.fields[field], Value::Flag(true))
    }
    /// The word stored in a word field, if present.
    pub fn word(&self, field: usize) -> Option<&'static str> {
        match (&self.fields[field], self.kind.info().fields[field].ty) {
            (Value::Word(i), FieldType::Word(words)) => words.get(*i as usize).copied(),
            _ => None,
        }
    }

    /// The node's children, in field order.
    pub fn children(&self) -> impl Iterator<Item = &Node> {
        self.fields.iter().flat_map(|v| match v {
            Value::Node(n) => std::slice::from_ref(&**n).iter(),
            Value::List(items) => items.iter(),
            _ => [].iter(),
        })
    }

    /// The depth of the tree below and including this node, computed without recursion.
    pub fn depth(&self) -> usize {
        let mut deepest = 0;
        let mut stack = vec![(self, 1usize)];
        while let Some((n, d)) = stack.pop() {
            deepest = deepest.max(d);
            stack.extend(n.children().map(|c| (c, d + 1)));
        }
        deepest
    }

    /// The NodePath (REP-10) of the first place where two trees differ, and what differs there.
    /// Spans are ignored, as in equality.
    pub fn difference(&self, other: &Node) -> Option<String> {
        fn here(path: &[String]) -> String {
            if path.is_empty() { "(root)".to_string() } else { path.join("/") }
        }
        fn walk(a: &Node, b: &Node, path: &mut Vec<String>) -> Option<String> {
            if a.kind != b.kind {
                return Some(format!("{}: {} instead of {}", here(path), b.kind.name(), a.kind.name()));
            }
            if a.trivia != b.trivia {
                return Some(format!("{}: comments or blank line {:?} instead of {:?}", here(path), b.trivia, a.trivia));
            }
            for (i, (x, y)) in a.fields.iter().zip(&b.fields).enumerate() {
                let name = a.kind.info().fields[i].name;
                match (x, y) {
                    (Value::Node(p), Value::Node(q)) => {
                        path.push(name.to_string());
                        let d = walk(p, q, path);
                        path.pop();
                        if d.is_some() {
                            return d;
                        }
                    }
                    (Value::List(p), Value::List(q)) => {
                        for (k, (m, n)) in p.iter().zip(q).enumerate() {
                            path.push(format!("{name}[{k}]"));
                            let d = walk(m, n, path);
                            path.pop();
                            if d.is_some() {
                                return d;
                            }
                        }
                        if p.len() != q.len() {
                            return Some(format!("{}/{name}: {} elements instead of {}", here(path), q.len(), p.len()));
                        }
                    }
                    _ if x != y => return Some(format!("{}/{name}: {y:?} instead of {x:?}", here(path))),
                    _ => {}
                }
            }
            None
        }
        walk(self, other, &mut Vec::new())
    }

    /// Whether the tree contains an `error` node (REP-7).
    pub fn has_errors(&self) -> bool {
        let mut stack = vec![self];
        while let Some(n) = stack.pop() {
            if n.kind == Kind::Error {
                return true;
            }
            stack.extend(n.children());
        }
        false
    }

    /// Checks this node and its descendants against the schema and the depth limit (REP-20).
    /// Returns the first problem, with the NodePath of the offending node (REP-10).
    pub fn validate(&self) -> Result<(), String> {
        let depth = self.depth();
        if depth > MAX_DEPTH {
            return Err(format!("the tree is {depth} nodes deep, more than the {MAX_DEPTH} allowed (REP-20)"));
        }
        self.validate_at(&mut Vec::new())
    }

    fn validate_at(&self, path: &mut Vec<String>) -> Result<(), String> {
        let info = self.kind.info();
        let here = |path: &Vec<String>| if path.is_empty() { "(root)".to_string() } else { path.join("/") };
        if !info.attachable && !self.trivia.is_empty() {
            return Err(format!("{}: {} cannot carry comments or a blank line (REP-3)", here(path), info.name));
        }
        if self.fields.len() != info.fields.len() {
            return Err(format!("{}: {} has {} fields, expected {}", here(path), info.name, self.fields.len(), info.fields.len()));
        }
        for (f, v) in info.fields.iter().zip(&self.fields) {
            let check_one = |n: &Node, allowed: &[Kind], path: &mut Vec<String>| -> Result<(), String> {
                if !allowed.contains(&n.kind) {
                    return Err(format!("{}: field {} of {} holds {}, which its type does not allow", here(path), f.name, info.name, n.kind.name()));
                }
                n.validate_at(path)
            };
            match (v, f.ty, f.list) {
                (Value::Absent, _, _) if f.optional => {}
                (Value::Absent, FieldType::Node(_), false) => {
                    return Err(format!("{}: required field {} of {} is absent", here(path), f.name, info.name));
                }
                (Value::Node(n), FieldType::Node(allowed), false) => {
                    path.push(f.name.to_string());
                    check_one(n, allowed, path)?;
                    path.pop();
                }
                (Value::Texts(_), FieldType::Ident | FieldType::Lexeme, true) => {}
                (Value::List(items), FieldType::Node(allowed), true) => {
                    for (i, n) in items.iter().enumerate() {
                        path.push(format!("{}[{i}]", f.name));
                        check_one(n, allowed, path)?;
                        path.pop();
                    }
                }
                (Value::Text(_), FieldType::Ident | FieldType::Lexeme, false) => {}
                (Value::Flag(_), FieldType::Flag, false) => {}
                (Value::Word(i), FieldType::Word(words), false) if (*i as usize) < words.len() => {}
                _ => return Err(format!("{}: field {} of {} has a value of the wrong type", here(path), f.name, info.name)),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_matches_the_specification() {
        // Counted by `opspec.py check` from the same kinds.txt.
        assert_eq!(ALL_KINDS.len(), 110);
        for (i, k) in ALL_KINDS.iter().enumerate() {
            assert_eq!(k.number() as usize, i + 1);
            assert_eq!(Kind::from_number(k.number()), Some(*k));
            assert_eq!(Kind::from_name(k.name()), Some(*k));
        }
        assert_eq!(Kind::from_number(0), None);
        assert_eq!(Kind::from_number(111), None);
        assert!(Kind::Fn.info().attachable);
        assert!(!Kind::Binary.info().attachable);
        assert_eq!(Kind::Binary.info().fields[field::BINARY_OP].ty, FieldType::Word(&[
            "mul", "div", "rem", "add", "sub", "bitand", "bitor", "bitxor", "shl", "shr", "eq",
            "ne", "lt", "le", "gt", "ge", "range", "range_incl", "and", "or",
        ]));
    }

    #[test]
    fn new_nodes_are_valid_except_for_required_children() {
        let mut call = Node::new(Kind::Call);
        assert!(call.validate().is_err(), "callee is required");
        let mut callee = Node::new(Kind::Name);
        callee.set(field::NAME_NAME, Value::Text("f".into()));
        call.set(field::CALL_CALLEE, Value::Node(Box::new(callee)));
        assert_eq!(call.validate(), Ok(()));
        let mut bad = call.clone();
        bad.set(field::CALL_CALLEE, Value::Node(Box::new(Node::new(Kind::Block))));
        assert!(bad.validate().unwrap_err().contains("does not allow"));
        let mut commented = call.clone();
        commented.trivia.leading.push("// c".into());
        assert!(commented.validate().unwrap_err().contains("cannot carry comments"));
        let mut stmt = Node::new(Kind::ExprStmt);
        stmt.set(field::EXPR_STMT_EXPR, Value::Node(Box::new(call)));
        stmt.trivia.leading.push("// c".into());
        assert_eq!(stmt.validate(), Ok(()));
    }

    #[test]
    fn spans_are_not_part_of_equality() {
        let a = Node::new(Kind::PatWild);
        let mut b = a.clone();
        b.span = Span { start: 3, end: 4 };
        assert_eq!(a, b);
    }
}
