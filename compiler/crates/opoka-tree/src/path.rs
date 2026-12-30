//! NodePaths (REP-10): addresses of nodes inside a declaration, such as
//! `body/stmts[3]/expr/args[0]`.

use crate::{FieldType, Kind, Node, Value};
use std::fmt;

/// One step: a field, with an index if the field is a list.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Step {
    pub field: String,
    pub index: Option<usize>,
}

/// A path from a declaration's node to a node below it. The empty path is the declaration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodePath(pub Vec<Step>);

impl fmt::Display for NodePath {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (i, s) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str("/")?;
            }
            f.write_str(&s.field)?;
            if let Some(k) = s.index {
                write!(f, "[{k}]")?;
            }
        }
        Ok(())
    }
}

/// A step resolved against a kind: the index of the field in `KindInfo::fields`, and the index in
/// the list.
pub type At = (usize, Option<usize>);

/// The place a path names. It may hold no node: an optional field can be absent, and the position
/// after the last element of a list is a place too, where an edit can add an element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The steps to the parent node.
    pub parent: Vec<At>,
    pub parent_kind: Kind,
    pub field: usize,
    pub index: Option<usize>,
    pub present: bool,
}

impl NodePath {
    pub fn parse(s: &str) -> Result<NodePath, String> {
        if s.is_empty() {
            return Ok(NodePath::default());
        }
        let step = |part: &str| -> Option<Step> {
            let (field, index) = match part.split_once('[') {
                Some((name, rest)) => {
                    let digits = rest.strip_suffix(']')?;
                    // One spelling per path: no sign and no leading zero.
                    let canonical = digits == "0" || !digits.starts_with('0');
                    (name, Some(digits.parse().ok().filter(|_| canonical && digits.bytes().all(|b| b.is_ascii_digit()))?))
                }
                None => (part, None),
            };
            let named = !field.is_empty() && field.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
            named.then(|| Step { field: field.to_string(), index })
        };
        s.split('/')
            .map(|part| step(part).ok_or_else(|| format!("`{part}` is not a step of a NodePath; steps look like `body` or `stmts[3]` (REP-10)")))
            .collect::<Result<_, _>>()
            .map(NodePath)
    }

    pub fn push(&mut self, field: &str, index: Option<usize>) {
        self.0.push(Step { field: field.to_string(), index });
    }

    /// The place the path names below `root`. The last step may name an absent optional field or the
    /// end of a list.
    pub fn place(&self, root: &Node) -> Result<Place, String> {
        let mut n = root;
        let mut parent = Vec::new();
        for (k, step) in self.0.iter().enumerate() {
            let at = NodePath(self.0[..=k].to_vec());
            let info = n.kind.info();
            let Some(field) = info.fields.iter().position(|f| f.name == step.field) else {
                let nodes: Vec<&str> = info.fields.iter().filter(|f| matches!(f.ty, FieldType::Node(_))).map(|f| f.name).collect();
                let has = if nodes.is_empty() { "holds no nodes".to_string() } else { format!("holds nodes in: {}", nodes.join(", ")) };
                return Err(format!("`{at}`: a `{}` node has no field `{}`; it {has}", info.name, step.field));
            };
            let fi = &info.fields[field];
            if !matches!(fi.ty, FieldType::Node(_)) {
                return Err(format!("`{at}`: field `{}` of `{}` holds no node; edit the node around it", fi.name, info.name));
            }
            if fi.list != step.index.is_some() {
                let form = if fi.list { format!("a list, so it needs an index: `{}[0]`", fi.name) } else { format!("not a list, so it takes no index: `{}`", fi.name) };
                return Err(format!("`{at}`: field `{}` of `{}` is {form}", fi.name, info.name));
            }
            let child = match (&n.fields[field], step.index) {
                (Value::Node(c), None) => Some(&**c),
                (Value::List(items), Some(i)) if i > items.len() => {
                    return Err(format!("`{at}`: the list has {} elements", items.len()));
                }
                (Value::List(items), Some(i)) => items.get(i),
                // An absent optional list, such as the captures of a closure, is not a place for
                // an element.
                (_, Some(_)) => return Err(format!("`{at}`: the {} has no `{}`; edit the node around it", info.name, fi.name)),
                (_, None) => None,
            };
            if k + 1 == self.0.len() {
                return Ok(Place { parent, parent_kind: n.kind, field, index: step.index, present: child.is_some() });
            }
            n = child.ok_or_else(|| format!("`{at}` is empty, so nothing is below it"))?;
            parent.push((field, step.index));
        }
        Err("the path is empty; it names the declaration itself".into())
    }

    /// The node at the path, if there is one.
    pub fn get<'n>(&self, root: &'n Node) -> Result<&'n Node, String> {
        if self.0.is_empty() {
            return Ok(root);
        }
        let place = self.place(root)?;
        let parent = place.parent.iter().fold(root, |n, &at| child(n, at).expect("place() found it"));
        child(parent, (place.field, place.index)).ok_or_else(|| format!("there is no node at `{self}`"))
    }
}

/// The child of `n` at one resolved step.
pub fn child(n: &Node, (field, index): At) -> Option<&Node> {
    match (&n.fields[field], index) {
        (Value::Node(c), None) => Some(c),
        (Value::List(items), Some(i)) => items.get(i),
        _ => None,
    }
}

pub fn child_mut(n: &mut Node, (field, index): At) -> Option<&mut Node> {
    match (&mut n.fields[field], index) {
        (Value::Node(c), None) => Some(c),
        (Value::List(items), Some(i)) => items.get_mut(i),
        _ => None,
    }
}

/// Visits `root` and every node below it with its path, parents first.
pub fn walk<'n>(root: &'n Node, visit: &mut dyn FnMut(&NodePath, &'n Node)) {
    fn go<'n>(n: &'n Node, path: &mut NodePath, visit: &mut dyn FnMut(&NodePath, &'n Node)) {
        visit(path, n);
        for (fi, v) in n.kind.info().fields.iter().zip(&n.fields) {
            let (nodes, list) = match v {
                Value::Node(c) => (std::slice::from_ref(&**c), false),
                Value::List(items) => (items.as_slice(), true),
                _ => continue,
            };
            for (i, c) in nodes.iter().enumerate() {
                path.push(fi.name, list.then_some(i));
                go(c, path, visit);
                path.0.pop();
            }
        }
    }
    go(root, &mut NodePath::default(), visit);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field as f;

    /// `f(1, 2);`
    fn stmt() -> Node {
        let lit = |v: &str| {
            let mut n = Node::new(Kind::LitInt);
            n.set(f::LIT_INT_VALUE, Value::Text(v.into()));
            let mut a = Node::new(Kind::Arg);
            a.set(f::ARG_VALUE, Value::Node(Box::new(n)));
            a
        };
        let mut callee = Node::new(Kind::Name);
        callee.set(f::NAME_NAME, Value::Text("f".into()));
        let mut call = Node::new(Kind::Call);
        call.set(f::CALL_CALLEE, Value::Node(Box::new(callee)));
        call.set(f::CALL_ARGS, Value::List(vec![lit("1"), lit("2")]));
        let mut s = Node::new(Kind::ExprStmt);
        s.set(f::EXPR_STMT_EXPR, Value::Node(Box::new(call)));
        s
    }

    #[test]
    fn paths_have_one_spelling() {
        for p in ["", "expr", "expr/args[0]/value", "expr/args[10]"] {
            assert_eq!(NodePath::parse(p).unwrap().to_string(), p);
        }
        for p in ["/", "expr/", "Expr", "args[]", "args[01]", "args[+1]", "args[-1]", "args[0", "args[0]x", "a b"] {
            assert!(NodePath::parse(p).is_err(), "{p}");
        }
    }

    #[test]
    fn walking_and_getting_agree() {
        let s = stmt();
        let mut paths = Vec::new();
        walk(&s, &mut |p, n| paths.push((p.to_string(), n.kind.name())));
        assert_eq!(
            paths.iter().map(|(p, k)| format!("{p}:{k}")).collect::<Vec<_>>().join(" "),
            ":expr_stmt expr:call expr/callee:name expr/args[0]:arg expr/args[0]/value:lit_int expr/args[1]:arg expr/args[1]/value:lit_int"
        );
        for (p, kind) in paths {
            assert_eq!(NodePath::parse(&p).unwrap().get(&s).unwrap().kind.name(), kind);
        }
    }

    #[test]
    fn places_include_the_end_of_a_list_and_absent_fields() {
        let s = stmt();
        let at = |p: &str| NodePath::parse(p).unwrap().place(&s);
        assert!(!at("expr/args[2]").unwrap().present);
        assert!(at("expr/args[3]").unwrap_err().contains("2 elements"));
        assert!(at("expr/args").unwrap_err().contains("needs an index"));
        assert!(at("expr[0]").unwrap_err().contains("takes no index"));
        assert!(at("expr/nothing").unwrap_err().contains("holds nodes in: callee, args"));
        assert!(at("expr/callee/name").unwrap_err().contains("holds no node"));
        let func = Node::new(Kind::Fn);
        assert!(!NodePath::parse("effects").unwrap().place(&func).unwrap().present);
    }
}
