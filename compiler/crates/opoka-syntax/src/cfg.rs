//! Conditional compilation: which declarations a target includes (CMP-7).

pub use opoka_target::{Build, Target};
use opoka_target::FEATURES;
use opoka_tree::{field as f, Kind, Node, Span, Value};

/// The systems that a program can ask for, also those that this compiler makes no code for. Another name is a mistake that nobody would notice: the code
/// behind it would be nowhere.
const SYSTEMS: [&str; 5] = ["linux", "macos", "windows", "wasi", "none"];

const ARCHITECTURES: [&str; 4] = ["x86_64", "aarch64", "riscv64", "wasm64"];

fn one_of<'t>(known: &[&str], name: &'t str, what: &str) -> Result<&'t str, String> {
    if known.contains(&name) {
        return Ok(name);
    }
    Err(format!("there is no {what} `{name}`; they are {}", known.join(", ")))
}

/// Whether a predicate holds for a build, or the part of it that is no predicate and why.
pub fn holds(p: &Node, build: &Build) -> Result<bool, (Span, String)> {
    if p.kind != Kind::AttrWord {
        return Err((p.span, "a predicate is a word, such as `test`, or a word with its value, such as `os(\"linux\")`".into()));
    }
    let name = p.text(f::ATTR_WORD_NAME).unwrap_or("");
    let args = p.list(f::ATTR_WORD_ARGS);
    let string = || match args {
        [a] if a.kind == Kind::AttrStr => Ok(a.text(f::ATTR_STR_VALUE).unwrap_or("").trim_matches('"')),
        _ => Err((p.span, format!("`{name}` takes one string, as in `{name}(\"..\")`"))),
    };
    let all = || args.iter().map(|a| holds(a, build)).collect::<Result<Vec<bool>, _>>();
    let target = build.target;
    match name {
        "os" => Ok(one_of(&SYSTEMS, string()?, "system").map_err(|e| (p.span, e))? == target.system.name()),
        "arch" => Ok(one_of(&ARCHITECTURES, string()?, "architecture").map_err(|e| (p.span, e))? == target.arch.name()),
        "pointer_width" => match args {
            [a] if a.kind == Kind::AttrInt => Ok(a.text(f::ATTR_INT_VALUE).and_then(|v| v.parse().ok()) == Some(target.pointer_width())),
            _ => Err((p.span, "`pointer_width` takes a number, as in `pointer_width(64)`".into())),
        },
        "target_feature" => {
            let name = string()?;
            if !FEATURES.iter().any(|f| f.name == name) {
                return Err((p.span, format!("no processor that this compiler knows has a feature `{name}`")));
            }
            Ok(build.features.has(name))
        }
        "feature" => {
            let name = string()?;
            match (build.package(), &build.here) {
                (Some(own), _) if own.declared.contains(name) => Ok(own.features.contains(name)),
                (Some(own), Some(here)) => {
                    let known: Vec<String> = own.declared.iter().map(|x| format!("`{x}`")).collect();
                    let known = if known.is_empty() { "no features".to_string() } else { known.join(", ") };
                    Err((p.span, format!("the manifest of `{here}` does not declare the feature `{name}`; it has {known}")))
                }
                _ => Err((p.span, format!("there is no package manifest that declares the feature `{name}`"))),
            }
        }
        "test" if args.is_empty() => Ok(build.test),
        "all" => Ok(all()?.into_iter().all(|x| x)),
        "any" => Ok(all()?.into_iter().any(|x| x)),
        "none" => Ok(!all()?.into_iter().any(|x| x)),
        _ => {
            let known = "os, arch, pointer_width, target_feature, feature, test, all, any and none";
            let what = if matches!(name, "debug" | "release" | "opt_level" | "debug_assertions") { ": nothing depends on the build mode" } else { "" };
            Err((p.span, format!("there is no predicate `{}`{what}; the predicates are {known}", name)))
        }
    }
}

/// The predicates of a declaration, a field or a variant.
pub fn predicates(n: &Node) -> impl Iterator<Item = &Node> {
    let first = n.kind.info().fields.first().is_some_and(|x| x.name == "attrs");
    let attrs = if first { n.list(0) } else { &[] };
    attrs.iter().filter(|a| a.text(f::ATTR_NAME) == Some("cfg")).flat_map(|a| a.list(f::ATTR_ARGS))
}

/// Whether a build includes a declaration, a field or a variant. A predicate that means nothing is
/// reported elsewhere, and excludes nothing.
pub fn included(n: &Node, build: &Build) -> bool {
    predicates(n).all(|p| holds(p, build).unwrap_or(true))
}

/// A tree without what the build excludes, or `None` if it includes everything.
pub fn select(tree: &Node, build: &Build) -> Option<Node> {
    fn everything(n: &Node, build: &Build) -> bool {
        n.children().all(|c| included(c, build) && (!nests(c.kind) || everything(c, build)))
    }
    fn prune(n: &mut Node, build: &Build) {
        for v in &mut n.fields {
            if let Value::List(items) = v {
                items.retain(|c| included(c, build));
                items.iter_mut().filter(|c| nests(c.kind)).for_each(|c| prune(c, build));
            }
        }
    }
    if everything(tree, build) {
        return None;
    }
    let mut out = tree.clone();
    prune(&mut out, build);
    Some(out)
}

/// Whether a node can have parts with predicates of their own.
fn nests(k: Kind) -> bool {
    matches!(k, Kind::Struct | Kind::Enum | Kind::Union | Kind::Trait | Kind::Impl | Kind::ExternBlock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_choose_their_declarations() {
        let text = "@cfg(os(\"linux\"))\nfn a() {\n}\n\n@cfg(none(os(\"linux\")))\nfn a() {\n}\n\n@cfg(all(test, pointer_width(64)))\nfn b() {\n}\n\nstruct S {\n    @cfg(any(arch(\"riscv64\"), test))\n    x: u32,\n    y: u32,\n}\n";
        let tree = crate::module(text).unwrap();
        let on = |name, test| select(&tree, &Build::new(Target::named(name).unwrap(), test)).unwrap();
        let (linux, bare) = (on("x86_64-linux", true), on("aarch64-none", false));
        assert_eq!(linux.list(f::FILE_ITEMS).len(), 3);
        assert_eq!(bare.list(f::FILE_ITEMS).len(), 2);
        assert_eq!(linux.list(f::FILE_ITEMS)[2].list(f::STRUCT_FIELDS).len(), 2);
        assert_eq!(bare.list(f::FILE_ITEMS)[1].list(f::STRUCT_FIELDS).len(), 1);
        assert!(select(&crate::module("fn a() {\n}\n").unwrap(), &Build::host(true)).is_none());
        // What the processor has.
        let tree = crate::module("@cfg(target_feature(\"avx2\"))\nfn a() {\n}\n\n@cfg(arch(\"aarch64\"))\nfn b() {\n}\n").unwrap();
        let count = |b: &Build| select(&tree, b).map_or(2, |t| t.list(f::FILE_ITEMS).len());
        let mut b = Build::new(Target::named("x86_64-linux").unwrap(), true);
        assert_eq!(count(&b), 0);
        b.features.add(b.target, "avx2").unwrap();
        assert_eq!((count(&b), count(&Build::new(Target::named("aarch64-linux").unwrap(), true))), (1, 1));
    }
}
