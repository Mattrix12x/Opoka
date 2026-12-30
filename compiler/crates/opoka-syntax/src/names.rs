//! Scopes (MOD-8): which names a declaration binds, and which it takes from outside. Locals are the
//! first place a name is looked up, so the names a declaration needs from its module, its imports
//! and the prelude can be read from its tree alone.

use crate::decl::name_of;
use opoka_tree::path::NodePath;
use opoka_tree::{field as f, FieldType, Kind, Node, Value};

/// A name that a declaration uses and does not bind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Use {
    /// The name with the members written after it: `Square.new` for `Square.new(1)`.
    pub path: Vec<String>,
    /// Where the name is, from the declaration.
    pub node: NodePath,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    /// In the order of the text.
    pub names: Vec<Use>,
    /// The members taken from values, such as `len` in `items.len()`. What they are depends on the
    /// type of the value. Sorted, each once.
    pub members: Vec<String>,
}

/// The names a declaration takes from outside. A member of an impl or a trait also sees the
/// generic parameters of that block, and `Self`.
pub fn uses(decl: &Node, block: Option<&Node>) -> Uses {
    let mut w = Walk { scopes: vec![Vec::new()], path: NodePath::default(), out: Uses::default() };
    if let Some(b) = block.filter(|b| matches!(b.kind, Kind::Impl | Kind::Trait)) {
        w.bind("Self");
        w.generics(b, if b.kind == Kind::Impl { f::IMPL_GENERICS } else { f::TRAIT_GENERICS });
    }
    w.node(decl);
    w.out.members.sort();
    w.out.members.dedup();
    w.out
}

/// The names a pattern binds, in order.
pub fn bindings(pattern: &Node) -> Vec<&str> {
    let mut out = Vec::new();
    let mut stack = vec![pattern];
    while let Some(n) = stack.pop() {
        match n.kind {
            Kind::PatBind => out.extend(n.text(f::PAT_BIND_NAME)),
            // The alternatives bind the same names (SYN-41).
            Kind::PatOr => stack.extend(n.list(f::PAT_OR_ALTS).first()),
            _ => stack.extend(n.children().collect::<Vec<_>>().into_iter().rev()),
        }
    }
    out
}

/// The names that a module's items, the members of its `extern` blocks and its imports bring into
/// its namespace.
pub fn own_names(file: &Node) -> Vec<&str> {
    let mut out = Vec::new();
    for n in file.list(f::FILE_ITEMS) {
        match n.kind {
            Kind::Use => out.extend(n.text(f::USE_ALIAS).or(n.texts(f::USE_PATH).last().map(String::as_str))),
            Kind::ExternBlock => out.extend(n.list(f::EXTERN_BLOCK_MEMBERS).iter().map(name_of)),
            _ => out.push(name_of(n)),
        }
    }
    out.retain(|n| !n.is_empty());
    out
}

/// The names of the prelude (MOD-9), apart from the primitive types.
pub const PRELUDE: &[&str] = &[
    "Box", "Clone", "Copy", "Default", "DoubleEndedIterator", "Drop", "Eq", "ExactSizeIterator", "Fn", "FnMut", "FnOnce", "Format", "Hash", "IntoIterator", "Iterator", "Option", "Ord", "PartialEq", "PartialOrd",
    "Result", "Send", "Span", "SpanMut", "String", "Sync", "Vec", "assert", "trap",
];

/// Whether a name is a primitive type (chapter 04 §2) or in the prelude.
pub fn in_prelude(name: &str) -> bool {
    let integer = || {
        let digits = name.strip_prefix(['i', 'u'])?;
        let n: u32 = digits.parse().ok()?;
        ((1..=128).contains(&n) && n.to_string() == digits).then_some(())
    };
    matches!(name, "bool" | "char" | "str" | "f32" | "f64" | "isize" | "usize") || integer().is_some() || PRELUDE.contains(&name)
}

struct Walk {
    scopes: Vec<Vec<String>>,
    path: NodePath,
    out: Uses,
}

impl Walk {
    fn bind(&mut self, name: &str) {
        self.scopes.last_mut().expect("a scope is open").push(name.to_string());
    }
    fn bind_pattern(&mut self, n: &Node, field: usize) {
        if let Some(p) = n.node(field) {
            for name in bindings(p) {
                self.bind(name);
            }
        }
    }
    fn is_bound(&self, name: &str) -> bool {
        self.scopes.iter().any(|s| s.iter().any(|x| x == name))
    }
    fn take(&mut self, path: Vec<String>) {
        if !self.is_bound(&path[0]) {
            self.out.names.push(Use { path, node: self.path.clone() });
        }
    }

    /// Visits what a field holds.
    fn field(&mut self, n: &Node, field: usize) {
        let name = n.kind.info().fields[field].name;
        let (nodes, list) = match &n.fields[field] {
            Value::Node(c) => (std::slice::from_ref(&**c), false),
            Value::List(items) => (items.as_slice(), true),
            _ => return,
        };
        for (i, c) in nodes.iter().enumerate() {
            self.path.push(name, list.then_some(i));
            self.node(c);
            self.path.0.pop();
        }
    }

    fn all(&mut self, n: &Node) {
        for (i, fi) in n.kind.info().fields.iter().enumerate() {
            if matches!(fi.ty, FieldType::Node(_)) {
                self.field(n, i);
            }
        }
    }

    fn scope(&mut self, inside: impl FnOnce(&mut Walk)) {
        self.scopes.push(Vec::new());
        inside(self);
        self.scopes.pop();
    }

    /// The generic parameters of a declaration are in scope in all of it.
    fn generics(&mut self, n: &Node, field: usize) {
        for g in n.list(field) {
            let name = match g.kind {
                Kind::GenericType => g.text(f::GENERIC_TYPE_NAME),
                Kind::GenericConst => g.text(f::GENERIC_CONST_NAME),
                Kind::GenericItem => continue,
                _ => g.text(f::GENERIC_EFFECT_NAME),
            };
            self.bind(name.unwrap_or(""));
        }
    }

    fn params(&mut self, n: &Node, field: usize) {
        for p in n.params(field) {
            self.bind(if p.kind == Kind::ParamSelf { "self" } else { p.text(f::PARAM_NAME).unwrap_or("") });
        }
    }

    fn node(&mut self, n: &Node) {
        use Kind as K;
        match n.kind {
            K::Fn => self.scope(|w| {
                w.generics(n, f::FN_GENERICS);
                w.params(n, f::FN_PARAMS);
                w.all(n);
            }),
            K::Contract => self.scope(|w| {
                // `result` and `old` have a meaning in contracts (CTR-3, CTR-4).
                w.bind("result");
                w.bind("old");
                w.all(n);
            }),
            K::Struct => self.data(n, f::STRUCT_GENERICS),
            K::Enum => self.data(n, f::ENUM_GENERICS),
            K::Union => self.data(n, f::UNION_GENERICS),
            K::Trait => self.data(n, f::TRAIT_GENERICS),
            K::Impl => self.data(n, f::IMPL_GENERICS),
            K::TypeAlias => self.data(n, f::TYPE_ALIAS_GENERICS),
            K::Use => self.take(n.texts(f::USE_PATH).to_vec()),
            K::Block => self.scope(|w| w.all(n)),
            K::Let => {
                // A binding is in scope after its statement.
                self.all(n);
                self.bind_pattern(n, f::LET_PATTERN);
            }
            K::Var => {
                self.all(n);
                self.bind(n.text(f::VAR_NAME).unwrap_or(""));
            }
            K::For => {
                self.field(n, f::FOR_ITER);
                self.scope(|w| {
                    w.bind_pattern(n, f::FOR_PATTERN);
                    w.field(n, f::FOR_PATTERN);
                    w.field(n, f::FOR_BODY);
                });
            }
            K::Arm => self.scope(|w| {
                w.bind_pattern(n, f::ARM_PATTERN);
                w.all(n);
            }),
            K::Catch => {
                self.field(n, f::CATCH_VALUE);
                self.scope(|w| {
                    w.bind(n.text(f::CATCH_BINDER).unwrap_or(""));
                    w.field(n, f::CATCH_HANDLER);
                });
            }
            K::Closure => {
                self.field(n, f::CLOSURE_CAPTURES);
                self.scope(|w| {
                    w.params(n, f::CLOSURE_PARAMS);
                    for field in 0..n.fields.len() {
                        if field != f::CLOSURE_CAPTURES {
                            w.field(n, field);
                        }
                    }
                });
            }
            K::Capture => self.take(vec![n.text(f::CAPTURE_NAME).unwrap_or("").to_string()]),
            K::Name => self.take(vec![n.text(f::NAME_NAME).unwrap_or("").to_string()]),
            K::Dot => self.dot(n),
            K::TypePath => {
                let segments = n.list(f::TYPE_PATH_SEGMENTS);
                self.take(segments.iter().map(|s| s.text(f::SEGMENT_NAME).unwrap_or("").to_string()).collect());
                self.all(n);
            }
            K::PatPath => self.take(n.texts(f::PAT_PATH_PATH).to_vec()),
            K::PatCtor => {
                self.take(n.texts(f::PAT_CTOR_PATH).to_vec());
                self.all(n);
            }
            K::LenPath => self.take(n.texts(f::LEN_PATH_PATH).to_vec()),
            _ => self.all(n),
        }
    }

    fn data(&mut self, n: &Node, generics: usize) {
        self.scope(|w| {
            w.bind("Self");
            w.generics(n, generics);
            w.all(n);
        });
    }

    /// `a.b.c`: a path that starts at a name from outside, or members of a value.
    fn dot(&mut self, n: &Node) {
        let mut members = vec![n.text(f::DOT_MEMBER).unwrap_or("")];
        let mut base = n.node(f::DOT_BASE).expect("validated");
        let mut depth = 1;
        while base.kind == Kind::Dot {
            members.push(base.text(f::DOT_MEMBER).unwrap_or(""));
            base = base.node(f::DOT_BASE).expect("validated");
            depth += 1;
        }
        members.reverse();
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        (0..depth).for_each(|_| self.path.push("base", None));
        match base.text(f::NAME_NAME).filter(|name| base.kind == Kind::Name && !self.is_bound(name)) {
            Some(name) => {
                let mut path = vec![name.to_string()];
                path.extend(names(&members));
                self.take(path);
            }
            None => {
                self.out.members.extend(names(&members));
                self.node(base);
            }
        }
        (0..depth).for_each(|_| {
            self.path.0.pop();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> String {
        let file = crate::module(text).unwrap();
        let u = uses(&file.list(f::FILE_ITEMS)[0], None);
        let paths: Vec<String> = u.names.iter().map(|u| u.path.join(".")).collect();
        for x in &u.names {
            // Every path leads to a node of the declaration.
            x.node.get(&file.list(f::FILE_ITEMS)[0]).unwrap();
        }
        format!("{} | {}", paths.join(" "), u.members.join(" "))
    }

    #[test]
    fn locals_are_not_uses() {
        assert_eq!(names("fn f[T: Ord](a: T, n: u32) -> Vec[T] { let b = a; return g(b, n); }"), "Ord u32 Vec g | ");
        // A binding is visible after its statement, and only in its block.
        assert_eq!(names("fn f() { let a = a; if c { let d = a; } d(); }"), "a c d | ");
        assert_eq!(names("fn f() { for i in 0..n { use_it(i); } i; }"), "n use_it i | ");
        assert_eq!(names("fn f(x: u8) { match x { Option.some(y) if y > z => g(y), _ => {} } }"), "u8 Option.some z g | ");
        assert_eq!(names("fn f() { let v = h() catch e => g(e); e; }"), "h g e | ");
        assert_eq!(names("fn f(a: u8) { let c = fn [a, &b] (d: u8) { g(a, d, b); }; }"), "u8 b u8 g b | ");
        assert_eq!(names("fn f(x: u8) -> u8 requires x > lo ensures result > x { return x; }"), "u8 u8 lo | ");
    }

    #[test]
    fn members_of_values_are_kept_apart() {
        assert_eq!(names("fn f(s: Square) { Square.new(1).area(); s.side.pow(2); limits.MAX; }"), "Square Square.new limits.MAX | area pow side");
        assert_eq!(names("impl Shape for Square { fn area(&self) -> Self.Out { return self.side; } }"), "Shape Square | side");
        assert_eq!(names("use alloc.vec.Vec;"), "alloc.vec.Vec | ");
        assert_eq!(names("fn f(a: [u8; N], b: m.T[u8]) { let P(x, ..) = q; }"), "u8 N m.T u8 P q | ");
    }
}
