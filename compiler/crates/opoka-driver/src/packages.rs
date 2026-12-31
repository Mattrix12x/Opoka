//! The commands for packages: `new`, `add`, `remove`, `update`, `fetch`, `tree` and `audit`, and opening a package for
//! the others.

use crate::{plural, read, write, Done};
use opoka_diag::{render, Lines};
use opoka_package::manifest::{self, From, Kind};
use opoka_package::version::Version;
use opoka_package::{fetch as get, find, load, Loaded, Origin, Project, Trouble, Wanted};
use opoka_protocol::Workspace;
use opoka_tree::{field as f, Kind as K, Node};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The files that a command works on: those that are named, or the package that the user is in.
pub fn here(command: &str, files: Vec<String>) -> Result<Vec<String>, String> {
    if !files.is_empty() {
        return Ok(files);
    }
    let dir = find(Path::new(".")).ok_or_else(|| format!("`opc {command}` needs files, or a package: there is no {} here or in a directory above", manifest::NAME))?;
    Ok(vec![shown(&dir)])
}

/// A path as it is shown and given on. An empty one is this directory.
pub fn shown(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.strip_prefix("./").unwrap_or(&s);
    if s.is_empty() { ".".into() } else { s.into() }
}

/// Whether a directory has a manifest.
pub fn is_package(dir: &str) -> bool {
    Path::new(dir).join(manifest::NAME).is_file()
}

/// What is wrong, as text for people.
pub fn explain(t: Trouble) -> String {
    match t {
        Trouble::Other(e) => e,
        Trouble::Manifest { path, text, problems } => {
            let lines = Lines::new(&text);
            let mut out = format!("{} in {}\n", plural(problems.len(), "problem"), shown(&path));
            for p in &problems {
                out += &format!("\n{}\n", render::human(p, &shown(&path), &lines));
            }
            out.trim_end().to_string()
        }
    }
}

/// Opens a package and everything that it depends on. Returns the modules of the package itself, with their files.
pub fn open(ws: &mut Workspace, dir: &str, wanted: &Wanted) -> Result<Vec<(String, String)>, String> {
    let project = load(Path::new(dir), wanted).map_err(explain)?;
    ws.build.packages = project.for_compiler();
    ws.libraries = project.libraries().into_iter().map(str::to_string).collect();
    let manifest = manifest_of(dir)?;
    for (lint, level) in &manifest.lints {
        let level = opoka_diag::lint::Level::named(level).ok_or_else(|| format!("{}: there is no level `{level}`", manifest::NAME))?;
        ws.levels.set(lint, level).map_err(|e| format!("{} in {}: {e}", manifest::NAME, shown(Path::new(dir))))?;
    }
    let (mut own, mut texts) = (Vec::new(), Vec::new());
    for (name, p) in project.packages {
        for m in p.modules {
            texts.push((m.path.clone(), m.text));
            let file = shown(&m.file);
            if name == project.root {
                ws.files.insert(m.path.clone(), file.clone());
                own.push((m.path, file));
            } else {
                ws.others.insert(m.path, file);
            }
        }
    }
    ws.open_all(texts);
    Ok(own)
}

/// The manifest of a package, for what a command needs before anything else.
pub fn manifest_of(dir: &str) -> Result<manifest::Manifest, String> {
    let path = Path::new(dir).join(manifest::NAME);
    let text = read(&shown(&path))?;
    manifest::read(&text).map_err(|problems| explain(Trouble::Manifest { path, text, problems }))
}

/// Where a package puts what is made of it: in `build/`, apart from what is made in another way.
pub fn output(dir: &str, what: &crate::Make, how: &crate::How) -> Result<String, String> {
    let m = manifest_of(dir)?;
    if m.kind == Kind::Library && matches!(what, crate::Make::Program) {
        return Err(format!("`{}` is a library, so there is no program to build; `opc check` and `opc test` try it, and `--archive`, `--shared` or `--object` make something for other languages", m.name));
    }
    let mut at = Path::new(dir).join("build");
    if let Some(b) = how.build.as_ref().filter(|b| b.target != opoka_target::Target::host()) {
        at.push(b.target.name);
    }
    at.push(if how.release { "release" } else { "debug" });
    std::fs::create_dir_all(&at).map_err(|e| format!("cannot create {}: {e}", at.display()))?;
    let target = how.build.as_ref().map_or(opoka_target::Target::host(), |b| b.target);
    // Files for Windows and for pages have the name of the package alone.
    let plain = matches!(what, crate::Make::Program) || target.is_windows() || target.is_guest();
    let name = format!("{}{}{}", if plain { "" } else { "lib" }, m.name, what.ending(target));
    Ok(shown(&at.join(name)))
}

/// Files, with those of each package that is named by its directory.
pub fn sources(files: Vec<String>) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for f in files {
        if is_package(&f) {
            // What it depends on may be missing, which does not matter here.
            let text = manifest_of(&f)?;
            let mut own = opoka_package::own_modules(&text, Path::new(&f))?;
            out.extend(own.drain(..).map(|m| shown(&m.file)));
        } else if Path::new(&f).is_dir() {
            out.extend(crate::package(&f)?.into_iter().map(|m| m.1));
        } else {
            out.push(f);
        }
    }
    Ok(out)
}

const MAIN: &str = "use std.io;\n\nfn greeting(name: str) effects [alloc, trap] -> String {\n    return String.format(f\"Hello, {name}!\");\n}\n\nfn main() effects [alloc, io, trap] {\n    io.println(greeting(\"world\"));\n}\n\n@test\nfn greets() effects [alloc, trap] {\n    assert(greeting(\"Ada\").as_str() == \"Hello, Ada!\");\n}\n";
const LIB: &str = "/// The larger of two numbers.\npub fn larger(a: i64, b: i64) effects [] -> i64 {\n    return a > b ? a : b;\n}\n\n@test\nfn finds_the_larger() {\n    assert(larger(1, 2) == 2 and larger(-1, -2) == -1);\n}\n";

/// `opc new [--library] DIRECTORY`
pub fn new(args: &[String]) -> Done {
    let (options, names): (Vec<&String>, Vec<&String>) = args.iter().partition(|a| a.starts_with('-'));
    let library = match options.iter().map(|o| o.as_str()).collect::<Vec<_>>()[..] {
        [] => false,
        ["--library"] => true,
        _ => return Err(format!("`opc new` has no option `{}`", options[0])),
    };
    let [dir] = names[..] else { return Err("`opc new` needs one directory, whose name becomes that of the package".into()) };
    let at = Path::new(dir);
    let full = if at.is_dir() { std::fs::canonicalize(at).map_err(|e| format!("cannot read {dir}: {e}"))? } else { at.to_path_buf() };
    let name = full.file_name().and_then(|n| n.to_str()).unwrap_or_default().replace('-', "_");
    if !manifest::is_name(&name) || manifest::BUILT_IN.contains(&name.as_str()) {
        let why = if manifest::BUILT_IN.contains(&name.as_str()) { "comes with the compiler" } else { "is not in lower_snake_case" };
        return Err(format!("a package cannot be called `{name}`, because that {why} (MOD-2)"));
    }
    if is_package(dir) {
        return Err(format!("{dir} has an {} already", manifest::NAME));
    }
    std::fs::create_dir_all(at.join("src")).map_err(|e| format!("cannot create {dir}: {e}"))?;
    let kind = if library { Kind::Library } else { Kind::Executable };
    let (file, text) = if library { ("src/lib.op", LIB) } else { ("src/main.op", MAIN) };
    for (path, text) in [(manifest::NAME, manifest::new_text(&name, kind).as_str()), (file, text), (".gitignore", "/build/\n")] {
        let path = at.join(path);
        if !path.exists() {
            write(&shown(&path), text)?;
        }
    }
    println!("made the {} `{name}` in {dir}; `opc {}` there tries it", if library { "library" } else { "program" }, if library { "test" } else { "run" });
    Ok(true)
}

fn root_dir() -> Result<PathBuf, String> {
    find(Path::new(".")).ok_or_else(|| format!("there is no {} here or in a directory above; `opc new` makes a package", manifest::NAME))
}

/// Fetches, and says what has changed.
fn bring(dir: &Path, accept: &[String]) -> Done {
    let r = get(dir, accept).map_err(explain)?;
    for (name, before, now) in &r.changed {
        let e = &r.lock[name];
        let may = may(e.unsafe_code, e.effects.as_ref());
        match before {
            Some(b) => println!("{name} {b} -> {now}: {may}"),
            None => println!("{name} {now}: {may}"),
        }
    }
    for name in &r.removed {
        println!("{name} is not needed any more");
    }
    if r.changed.is_empty() && r.removed.is_empty() {
        println!("nothing has changed{}", if r.fetched > 0 { format!("; got {}", plural(r.fetched, "package")) } else { String::new() });
    }
    Ok(true)
}

/// What a package can do, in a few words.
fn may(unsafe_code: bool, effects: Option<&BTreeSet<String>>) -> String {
    let effects = match effects {
        None => "any effect".to_string(),
        Some(e) if e.is_empty() => "no effects".to_string(),
        Some(e) => format!("only the effects {}", e.iter().map(String::as_str).collect::<Vec<_>>().join(", ")),
    };
    format!("{}, {effects}", if unsafe_code { "unsafe code" } else { "no unsafe code" })
}

/// `opc fetch [--accept NAME]...`
pub fn fetch(args: &[String]) -> Done {
    let mut accept = Vec::new();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--accept" => accept.push(args.next().ok_or("`--accept` needs the name of a package")?.clone()),
            other => return Err(format!("`opc fetch` does not know `{other}`")),
        }
    }
    bring(&root_dir()?, &accept)
}

/// Changes the manifest, and takes that back if the packages do not fit together then.
fn change(dir: &Path, new: impl FnOnce(&str) -> Result<String, String>, accept: &[String]) -> Done {
    let path = shown(&dir.join(manifest::NAME));
    let old = read(&path)?;
    write(&path, &new(&old)?)?;
    bring(dir, accept).inspect_err(|_| {
        let _ = write(&path, &old);
    })
}

/// `opc add NAME --path DIRECTORY`, `opc add NAME --git URL [--version V]`
pub fn add(args: &[String]) -> Done {
    let (mut name, mut path, mut git, mut version) = (None, None, None, None);
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().cloned().ok_or_else(|| format!("`{a}` needs a value"));
        match a.as_str() {
            "--path" => path = Some(value()?),
            "--git" => git = Some(value()?),
            "--version" => version = Some(value()?.parse::<Version>()?),
            _ if a.starts_with('-') || name.is_some() => return Err(format!("`opc add` does not know `{a}`")),
            _ => name = Some(a.clone()),
        }
    }
    let name = name.ok_or("`opc add` needs the name of a package, and `--path DIRECTORY` or `--git URL`")?;
    let dir = root_dir()?;
    let (from, version) = match (path, git) {
        (Some(p), None) => {
            // From where the user is, and in the manifest from where that is.
            let up = shown(&dir).split('/').filter(|x| *x == "..").count();
            let p = if up == 0 || Path::new(&p).is_absolute() {
                p
            } else {
                let here = std::env::current_dir().map_err(|e| e.to_string())?;
                let parts: Vec<_> = here.components().collect();
                parts[parts.len() - up..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned() + "/").collect::<String>() + &p
            };
            (From::Path(p), version)
        }
        (None, Some(url)) => {
            let v = match version {
                Some(v) => v,
                None => *opoka_package::git::versions(&url)?.last().ok_or_else(|| format!("{url} has no versions; those are tags such as `v1.0.0`"))?,
            };
            (From::Git(url), Some(v))
        }
        _ => return Err("`opc add` needs either `--path DIRECTORY` or `--git URL`: there is no central place for packages yet".into()),
    };
    change(&dir, |text| manifest::with_dependency(text, &name, &from, version), &[])
}

/// `opc remove NAME`
pub fn remove(args: &[String]) -> Done {
    let [name] = args else { return Err("`opc remove` needs the name of one package".into()) };
    change(&root_dir()?, |text| manifest::without_dependency(text, name), &[])
}

/// `opc update [NAME]...`: asks the repositories for later versions that fit.
pub fn update(args: &[String]) -> Done {
    if let Some(a) = args.iter().find(|a| a.starts_with('-')) {
        return Err(format!("`opc update` does not know `{a}`"));
    }
    let dir = root_dir()?;
    let m = manifest_of(&shown(&dir))?;
    if let Some(n) = args.iter().find(|n| !m.dependencies.contains_key(*n)) {
        return Err(format!("the manifest has no dependency `{n}`"));
    }
    let mut new = Vec::new();
    for (name, d) in m.dependencies.iter().filter(|x| args.is_empty() || args.contains(x.0)) {
        let (From::Git(url), Some(now)) = (&d.from, d.version) else { continue };
        let all = opoka_package::git::versions(url)?;
        if let Some(v) = all.iter().rev().find(|v| now.accepts(**v)).filter(|v| **v != now) {
            new.push((name.clone(), d.from.clone(), *v));
        }
        if let Some(v) = all.last().filter(|v| v.line() != now.line() && **v > now) {
            println!("{name} also has {v}, which may not work with code for {now}; `opc add {name} --git {url} --version {v}` tries it");
        }
    }
    change(&dir, |text| new.iter().try_fold(text.to_string(), |t, (n, from, v)| manifest::with_dependency(&t, n, from, Some(*v))), &[])
}

fn origin(p: &Loaded) -> String {
    match &p.origin {
        Origin::Root => String::new(),
        Origin::Path => format!(" ({})", shown(&p.dir)),
        Origin::Git(e) => format!(" ({}, {})", e.git, &e.hash[..12]),
    }
}

/// `opc tree [--json]`
pub fn tree(args: &[String]) -> Done {
    let as_json = only_json("tree", args)?;
    let p = load(&root_dir()?, &Wanted::default()).map_err(explain)?;
    if as_json {
        let all: Vec<Value> = p.packages.iter().map(|(n, x)| summary(&p, n, x)).collect();
        println!("{}", json!({"root": p.root, "packages": all}));
        return Ok(true);
    }
    fn show(p: &Project, name: &str, before: &str, seen: &mut BTreeSet<String>) {
        let x = &p.packages[name];
        let again = !seen.insert(name.to_string()) && !x.manifest.dependencies.is_empty();
        println!("{name} {}{}{}", x.manifest.version, origin(x), if again { " ..." } else { "" });
        if again {
            return;
        }
        let count = x.manifest.dependencies.len();
        for (i, d) in x.manifest.dependencies.keys().enumerate() {
            let last = i + 1 == count;
            print!("{before}{}", if last { "`-- " } else { "|-- " });
            show(p, d, &format!("{before}{}", if last { "    " } else { "|   " }), seen);
        }
    }
    show(&p, &p.root, "", &mut BTreeSet::new());
    Ok(true)
}

fn only_json(command: &str, args: &[String]) -> Result<bool, String> {
    match args {
        [] => Ok(false),
        [a] if a == "--json" => Ok(true),
        _ => Err(format!("`opc {command}` takes only `--json`")),
    }
}

fn summary(p: &Project, name: &str, x: &Loaded) -> Value {
    let from = match &x.origin {
        Origin::Root => json!({"kind": "root"}),
        Origin::Path => json!({"kind": "path", "path": shown(&x.dir)}),
        Origin::Git(e) => json!({"kind": "git", "git": e.git, "commit": e.commit, "hash": e.hash}),
    };
    json!({
        "name": name, "version": x.manifest.version.to_string(), "from": from, "unsafe": x.manifest.unsafe_code, "effects": x.manifest.effects,
        "features": p.features[name], "dependencies": x.manifest.dependencies.keys().collect::<Vec<_>>(),
    })
}

/// What somebody who trusts a package has to look at.
struct Finding {
    what: &'static str,
    file: String,
    line: usize,
    decl: String,
    why: String,
}

/// `opc audit [--json]`: what all packages can do that the compiler cannot check, with its places.
pub fn audit(args: &[String]) -> Done {
    let as_json = only_json("audit", args)?;
    let p = load(&root_dir()?, &Wanted::default()).map_err(explain)?;
    let mut out = Vec::new();
    for (name, x) in &p.packages {
        let mut found = Vec::new();
        let mut effects = BTreeSet::new();
        for m in &x.modules {
            let tree = opoka_syntax::check::check(&m.path, &m.text).tree;
            let lines = Lines::new(&m.text);
            for d in opoka_syntax::decl::decls(&m.path, &tree) {
                if matches!(d.node.kind, K::Fn) {
                    match d.node.node(f::FN_EFFECTS) {
                        Some(e) => effects.extend(e.texts(f::EFFECTS_NAMES).iter().filter(|e| opoka_syntax::tree::EFFECTS.contains(&e.as_str())).cloned()),
                        None => drop(effects.insert("trap".to_string())),
                    }
                }
                risks(d.node, &mut |what, at, why| found.push(Finding { what, file: shown(&m.file), line: lines.position(at.span.start as usize).0, decl: d.path.clone(), why }));
            }
        }
        // A member is part of its block, and both have an address.
        found.sort_by(|a, b| (&a.file, a.line, a.what, a.decl.len()).cmp(&(&b.file, b.line, b.what, b.decl.len())));
        found.dedup_by(|b, a| (&a.file, a.line, a.what, &a.why) == (&b.file, b.line, b.what, &b.why));
        if as_json {
            let mut j = summary(&p, name, x);
            j["uses_effects"] = json!(effects);
            j["findings"] = found.iter().map(|f| json!({"what": f.what, "file": f.file, "line": f.line, "decl": f.decl, "reason": f.why})).collect();
            out.push(j);
            continue;
        }
        println!("{name} {}{}: {}", x.manifest.version, origin(x), may(x.manifest.unsafe_code, x.manifest.effects.as_ref()));
        println!("  its functions have {}", if effects.is_empty() { "no effects".into() } else { format!("the effects {}", effects.into_iter().collect::<Vec<_>>().join(", ")) });
        for f in &found {
            println!("  {}:{}: {}{}", f.file, f.line, f.what, if f.why.is_empty() { String::new() } else { format!(": {}", f.why) });
        }
        if found.is_empty() {
            println!("  nothing that the compiler does not check");
        }
    }
    if as_json {
        println!("{}", json!({"root": p.root, "packages": out}));
    }
    Ok(true)
}

/// Unsafe code, assembly and what belongs to other languages, in a declaration.
fn risks(n: &Node, found: &mut dyn FnMut(&'static str, &Node, String)) {
    let quoted = |t: Option<&str>| t.unwrap_or("").trim_matches('"').to_string();
    match n.kind {
        K::UnsafeBlock => found("unsafe block", n, quoted(n.text(f::UNSAFE_BLOCK_REASON))),
        K::Fn if n.flag(f::FN_UNSAFE) => found("unsafe function", n, quoted(n.text(f::FN_SAFETY))),
        K::Trait if n.flag(f::TRAIT_UNSAFE) => found("unsafe trait", n, quoted(n.text(f::TRAIT_SAFETY))),
        K::Impl if n.text(f::IMPL_UNSAFE_REASON).is_some() => found("unsafe implementation", n, quoted(n.text(f::IMPL_UNSAFE_REASON))),
        K::Asm => found("assembly", n, String::new()),
        K::ExternBlock => {
            let names: Vec<&str> = n.list(f::EXTERN_BLOCK_MEMBERS).iter().filter_map(|m| m.kind.info().fields.iter().position(|x| x.name == "name").and_then(|i| m.text(i))).collect();
            found("foreign code", n, names.join(", "));
        }
        _ => {}
    }
    n.children().for_each(|c| risks(c, found));
}
