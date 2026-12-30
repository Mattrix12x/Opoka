//! Names that nothing declares (MOD-8). A bare name is a local, an item of the module, an import or
//! in the prelude; there is nowhere else for it to come from. The first name of a longer path may
//! also be a package, which only the manifest knows, unless it is spelled like a type.

use crate::names::{bindings, in_prelude, own_names, uses, PRELUDE};
use opoka_diag::{Diagnostic, Fix, Grade, Replacement};
use opoka_tree::path::walk;
use opoka_tree::{field as f, Kind, Node};
use std::collections::BTreeSet;

pub fn check(text: &str, file: &Node) -> Vec<Diagnostic> {
    let own: BTreeSet<&str> = own_names(file).into_iter().collect();
    let items = file.list(f::FILE_ITEMS);
    // What a declaration that did not parse would have declared is not known.
    let raw = items.iter().filter(|n| n.kind == Kind::Error).filter_map(|n| n.text(f::ERROR_RAW));
    let blocks = items.iter().filter(|n| n.kind == Kind::ExternBlock).flat_map(|n| n.list(f::EXTERN_BLOCK_MEMBERS));
    let broken = blocks.filter(|n| n.kind == Kind::Error).filter_map(|n| n.text(f::ERROR_RAW));
    let word = |c: char| !(c.is_ascii_alphanumeric() || c == '_');
    let mut unknown: BTreeSet<&str> = raw.chain(broken).flat_map(|t| t.split(word)).collect();
    // `use screen;` names no module, which is said there. One of this package has a longer path.
    unknown.extend(items.iter().filter(|n| n.kind == Kind::Use).map(|n| n.texts(f::USE_PATH)).filter(|p| p.len() == 1).map(|p| p[0].as_str()));
    let mut out = Vec::new();
    for item in items.iter().filter(|n| !matches!(n.kind, Kind::Use | Kind::Error)) {
        for u in uses(item, None).names {
            let name = u.path[0].as_str();
            let decided = u.path.len() == 1 || name.starts_with(|c: char| c.is_ascii_uppercase());
            if !decided || own.contains(name) || in_prelude(name) || unknown.contains(name) {
                continue;
            }
            let at = u.node.get(item).expect("the path was made from this item");
            if at.kind == Kind::Capture {
                continue; // SYN-37 reports it
            }
            let start = at.span.start as usize;
            // A member of an impl is addressed on its own.
            let skip = u.node.0.first().is_some_and(|s| s.field == "members") as usize;
            let node = opoka_tree::path::NodePath(u.node.0[skip..].to_vec());
            let mut d = Diagnostic::error("MOD-8", start, start + name.len(), format!("nothing named `{name}` is declared, imported or in the prelude"));
            d.node = Some(node.to_string()).filter(|p| !p.is_empty());
            advise(&mut d, text, file, item, name, &own);
            out.push(d);
        }
    }
    out
}

/// The modules of the library that programs use, each with the names that it has for them. A test compares it with the library.
const LIBRARY: &str = include_str!("library.txt");

/// All that programs can import from the library.
pub fn library() -> impl Iterator<Item = String> {
    LIBRARY.lines().flat_map(|l| {
        let (module, names) = l.split_once(' ').unwrap_or((l, ""));
        std::iter::once(module.to_string()).chain(names.split_whitespace().map(move |n| format!("{module}.{n}")))
    })
}

/// Types of one word that a program means if it says no more. `Level` or `Record` may be its own type that is missing.
const PLAIN: [&str; 32] = [
    "Arc", "Arena", "Atomic", "Barrier", "Box", "Cell", "Chars", "Condvar", "Duration", "File", "Instant", "Integer", "Mutex", "Peekable", "Permit", "Ptr", "Range", "Rc", "Receiver",
    "Ref", "Reverse", "Semaphore", "Sender", "Stdin", "Stdout", "String", "Vec", "Volatile", "Waker", "Weak", "Ordering", "Formatter",
];

/// Whether a name can only be that of the library: a well-known type, or one of several words, such as `BufWriter`.
fn is_distinct(name: &str) -> bool {
    let capitals = name.chars().filter(char::is_ascii_uppercase).count();
    PLAIN.contains(&name) || name.starts_with(|c: char| c.is_ascii_uppercase()) && capitals > 1 && name.len() > 3
}

/// Names from other languages, with what they are here. The flag marks those that stand for
/// exactly this.
const FOREIGN: [(&str, &str, bool); 23] = [
    ("None", "Option.none", true), ("Some", "Option.some", true), ("none", "Option.none", true), ("some", "Option.some", true), ("null", "Option.none", false), ("nullptr", "Option.none", false),
    ("nil", "Option.none", false), ("NULL", "Option.none", false), ("True", "true", true), ("False", "false", true), ("panic", "trap", false),
    ("abort", "trap", false), ("int", "i32", false), ("float", "f32", false), ("double", "f64", false), ("boolean", "bool", true), ("string", "str", false),
    ("byte", "u8", true), ("uint", "u32", false), ("long", "i64", false), ("short", "i16", false), ("size_t", "usize", true), ("uint8_t", "u8", true),
];

/// The problem of a name that nothing declares, at a place in an item. `sure` is the module that it can only mean.
pub fn unknown(text: &str, file: &Node, item: &Node, name: &str, start: usize, sure: Option<&str>) -> Diagnostic {
    let mut d = Diagnostic::error("MOD-8", start, start + name.len(), format!("nothing named `{name}` is declared, imported or in the prelude"));
    match sure {
        Some(path) => d.fixes.push(import(text, file, path, Grade::Auto)),
        None => advise(&mut d, text, file, item, name, &own_names(file).into_iter().collect()),
    }
    d
}

/// The fix that adds an import, where the canonical form has it.
pub fn import(text: &str, file: &Node, path: &str, grade: Grade) -> Fix {
    let items = file.list(f::FILE_ITEMS);
    let of = |n: &Node| n.texts(f::USE_PATH).join(".");
    let uses: Vec<&Node> = items.iter().filter(|n| n.kind == Kind::Use).collect();
    let line = |at: usize| text[..at].rfind('\n').map_or(0, |i| i + 1);
    let (at, new) = match (uses.iter().find(|n| of(n).as_str() > path), uses.last()) {
        (Some(next), _) => (line(next.span.start as usize), format!("use {path};\n")),
        (None, Some(last)) => match text[last.span.end as usize..].find('\n') {
            Some(i) => (last.span.end as usize + i + 1, format!("use {path};\n")),
            None => (text.len(), format!("\nuse {path};\n")),
        },
        // In front of the first item, with the comments that belong to it.
        (None, None) => {
            let mut at = line(items.first().map_or(0, |n| n.span.start as usize));
            while let Some(before) = text[..at].strip_suffix('\n') {
                let start = before.rfind('\n').map_or(0, |i| i + 1);
                let l = before[start..].trim_start();
                if !l.starts_with("//") || l.starts_with("//!") {
                    break;
                }
                at = start;
            }
            (at, format!("use {path};\n\n"))
        }
    };
    Fix { title: format!("import `{path}`"), grade, replace: vec![Replacement { start: at, end: at, text: new }] }
}

/// The names of variables and parameters that can be used at a place in a node.
fn visible<'t>(n: &'t Node, at: u32, out: &mut BTreeSet<&'t str>) {
    out.extend(if n.kind == Kind::Catch { n.text(f::CATCH_BINDER) } else { None });
    for c in n.children() {
        if c.span.start <= at && at < c.span.end {
            visible(c, at, out);
        } else if c.span.end <= at {
            match (n.kind, c.kind) {
                (_, Kind::Param | Kind::GenericType | Kind::GenericConst) | (Kind::Block, Kind::Var) => {
                    out.insert(crate::decl::name_of(c));
                }
                (Kind::Block, Kind::Let) => out.extend(c.node(f::LET_PATTERN).map(bindings).unwrap_or_default()),
                (Kind::For | Kind::Arm, _) => out.extend(bindings(c)),
                _ => {}
            }
        }
    }
}

fn advise(d: &mut Diagnostic, text: &str, file: &Node, item: &Node, name: &str, own: &BTreeSet<&str>) {
    let mut offer = |title: String, grade: Grade, start: usize, end: usize, text: String| {
        d.fixes.push(Fix { title, grade, replace: vec![Replacement { start, end, text }] });
    };
    if let Some((_, here, exact)) = FOREIGN.iter().find(|x| x.0 == name) {
        offer(format!("write `{here}`"), if *exact { Grade::Auto } else { Grade::Review }, d.start, d.end, here.to_string());
        if matches!(name, "null" | "nullptr" | "NULL") {
            d.hint("`Option.none` is an optional value that is not there; a raw pointer that leads nowhere is `Ptr.null()` or `PtrMut.null()`");
        }
        return;
    }
    match name {
        "Ok" | "ok" => return d.hint("a function returns its value itself, as in `return x;`; it is declared `fails E`, without `Result`"),
        "Err" | "err" => return d.hint("a function fails with `fail e;`; it is declared `fails E`, without `Result`"),
        "self" => return d.hint("only a method has `self`; give the function a receiver, `&self` or `&mut self`, in an impl"),
        "Self" => return d.hint("`Self` is the type of an impl or a trait, and this is in neither"),
        "print" | "println" | "eprint" | "eprintln" | "printf" => {
            d.hint("output is written through `std.io`; a function that writes has the effect `io`");
            if name != "printf" {
                d.fixes.push(import(text, file, &format!("std.io.{name}"), Grade::Review));
            }
            return;
        }
        "drop" => return d.hint("`let _ = x;` ends `x` here, with all that it holds"),
        "min" | "max" => return d.hint(format!("numbers have this as a method: `a.{name}(b)`")),
        "abs" | "sqrt" | "sin" | "cos" | "tan" | "exp" | "ln" | "log2" | "log10" | "floor" | "ceil" | "round" => return d.hint(format!("numbers have this as a method: `a.{name}()`")),
        "len" => return d.hint("this is a method: `x.len()`"),
        _ => {}
    }
    // A small letter begins a function, if it is called, or a module, if something of it is meant. Otherwise a variable is missing.
    let capital = name.starts_with(|c: char| c.is_ascii_uppercase());
    let (called, inside) = (text[d.end..].starts_with(['(', '[']), text[d.end..].starts_with('.'));
    let is_module = |p: &str| LIBRARY.lines().any(|l| l.split(' ').next() == Some(p));
    let mut there: Vec<String> = library().filter(|p| p.rsplit('.').next() == Some(name) && (capital || if is_module(p) { inside } else { called })).collect();
    let common = there.len() > 2;
    // The order of two values is meant, unless there is something that threads share.
    if name == "Ordering" && !text.contains("Atomic") {
        there.retain(|p| p == "core.cmp.Ordering");
    }
    // Where threads and tasks have a type of the same name, the module that the file uses already decides.
    let module = |p: &str| p.rsplit_once('.').map(|x| x.0.to_string());
    let used = |p: &str| file.list(f::FILE_ITEMS).iter().filter(|n| n.kind == Kind::Use).any(|n| {
        let path = n.texts(f::USE_PATH).join(".");
        module(p).is_some_and(|m| path == m || module(&path) == Some(m))
    });
    if there.len() > 1 && there.iter().any(|p| used(p)) {
        there.retain(|p| used(p));
    }
    if !there.is_empty() {
        if there.len() > 3 {
            let places: Vec<String> = there.iter().filter_map(|p| module(p)).map(|m| format!("`{m}`")).collect();
            return d.hint(format!("the library has this in {}; import the one that is meant", places.join(", ")));
        }
        let grade = if there.len() == 1 && (is_distinct(name) || capital && !common && used(&there[0])) { Grade::Auto } else { Grade::Review };
        d.fixes.extend(there.iter().map(|path| import(text, file, path, grade)));
        return;
    }
    // A pattern takes such a name for a constant.
    let mut matched = false;
    walk(item, &mut |_, n| matched |= matches!(n.kind, Kind::PatPath) && crate::print::print_flat(n) == name);
    if matched && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
        return d.hint(format!("only constants are written in capital letters; a variable is called `{}`", name.to_ascii_lowercase()));
    }
    // A name that is almost the same.
    let mut local = BTreeSet::new();
    visible(item, d.start as u32, &mut local);
    let known = own.iter().copied().chain(PRELUDE.iter().copied()).chain(local.iter().copied());
    // Any other letter is as near to a name of one letter.
    let most = [0, 0, 1, 1, 1].get(name.len()).copied().unwrap_or(2);
    let near: Vec<(usize, &str)> = known.filter(|k| *k != name).map(|k| (distance(name, k), k)).filter(|x| x.0 <= most).collect();
    let best = near.iter().map(|x| x.0).min();
    // Almost the name of a type in the library. What is at hand comes first.
    if capital && name.len() > 4 {
        let mut far: Vec<(usize, String)> = library().filter_map(|p| {
            let last = p.rsplit('.').next().filter(|l| is_distinct(l))?;
            Some((if last.eq_ignore_ascii_case(name) { 1 } else { distance(name, last) }, p))
        }).filter(|x| x.0 <= most && best.is_none_or(|b| x.0 < b)).collect();
        far.sort();
        if let Some((_, path)) = far.first().filter(|f| far.get(1).is_none_or(|g| g.0 > f.0)) {
            let last = path.rsplit('.').next().unwrap_or_default();
            let mut fix = import(text, file, path, Grade::Review);
            fix.title = format!("write `{last}`, and import `{path}`");
            fix.replace.push(Replacement { start: d.start, end: d.end, text: last.into() });
            d.fixes.push(fix);
            return;
        }
    }
    if let [(_, one)] = near.iter().filter(|x| Some(x.0) == best).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()[..] {
        offer(format!("write `{one}`"), Grade::Review, d.start, d.end, one.to_string());
        return;
    }
    if inside && !capital {
        return d.hint(format!("declare it, or import it with `use`; a module of this package is imported by its whole path, as in `use package.{name};`"));
    }
    d.hint("declare it, or import it with `use`");
}

/// The number of characters to insert, remove, replace or swap to turn one name into another.
pub fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![(0..=b.len()).collect::<Vec<usize>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let same = a[i - 1] != b[j - 1];
            let mut best = (rows[i - 1][j - 1] + same as usize).min(rows[i - 1][j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_compared_by_their_edits() {
        assert_eq!(distance("count", "count"), 0);
        assert_eq!(distance("cuont", "count"), 1);
        assert_eq!(distance("cont", "count"), 1);
        assert_eq!(distance("", "abc"), 3);
    }
}
