//! `opoka.toml`, which says what a package is and what it needs (MOD-1).

use crate::version::Version;
use opoka_diag::{Diagnostic, Fix, Grade, Replacement};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use toml_edit::{Document, Item, TableLike, Value};

pub const NAME: &str = "opoka.toml";
pub const LANGUAGE: &str = "0.1";

/// Packages that come with the compiler. No other package can have one of their names.
pub const BUILT_IN: [&str; 8] = ["core", "alloc", "std", "compress", "crypto", "json", "parse", "unicode"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Library,
    Executable,
}

/// Where a package comes from.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum From {
    /// A directory, from the one of the manifest. Its files are used as they are now.
    Path(String),
    /// A Git repository, whose tag `v1.2.0` is version `1.2.0`.
    Git(String),
}

#[derive(Clone, Debug)]
pub struct Dependency {
    pub from: From,
    /// The oldest version that will do. A path needs none.
    pub version: Option<Version>,
    pub features: Vec<String>,
    /// Without the features that the package turns on by itself.
    pub plain: bool,
    /// Where it stands in the manifest.
    pub span: Range<usize>,
}

#[derive(Clone, Debug)]
pub struct Manifest {
    pub name: String,
    pub version: Version,
    pub kind: Kind,
    pub unsafe_code: bool,
    pub effects: Option<BTreeSet<String>>,
    pub about: Option<String>,
    pub fuel: Option<u64>,
    pub targets: Vec<String>,
    /// Libraries of the system that its foreign functions are in (FFI-6).
    pub link: Vec<String>,
    /// Files that it embeds, as patterns.
    pub inputs: Vec<String>,
    /// Each feature with those of the package that it turns on as well.
    pub features: BTreeMap<String, Vec<String>>,
    pub dependencies: BTreeMap<String, Dependency>,
    /// Lints that are off or errors, with their levels.
    pub lints: BTreeMap<String, String>,
    pub name_span: Range<usize>,
}

/// The parts of a manifest and what each may hold.
const TABLES: [&str; 5] = ["package", "dependencies", "features", "build", "lints"];
const PACKAGE: [&str; 7] = ["name", "version", "language", "kind", "unsafe", "effects", "about"];
const BUILD: [&str; 4] = ["inputs", "link", "targets", "fuel"];
const DEPENDENCY: [&str; 5] = ["path", "git", "version", "features", "default"];
const EFFECTS: [&str; 5] = ["alloc", "block", "io", "suspend", "trap"];

struct Reader {
    out: Vec<Diagnostic>,
}

impl Reader {
    fn say(&mut self, code: &'static str, at: Option<Range<usize>>, message: impl Into<String>) -> &mut Diagnostic {
        let at = at.unwrap_or(0..0);
        self.out.push(Diagnostic::error(code, at.start, at.end, message));
        self.out.last_mut().expect("just added")
    }

    /// Reports keys that mean nothing, with the nearest that does.
    fn known(&mut self, table: &dyn TableLike, name: &str, keys: &[&str]) {
        for (key, item) in table.iter() {
            if keys.contains(&key) {
                continue;
            }
            let at = table.key(key).and_then(|k| k.span()).or(item.span());
            let near = keys.iter().map(|k| (distance(key, k), k)).filter(|x| x.0 <= 2).min();
            let d = self.say("MOD-1", at.clone(), format!("{name} has no `{key}`"));
            d.hint(format!("it can have {}", keys.join(", ")));
            if let (Some((_, k)), Some(at)) = (near, at) {
                d.fixes.push(Fix { title: format!("write `{k}`"), grade: Grade::Review, replace: vec![Replacement { start: at.start, end: at.end, text: k.to_string() }] });
            }
        }
    }

    fn text(&mut self, item: Option<&Item>, what: &str) -> Option<String> {
        let item = item?;
        if item.as_str().is_none() {
            self.say("MOD-1", item.span(), format!("{what} is a text in quotes"));
        }
        item.as_str().map(str::to_string)
    }

    fn flag(&mut self, item: Option<&Item>, what: &str) -> Option<bool> {
        let item = item?;
        if item.as_bool().is_none() {
            self.say("MOD-1", item.span(), format!("{what} is `true` or `false`"));
        }
        item.as_bool()
    }

    fn list(&mut self, item: Option<&Item>, what: &str) -> Option<Vec<(String, Option<Range<usize>>)>> {
        let item = item?;
        let all = item.as_array().map(|a| a.iter().map(|v| v.as_str().map(|s| (s.to_string(), v.span()))).collect::<Option<Vec<_>>>());
        if let Some(Some(list)) = all {
            return Some(list);
        }
        self.say("MOD-1", item.span(), format!("{what} is a list of texts, such as `[\"a\", \"b\"]`"));
        None
    }

    fn version(&mut self, item: Option<&Item>, what: &str) -> Option<Version> {
        let text = self.text(item, what)?;
        text.parse().map_err(|e: String| self.say("MOD-19", item.and_then(Item::span), e)).ok()
    }
}

/// How many letters have to change to make one word of another.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let new = (before + (x != *y) as usize).min(row[j] + 1).min(row[j + 1] + 1);
            before = std::mem::replace(&mut row[j + 1], new);
        }
    }
    row[b.len()]
}

/// Whether a word is in lower_snake_case.
pub fn is_name(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase()) && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') && !s.ends_with('_') && !s.contains("__")
}

/// Whether `git` may be asked for this. What it starts for other addresses could be any program.
fn is_address(url: &str) -> bool {
    ["https://", "ssh://", "file:///"].iter().any(|p| url.strip_prefix(p).is_some_and(|r| !r.is_empty() && !r.starts_with('-'))) && url.bytes().all(|b| b.is_ascii_graphic())
}

/// Reads a manifest, or says what is wrong with it.
pub fn read(text: &str) -> Result<Manifest, Vec<Diagnostic>> {
    let doc = match Document::parse(text.to_string()) {
        Ok(d) => d,
        Err(e) => {
            let at = e.span().unwrap_or(0..0);
            return Err(vec![Diagnostic::error("MOD-1", at.start, at.end, format!("this is not TOML: {}", e.message()))]);
        }
    };
    let mut r = Reader { out: Vec::new() };
    let root = doc.as_table();
    r.known(root, "a manifest", &TABLES);
    let empty = toml_edit::Table::new();
    let mut tables: Vec<&dyn TableLike> = Vec::new();
    for name in TABLES {
        tables.push(match root.get(name) {
            None => &empty,
            Some(item) => item.as_table_like().unwrap_or_else(|| {
                r.say("MOD-1", item.span(), format!("`{name}` is a table: `[{name}]`, and below it what it holds"));
                &empty
            }),
        });
    }
    let [package, dependencies, features, build, lints] = tables[..] else { unreachable!("there are five") };
    if root.get("package").is_none() {
        r.say("MOD-1", None, "the manifest has no `[package]`").hint("`opc new` writes a manifest to start from");
        return Err(r.out);
    }
    r.known(package, "`[package]`", &PACKAGE);
    r.known(build, "`[build]`", &BUILD);
    let head = root.get("package").and_then(Item::span);
    for key in ["name", "version", "language", "kind", "unsafe"] {
        if package.get(key).is_none() {
            let example = match key {
                "name" => "name = \"geometry\"",
                "version" => "version = \"0.1.0\"",
                "language" => "language = \"0.1\"",
                "kind" => "kind = \"library\"",
                _ => "unsafe = false",
            };
            r.say("MOD-1", head.clone(), format!("`[package]` does not say its `{key}`")).hint(format!("add `{example}`"));
        }
    }
    let name = r.text(package.get("name"), "the name").unwrap_or_default();
    let name_span = package.get("name").and_then(Item::span).unwrap_or(0..0);
    if !name.is_empty() {
        check_name(&mut r, &name, Some(name_span.clone()));
    }
    let version = r.version(package.get("version"), "the version");
    if let Some(l) = r.text(package.get("language"), "the version of the language").filter(|l| l != LANGUAGE) {
        r.say("MOD-1", package.get("language").and_then(Item::span), format!("this package is written in version `{l}` of the language, and this compiler knows `{LANGUAGE}`"));
    }
    let kind = match r.text(package.get("kind"), "the kind").as_deref() {
        Some("library") => Kind::Library,
        Some("executable") => Kind::Executable,
        None => Kind::Library,
        Some(other) => {
            r.say("MOD-1", package.get("kind").and_then(Item::span), format!("a package is a `library` or an `executable`, and not `{other}`"));
            Kind::Library
        }
    };
    let unsafe_code = r.flag(package.get("unsafe"), "`unsafe`").unwrap_or(true);
    let effects = r.list(package.get("effects"), "`effects`").map(|list| {
        for (e, at) in &list {
            if !EFFECTS.contains(&e.as_str()) {
                r.say("MOD-20", at.clone(), format!("there is no effect `{e}`; there are {}", EFFECTS.join(", ")));
            }
        }
        list.into_iter().map(|e| e.0).collect::<BTreeSet<_>>()
    });
    let about = r.text(package.get("about"), "`about`");
    let fuel = build.get("fuel").and_then(|item| {
        let n = item.as_integer().and_then(|n| u64::try_from(n).ok()).filter(|n| *n > 0);
        if n.is_none() {
            r.say("CMP-4", item.span(), "`fuel` is how many steps the compiler takes for one constant, such as `500_000_000`");
        }
        n
    });
    let targets = r.list(build.get("targets"), "`targets`").unwrap_or_default();
    for (t, at) in &targets {
        if opoka_target::Target::named(t).is_none() {
            r.say("MOD-1", at.clone(), format!("there is no target `{t}`")).hint("`opc targets` lists them");
        }
    }
    let link = r.list(build.get("link"), "`link`").unwrap_or_default();
    for (l, at) in &link {
        // The name becomes an argument of the linker.
        if l.is_empty() || l.starts_with('-') || !l.bytes().all(|b| b.is_ascii_alphanumeric() || b"_+-.".contains(&b)) {
            r.say("FFI-6", at.clone(), format!("`{l}` is not the name of a library; for `libz.so` it is `z`"));
        }
    }
    let inputs = r.list(build.get("inputs"), "`inputs`").unwrap_or_default();
    for (i, at) in &inputs {
        if let Err(e) = inside(i) {
            r.say("CMP-5", at.clone(), e);
        }
    }
    let lints_ = lints.iter().filter_map(|(k, v)| {
        let level = v.as_str().filter(|l| ["off", "warning", "error"].contains(l));
        if level.is_none() {
            r.say("MOD-1", v.span(), format!("the level of the lint `{k}` is `\"off\"`, `\"warning\"` or `\"error\"`"));
        }
        Some((k.to_string(), level?.to_string()))
    }).collect();
    let features = read_features(&mut r, features);
    let dependencies = read_dependencies(&mut r, dependencies, &name);
    if !r.out.is_empty() {
        return Err(r.out);
    }
    let words = |v: Vec<(String, Option<Range<usize>>)>| v.into_iter().map(|x| x.0).collect();
    Ok(Manifest {
        name,
        version: version.expect("it was read"),
        kind,
        unsafe_code,
        effects,
        about,
        fuel,
        targets: words(targets),
        link: words(link),
        inputs: words(inputs),
        features,
        dependencies,
        lints: lints_,
        name_span,
    })
}

fn check_name(r: &mut Reader, name: &str, at: Option<Range<usize>>) {
    if !is_name(name) {
        r.say("MOD-2", at, format!("`{name}` cannot be the name of a package; names are in lower_snake_case, such as `my_parser`"));
    } else if BUILT_IN.contains(&name) {
        r.say("MOD-2", at, format!("`{name}` comes with the compiler, so no other package can have its name"));
    }
}

/// A path that stays in the package: it has no `..` and does not start at the root.
fn inside(path: &str) -> Result<(), String> {
    let bad = path.is_empty() || path.contains('\\') || path.contains(':') || path.split('/').any(|p| matches!(p, "" | "." | ".."));
    if bad { Err(format!("`{path}` is not a path inside of the package, such as `data/table.bin` or `data/*.txt`")) } else { Ok(()) }
}

fn read_features(r: &mut Reader, table: &dyn TableLike) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for (name, item) in table.iter() {
        let at = table.key(name).and_then(|k| k.span());
        if !is_name(name) {
            r.say("MOD-22", at, format!("`{name}` cannot be the name of a feature; names are in lower_snake_case"));
        }
        for (other, at) in r.list(Some(item), "a feature").unwrap_or_default() {
            if table.get(&other).is_none() || other == "default" {
                r.say("MOD-22", at, format!("the feature `{name}` turns on `{other}`, which is no feature of this package"));
            }
            out.entry(name.to_string()).or_insert_with(Vec::new).push(other);
        }
        out.entry(name.to_string()).or_default();
    }
    out
}

fn read_dependencies(r: &mut Reader, table: &dyn TableLike, own: &str) -> BTreeMap<String, Dependency> {
    let mut out = BTreeMap::new();
    for (name, item) in table.iter() {
        let at = table.key(name).and_then(|k| k.span());
        let whole = match (&at, item.span()) {
            (Some(k), Some(v)) => k.start.min(v.start)..k.end.max(v.end),
            (Some(k), None) => k.clone(),
            _ => 0..0,
        };
        check_name(r, name, at.clone());
        if name == own {
            r.say("MOD-2", at.clone(), "a package cannot depend on itself");
        }
        let Some(t) = item.as_table_like() else {
            let example = format!("{name} = {{ git = \"https://example.org/{name}.git\", version = \"1.0.0\" }}");
            r.say("MOD-21", item.span(), format!("a dependency says where it comes from: `{example}`")).hint("there is no central place for packages yet, so a version alone leads nowhere; a directory is `{ path = \"../other\" }`");
            continue;
        };
        r.known(t, &format!("the dependency `{name}`"), &DEPENDENCY);
        let path = r.text(t.get("path"), "`path`");
        let git = r.text(t.get("git"), "`git`");
        let version = r.version(t.get("version"), "the version");
        let features = r.list(t.get("features"), "`features`").unwrap_or_default().into_iter().map(|x| x.0).collect();
        let plain = !r.flag(t.get("default"), "`default`").unwrap_or(true);
        let from = match (path, git) {
            (Some(p), None) => From::Path(p),
            (None, Some(g)) => {
                if !is_address(&g) {
                    r.say("MOD-21", t.get("git").and_then(Item::span), format!("`{g}` is not an address that packages are fetched from; those start with `https://`, `ssh://` or `file:///`"));
                }
                if t.get("version").is_none() {
                    r.say("MOD-21", Some(whole.clone()), format!("the dependency `{name}` does not say its version")).hint("the oldest that will do, such as `version = \"1.2.0\"`, which is the tag `v1.2.0` there");
                }
                From::Git(g)
            }
            (Some(_), Some(_)) => {
                r.say("MOD-21", Some(whole.clone()), format!("the dependency `{name}` has a `path` and a `git`, and can come from one place only"));
                continue;
            }
            (None, None) => {
                r.say("MOD-21", Some(whole.clone()), format!("the dependency `{name}` does not say where it comes from")).hint("`path = \"../other\"`, or `git = \"https://..\"` with a `version`");
                continue;
            }
        };
        out.insert(name.to_string(), Dependency { from, version, features, plain, span: whole });
    }
    out
}

/// The text of a manifest with one dependency more, or with another version of one that is there. Comments and order stay.
pub fn with_dependency(text: &str, name: &str, from: &From, version: Option<Version>) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("the manifest is not TOML: {e}"))?;
    let table = doc.entry("dependencies").or_insert(Item::Table(toml_edit::Table::new())).as_table_like_mut().ok_or("`dependencies` is no table")?;
    if let Some(old) = table.get_mut(name).and_then(Item::as_table_like_mut) {
        let (key, other, value) = match from {
            From::Path(p) => ("path", "git", p),
            From::Git(g) => ("git", "path", g),
        };
        old.remove(other);
        old.insert(key, Item::Value(value.as_str().into()));
        match version {
            Some(v) => drop(old.insert("version", Item::Value(v.to_string().into()))),
            None => drop(old.remove("version")),
        }
    } else {
        let mut new = toml_edit::InlineTable::new();
        match from {
            From::Path(p) => new.insert("path", Value::from(p.as_str())),
            From::Git(g) => new.insert("git", Value::from(g.as_str())),
        };
        if let Some(v) = version {
            new.insert("version", Value::from(v.to_string()));
        }
        table.insert(name, Item::Value(Value::InlineTable(new)));
    }
    Ok(doc.to_string())
}

/// The text of a manifest without one dependency.
pub fn without_dependency(text: &str, name: &str) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("the manifest is not TOML: {e}"))?;
    let gone = doc.get_mut("dependencies").and_then(Item::as_table_like_mut).and_then(|t| t.remove(name));
    gone.map(|_| doc.to_string()).ok_or_else(|| format!("the manifest has no dependency `{name}`"))
}

/// The manifest of a new package.
pub fn new_text(name: &str, kind: Kind) -> String {
    let kind = if kind == Kind::Library { "library" } else { "executable" };
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nlanguage = \"{LANGUAGE}\"\nkind = \"{kind}\"\nunsafe = false\n\n[dependencies]\n")
}
