//! The library's source (`stdlib/`), built into the compiler, so that a compiler and its library
//! always belong together.

mod outline;

pub use outline::{about, for_programs, list_of_modules, outline, public};

use opoka_tree::Node;
use std::collections::HashMap;
use std::sync::OnceLock;

macro_rules! modules {
    ($($package:literal: $($name:literal)*;)* $(($path:literal, $file:literal))*) => {
        &[
            $($((concat!($package, ".", $name), include_str!(concat!("../../../../stdlib/", $package, "/src/", $name, ".op"))),)*)*
            $(($path, include_str!(concat!("../../../../stdlib/", $file, ".op"))),)*
        ]
    };
}

/// Every module of the library: its path and its text.
pub const MODULES: &[(&str, &str)] = modules! {
    "core": "alloc" "arch" "atomic" "build" "c" "cell" "checksum" "clone" "cmp" "date" "default" "float" "fmt" "hash" "hint" "iter" "marker" "math" "mem" "net" "num" "ops" "option" "ptr" "random" "range" "result" "simd" "span" "spin" "str" "support" "sync" "task" "time" "trap" "whole";
    "alloc": "allocators" "arc" "arena" "boxed" "btree" "c" "codec" "deque" "encoding" "global" "heap" "map" "path" "rc" "string" "vec";
    "std": "bench" "env" "fs" "io" "log" "net" "process" "random" "rt" "socket" "sync" "sys" "task" "test" "thread" "time" "windows";
    ("parse", "parse/src/parse") ("parse.args", "parse/src/args") ("parse.csv", "parse/src/csv") ("json", "json/src/json") ("compress.deflate", "compress/src/deflate") ("compress.gzip", "compress/src/gzip") ("compress.zlib", "compress/src/zlib")
    ("unicode", "unicode/src/unicode") ("unicode.normal", "unicode/src/normal") ("unicode.tables", "unicode/src/tables") ("unicode.tables_nf", "unicode/src/tables_nf")
    ("crypto.digest", "crypto/src/digest") ("crypto.sha2", "crypto/src/sha2") ("crypto.sha3", "crypto/src/sha3") ("crypto.hmac", "crypto/src/hmac")
    ("crypto.chacha20poly1305", "crypto/src/chacha20poly1305") ("crypto.field25519", "crypto/src/field25519") ("crypto.x25519", "crypto/src/x25519") ("crypto.ed25519", "crypto/src/ed25519") ("crypto.aes_gcm", "crypto/src/aes_gcm")
};

/// How many there are.
const COUNT: usize = MODULES.len();

pub struct Module {
    pub path: &'static str,
    pub text: &'static str,
    pub tree: Node,
    /// What its `@derive` attributes write.
    pub derived: Option<Node>,
}

impl Module {
    /// Whether it needs an operating system, as everything in `std` does.
    pub fn needs_a_system(&self) -> bool {
        self.path.starts_with("std.")
    }
}

/// What every program has: the prelude, what the language itself speaks of, and what these need.
const ALWAYS: [&str; 25] = [
    "alloc.boxed", "alloc.global", "alloc.string", "alloc.vec", "core.alloc", "core.clone", "core.cmp", "core.default", "core.fmt", "core.hash", "core.iter",
    "core.marker", "core.mem", "core.num", "core.ops", "core.option", "core.ptr", "core.range", "core.result", "core.span", "core.str", "core.support",
    "core.trap", "core.float", "std.rt",
];

/// Modules with functions of types that everybody can use without an import. They are read when a text has one of
/// their names after a point.
const ON_CALL: [&str; 2] = ["core.math", "core.whole"];

/// The public names in the modules `ON_CALL`, and which modules have them: `clamp` is there for whole numbers and for others.
fn on_call() -> &'static HashMap<String, Vec<usize>> {
    static NAMES: OnceLock<HashMap<String, Vec<usize>>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names: HashMap<String, Vec<usize>> = HashMap::new();
        for path in ON_CALL {
            let i = place(path).expect("a module of the library");
            for line in MODULES[i].1.lines() {
                let line = line.trim_start();
                if let Some(rest) = line.strip_prefix("pub fn ").or(line.strip_prefix("pub const ")) {
                    names.entry(rest[..word(rest)].to_string()).or_default().push(i);
                }
            }
        }
        names
    })
}

/// How many bytes at the beginning of a text belong to a name.
fn word(s: &str) -> usize {
    s.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count()
}

/// The modules that a program with these texts can speak of. Reading a module takes longer than checking a small program,
/// so the others are left alone. No text means all, and so does a path into the library that leads nowhere, because
/// then a message may have to say where the thing is.
pub fn needed(texts: &[&str]) -> Vec<&'static Module> {
    static READ: [OnceLock<Module>; COUNT] = [const { OnceLock::new() }; COUNT];
    let mut wanted = [false; COUNT];
    let mut open = Vec::new();
    let mut lost = texts.is_empty();
    let mut want = |i: usize, open: &mut Vec<usize>| if !std::mem::replace(&mut wanted[i], true) { open.push(i) };
    for path in ALWAYS {
        want(place(path).expect("a module of the library"), &mut open);
    }
    for text in texts {
        named(text, &mut |i| match i {
            Some(i) => want(i, &mut open),
            None => lost = true,
        });
    }
    while let Some(i) = open.pop() {
        named(MODULES[i].1, &mut |i| if let Some(i) = i { want(i, &mut open) });
    }
    let read = |i: usize| {
        let (path, text) = MODULES[i];
        // A test checks the form of these texts, so that no program has to wait for it.
        let tree = opoka_syntax::tree::build(&opoka_syntax::parser::parse(text), text).root;
        Module { path, text, derived: opoka_syntax::derive::expand(&tree), tree }
    };
    (0..MODULES.len()).filter(|i| lost || wanted[*i]).map(|i| READ[i].get_or_init(|| read(i))).collect()
}

fn place(path: &str) -> Option<usize> {
    MODULES.iter().position(|m| m.0 == path)
}

/// Calls `found` for each path into the library that stands in a text, with the module that it leads to.
fn named(text: &str, found: &mut dyn FnMut(Option<usize>)) {
    for package in ["core", "alloc", "std"] {
        for (at, _) in text.match_indices(package) {
            let rest = &text[at + package.len()..];
            let inside = text[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.');
            if let (false, Some(rest)) = (inside, rest.strip_prefix('.')) {
                let n = package.len() + 1 + word(rest);
                found(place(&text[at..at + n]));
            }
        }
    }
    for (at, _) in text.match_indices("use ") {
        let rest = &text[at + 4..];
        if ["core", "alloc", "std"].iter().any(|p| rest.starts_with(p)) {
            continue;
        }
        for (i, (path, _)) in MODULES.iter().enumerate() {
            if rest.strip_prefix(path).is_some_and(|after| after.starts_with([';', '.'])) {
                found(Some(i));
            }
        }
    }
    let called = on_call();
    for (at, _) in text.match_indices('.') {
        let rest = &text[at + 1..];
        if let Some(modules) = called.get(&rest[..word(rest)]) {
            modules.iter().for_each(|i| found(Some(*i)));
        }
    }
    // Derived code names the module, which comes after this.
    if text.contains("(Encode") || text.contains("(Decode") || text.contains(", Encode") || text.contains(", Decode") {
        found(place("alloc.codec"));
    }
    // Texts for C have their type from there.
    if text.contains("c\"") {
        found(place("core.c"));
    }
}

pub fn text(module: &str) -> Option<&'static str> {
    MODULES.iter().find(|m| m.0 == module).map(|m| m.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn only_what_is_named_is_read() {
        let names = |texts: &[&str]| needed(texts).iter().map(|m| m.path).collect::<Vec<_>>();
        let plain = names(&["fn main() {}"]);
        assert!(plain.contains(&"core.option") && plain.contains(&"alloc.vec") && !plain.contains(&"alloc.map") && !plain.contains(&"std.fs"), "{plain:?}");
        let more = names(&["use alloc.map.HashMap;\nuse std.fs;"]);
        assert!(more.contains(&"alloc.map") && more.contains(&"std.fs") && more.contains(&"alloc.path") && !more.contains(&"std.task"));
        // A path that leads nowhere can mean anything.
        assert_eq!(names(&["use std.collections.HashMap;"]).len(), MODULES.len());
        assert_eq!(names(&[]).len(), MODULES.len());
        // Whole numbers have a `clamp`, and others have one in another module.
        let both = names(&["fn f(x: f32) -> f32 { return x.clamp(0.0, 1.0); }"]);
        assert!(both.contains(&"core.math") && both.contains(&"core.whole"), "{both:?}");
    }

    #[test]
    fn every_file_is_here_and_in_order() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../stdlib");
        let mut files = BTreeSet::new();
        for package in ["core", "alloc", "std", "compress", "crypto", "json", "parse", "unicode"] {
            for f in std::fs::read_dir(root.join(package).join("src")).unwrap() {
                let file = f.unwrap().path();
                let name = file.file_stem().unwrap().to_str().unwrap();
                files.insert(if name == package { name.to_string() } else { format!("{package}.{name}") });
            }
        }
        assert_eq!(files, MODULES.iter().map(|m| m.0.to_string()).collect());
    }

    /// Each kind of processor has its own way to answer, and it answers for everything that the compiler knows.
    #[test]
    fn every_feature_is_asked_for() {
        let text = text("core.arch").unwrap();
        for f in opoka_target::FEATURES {
            let kinds = opoka_target::FEATURES.iter().filter(|g| g.name == f.name).count();
            assert_eq!(text.matches(&format!("feature_number(\"{}\")", f.name)).count(), kinds, "{}", f.name);
        }
    }

    #[test]
    fn the_library_is_in_canonical_form() {
        for (name, text) in MODULES {
            let checked = opoka_syntax::check::check(name, text);
            let structure = checked.diagnostics.iter().filter(|d| d.code != "FFI-1").map(|d| format!("{name}: {} {}", d.code, d.message)).collect::<Vec<_>>();
            assert_eq!(structure, Vec::<String>::new());
            assert!(opoka_syntax::print::print(&checked.tree) == *text, "{name} is not in canonical form");
        }
    }
    /// What hints about missing imports say is where things are. `WRITE=1` brings the list up to date.
    #[test]
    fn hints_have_the_names_of_the_library() {
        use opoka_tree::{field as f, Kind};
        let mut list = String::new();
        for (path, text) in for_programs() {
            let file = public(text);
            let name = |n: &Node| n.kind.info().fields.iter().position(|x| x.name == "name").and_then(|i| n.text(i)).map(String::from);
            let names: BTreeSet<String> = file.list(f::FILE_ITEMS).iter().filter(|n| n.kind != Kind::Use).filter_map(name).collect();
            list += &names.iter().fold(path.to_string(), |a, n| a + " " + n);
            list += "\n";
        }
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../opoka-syntax/src/library.txt");
        if std::env::var_os("WRITE").is_some() {
            std::fs::write(file, &list).unwrap();
        }
        assert_eq!(std::fs::read_to_string(file).unwrap_or_default(), list, "run this test with WRITE=1");
    }
}
