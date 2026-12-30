//! DeclPaths (REP-8, REP-9): the names of a module's declarations, by which edits address them.

use crate::print::print_flat;
use opoka_tree::path::At;
use opoka_tree::{field as f, Kind, Node, Span};

/// Where a declaration is in its module's tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// `items[i]`
    Item(usize),
    /// `items[i]/members[j]`, in an impl, a trait or an `extern` block
    Member(usize, usize),
}

impl Place {
    /// The steps from the module's node to the declaration.
    pub fn steps(self, file: &Node) -> Vec<At> {
        match self {
            Place::Item(i) => vec![(f::FILE_ITEMS, Some(i))],
            Place::Member(i, j) => {
                let members = match file.list(f::FILE_ITEMS)[i].kind {
                    Kind::Impl => f::IMPL_MEMBERS,
                    Kind::Trait => f::TRAIT_MEMBERS,
                    _ => f::EXTERN_BLOCK_MEMBERS,
                };
                vec![(f::FILE_ITEMS, Some(i)), (members, Some(j))]
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Decl<'t> {
    pub path: String,
    pub place: Place,
    pub node: &'t Node,
}

/// The value of a node's `name` field, which every named declaration has.
pub fn name_of(n: &Node) -> &str {
    n.kind.info().fields.iter().position(|fi| fi.name == "name").and_then(|k| n.text(k)).unwrap_or("")
}

/// The last part of a member's path. Members that did not parse are numbered.
fn member(n: &Node, errors: &mut usize) -> String {
    if n.kind != Kind::Error {
        return name_of(n).to_string();
    }
    *errors += 1;
    format!("error.{}", *errors - 1)
}

/// The generic parameters of an inherent impl, if they say more than names. They tell apart the
/// impls of one type that hold under different bounds.
fn conditions(item: &Node) -> String {
    let generics = item.list(f::IMPL_GENERICS);
    let plain = |g: &Node| match g.kind {
        Kind::GenericType => !g.flag(f::GENERIC_TYPE_REF) && !g.flag(f::GENERIC_TYPE_LINEAR) && g.list(f::GENERIC_TYPE_BOUNDS).is_empty(),
        Kind::GenericItem => false,
        _ => true,
    };
    if generics.iter().all(plain) {
        return String::new();
    }
    format!("[{}]", generics.iter().map(print_flat).collect::<Vec<_>>().join(", "))
}

/// Every declaration of a module, in source order, with its DeclPath. `module` is the module's
/// path, such as `geometry` or `std.io`.
pub fn decls<'t>(module: &str, file: &'t Node) -> Vec<Decl<'t>> {
    let mut out = Vec::new();
    let (mut externs, mut errors) = (0, 0);
    for (i, item) in file.list(f::FILE_ITEMS).iter().enumerate() {
        let mut push = |path: String, place: Place, node: &'t Node| out.push(Decl { path, place, node });
        match item.kind {
            Kind::Use => {
                let name = item.text(f::USE_ALIAS).or(item.texts(f::USE_PATH).last().map(String::as_str)).unwrap_or("");
                push(format!("{module}.use.{name}"), Place::Item(i), item);
            }
            Kind::Impl => {
                let target = item.node(f::IMPL_TARGET).map(print_flat).unwrap_or_default();
                let (path, members) = match item.node(f::IMPL_TRAIT) {
                    Some(t) => {
                        let p = format!("{module}.{target}.{}", print_flat(t));
                        (p.clone(), p)
                    }
                    None => (format!("{module}.{target}.impl{}", conditions(item)), format!("{module}.{target}")),
                };
                push(path, Place::Item(i), item);
                let mut errors = 0;
                for (j, m) in item.list(f::IMPL_MEMBERS).iter().enumerate() {
                    push(format!("{members}.{}", member(m, &mut errors)), Place::Member(i, j), m);
                }
            }
            Kind::Trait => {
                let path = format!("{module}.{}", name_of(item));
                let mut errors = 0;
                for (j, m) in item.list(f::TRAIT_MEMBERS).iter().enumerate() {
                    push(format!("{path}.{}", member(m, &mut errors)), Place::Member(i, j), m);
                }
                push(path, Place::Item(i), item);
            }
            Kind::ExternBlock => {
                push(format!("{module}.extern.{externs}"), Place::Item(i), item);
                externs += 1;
                for (j, m) in item.list(f::EXTERN_BLOCK_MEMBERS).iter().enumerate() {
                    push(format!("{module}.{}", member(m, &mut errors)), Place::Member(i, j), m);
                }
            }
            _ => push(format!("{module}.{}", member(item, &mut errors)), Place::Item(i), item),
        }
    }
    out.sort_by_key(|d| match d.place {
        Place::Item(i) => (i, 0),
        Place::Member(i, j) => (i, j + 1),
    });
    out
}

/// The place of the declaration a DeclPath names. Two declarations with one path are an error
/// the compiler reports (REP-9); an edit cannot address either.
pub fn find(module: &str, file: &Node, path: &str) -> Result<Place, String> {
    let found: Vec<Place> = decls(module, file).into_iter().filter(|d| d.path == path).map(|d| d.place).collect();
    match found.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!("no declaration is named `{path}`")),
        many => Err(format!("`{path}` names {} declarations, so it addresses none (REP-9)", many.len())),
    }
}

/// Where a word stands in a part of a text, if it does.
pub fn word_in(text: &str, at: Span, word: &str) -> Option<Span> {
    let part = text.get(at.start as usize..at.end as usize)?;
    let edge = |c: Option<char>| !c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let i = part.match_indices(word).map(|x| x.0).find(|i| !word.is_empty() && edge(part[..*i].chars().next_back()) && edge(part[i + word.len()..].chars().next()) && !part[..*i].lines().last().unwrap_or("").trim_start().starts_with("//"))?;
    Some(Span { start: at.start + i as u32, end: at.start + (i + word.len()) as u32 })
}

/// Where the name of a declaration is, or all of it if it has none.
pub fn name_span(text: &str, n: &Node) -> Span {
    let fields = n.kind.info().fields;
    let name = fields.iter().position(|x| x.name == "name").and_then(|i| n.text(i)).unwrap_or("");
    // The attributes before it can have the same word.
    let attributes = if fields.first().is_some_and(|x| x.name == "attrs") { n.list(0) } else { &[] };
    let start = attributes.last().map_or(n.span.start, |a| a.span.end);
    word_in(text, Span { start, end: n.span.end }, name).unwrap_or(n.span)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impls_with_different_bounds_have_different_paths() {
        let text = "impl[T] Bag[T] {\n}\n\nimpl[ref T: Eq + Hash, const N: usize] Bag[T] {\n    fn has() {\n    }\n}\n";
        let tree = crate::check::check("sets", text).tree;
        let paths: Vec<String> = decls("sets", &tree).into_iter().map(|d| d.path).collect();
        assert_eq!(paths, ["sets.Bag[T].impl", "sets.Bag[T].impl[ref T: Eq + Hash, const N: usize]", "sets.Bag[T].has"]);
    }

    #[test]
    fn every_kind_of_declaration_has_its_path() {
        let text = "use alloc.vec.Vec;\nuse core.fmt as f;\n\npub fn area() {\n}\n\nstruct Square {\n}\n\n\
                    impl Square {\n    fn new() {\n    }\n}\n\nimpl Shape for Square {\n    fn area() {\n    }\n}\n\n\
                    impl fmt.Format for Vec[u8] {\n}\n\ntrait Shape {\n    type Unit;\n}\n\nextern \"c\" {\n    fn write();\n}\n";
        let file = crate::module(text).unwrap();
        let paths: Vec<String> = decls("geometry", &file).into_iter().map(|d| d.path).collect();
        assert_eq!(
            paths,
            [
                "geometry.use.Vec",
                "geometry.use.f",
                "geometry.area",
                "geometry.Square",
                "geometry.Square.impl",
                "geometry.Square.new",
                "geometry.Square.Shape",
                "geometry.Square.Shape.area",
                "geometry.Vec[u8].fmt.Format",
                "geometry.Shape",
                "geometry.Shape.Unit",
                "geometry.extern.0",
                "geometry.write",
            ]
        );
        assert_eq!(find("geometry", &file, "geometry.Square.Shape.area"), Ok(Place::Member(5, 0)));
        assert!(find("geometry", &file, "geometry.nothing").is_err());
    }
}
