//! Packages (chapter 09): reading `opoka.toml`, choosing versions, getting packages from where they are, and handing
//! the modules of all of them to the compiler. Only [`fetch`] and its relatives ever start another program or use the
//! network; [`load`] reads files, and nothing of a package runs before the compiler has checked it.

pub mod files;
pub mod git;
pub mod lock;
pub mod manifest;
pub mod version;

use opoka_diag::Diagnostic;
use opoka_target::{File, Package, Packages};
use files::{Files, Shelf};
use lock::{Entry, Lock};
use manifest::{Dependency, From, Kind, Manifest};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use version::Version;

/// Why a package cannot be used.
#[derive(Debug)]
pub enum Trouble {
    /// Something in a manifest is wrong, at a place in it.
    Manifest { path: PathBuf, text: String, problems: Vec<Diagnostic> },
    Other(String),
}

impl std::convert::From<String> for Trouble {
    fn from(e: String) -> Trouble {
        Trouble::Other(e)
    }
}

/// Where the files of a package are.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Origin {
    /// The package that is worked on.
    Root,
    /// Another directory.
    Path,
    /// The shelf, with what the lock file says.
    Git(Entry),
}

/// A module: its path and its file.
pub struct Module {
    pub path: String,
    pub file: PathBuf,
    pub text: String,
}

pub struct Loaded {
    pub manifest: Manifest,
    pub origin: Origin,
    pub dir: PathBuf,
    pub modules: Vec<Module>,
    inputs: BTreeMap<String, File>,
}

/// A package with everything that it depends on.
pub struct Project {
    pub root: String,
    /// By name.
    pub packages: BTreeMap<String, Loaded>,
    /// The features that are on, by package.
    pub features: BTreeMap<String, BTreeSet<String>>,
}

/// Which features of the package that is worked on are on.
#[derive(Clone, Debug, Default)]
pub struct Wanted {
    pub features: Vec<String>,
    /// Without its `default`.
    pub plain: bool,
}

/// The directory of the package that a directory belongs to: the nearest one above with a manifest.
pub fn find(from: &Path) -> Option<PathBuf> {
    let full = std::fs::canonicalize(from).ok()?;
    let above = full.ancestors().position(|d| d.join(manifest::NAME).is_file())?;
    // As short as the user would write it.
    Some(if above == 0 { from.to_path_buf() } else { from.join(vec![".."; above].join("/")) })
}

fn read_text(path: &Path) -> Result<String, Trouble> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    String::from_utf8(bytes).map_err(|e| Trouble::Other(format!("{} is not UTF-8 at byte {}", path.display(), e.utf8_error().valid_up_to())))
}

fn read_manifest(path: &Path, text: String) -> Result<(Manifest, String), Trouble> {
    match manifest::read(&text) {
        Ok(m) => Ok((m, text)),
        Err(problems) => Err(Trouble::Manifest { path: path.to_path_buf(), text, problems }),
    }
}

/// The modules in the files of a package, by the paths that MOD-4 gives them. `files` are those below `src/`.
fn modules(m: &Manifest, dir: &Path, files: BTreeMap<String, String>) -> Result<Vec<Module>, String> {
    let root = if m.kind == Kind::Library { "lib" } else { "main" };
    let mut out: Vec<Module> = Vec::new();
    for (path, text) in files {
        let stem = path.strip_suffix(".op").expect("only these are asked for");
        let name = if stem == root { m.name.clone() } else { format!("{}.{}", m.name, stem.replace('/', ".")) };
        let file = dir.join("src").join(&path);
        if let Some(bad) = name.split('.').find(|s| !(s.starts_with(|c: char| c.is_ascii_lowercase()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))) {
            return Err(format!("{} would be the module `{name}`, and `{bad}` is not in lower_snake_case (SYN-46)", file.display()));
        }
        out.push(Module { path: name, file, text });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    if m.kind == Kind::Executable && !out.iter().any(|x| x.path == m.name) {
        return Err(format!("`{}` is an executable, and {} is not there (MOD-4)", m.name, dir.join("src").join("main.op").display()));
    }
    if out.is_empty() {
        return Err(format!("{} has no file that ends in .op", dir.join("src").display()));
    }
    Ok(out)
}

/// The modules of a package itself, without what it depends on.
pub fn own_modules(m: &Manifest, dir: &Path) -> Result<Vec<Module>, String> {
    Ok(from_directory(&Manifest { inputs: Vec::new(), ..m.clone() }, dir)?.0)
}

/// The modules in a directory, and the files that the package embeds.
fn from_directory(m: &Manifest, dir: &Path) -> Result<(Vec<Module>, BTreeMap<String, File>), String> {
    fn walk(at: &Path, prefix: &str, keep: &mut dyn FnMut(&str, &Path, bool) -> bool) -> Result<(), String> {
        let entries = std::fs::read_dir(at).map_err(|e| format!("cannot read {}: {e}", at.display()))?;
        for e in entries.flatten() {
            let Some(name) = e.file_name().to_str().map(|n| format!("{prefix}{n}")) else { continue };
            let is_link = e.file_type().is_ok_and(|t| t.is_symlink());
            if e.path().is_dir() {
                if keep(&name, &e.path(), true) {
                    if is_link {
                        return Err(format!("{} is a link to a directory, and a package has only plain ones", e.path().display()));
                    }
                    walk(&e.path(), &format!("{name}/"), keep)?;
                }
            } else {
                keep(&name, &e.path(), false);
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(&dir.join("src"), "", &mut |name, path, is_dir| {
        if !is_dir && name.ends_with(".op") {
            found.push((name.to_string(), path.to_path_buf()));
        }
        true
    })?;
    let mut texts = BTreeMap::new();
    for (name, path) in found {
        match read_text(&path) {
            Ok(t) => drop(texts.insert(name, t)),
            Err(Trouble::Other(e)) => return Err(e),
            Err(Trouble::Manifest { .. }) => unreachable!("it is no manifest"),
        }
    }
    let modules = modules(m, dir, texts)?;
    let mut inputs = BTreeMap::new();
    if !m.inputs.is_empty() {
        let mut files = Vec::new();
        walk(dir, "", &mut |name, path, is_dir| {
            if !is_dir && m.inputs.iter().any(|p| files::fits(p, name)) {
                files.push((name.to_string(), path.to_path_buf()));
            }
            // Only where a pattern can lead.
            let depth = name.split('/').count();
            is_dir && m.inputs.iter().any(|p| p.split('/').count() > depth && files::fits(&p.split('/').take(depth).collect::<Vec<_>>().join("/"), name))
        })?;
        for (name, path) in files {
            inputs.insert(name, file(std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?));
        }
    }
    Ok((modules, inputs))
}

fn file(bytes: Vec<u8>) -> File {
    File { hash: blake3::hash(&bytes).to_hex().to_string(), bytes: bytes.into() }
}

/// The same for files that are in memory.
fn from_files(m: &Manifest, dir: &Path, files: &Files) -> Result<(Vec<Module>, BTreeMap<String, File>), String> {
    let mut texts = BTreeMap::new();
    for (path, bytes) in files {
        if let Some(name) = path.strip_prefix("src/").filter(|n| n.ends_with(".op")) {
            let text = String::from_utf8(bytes.clone()).map_err(|_| format!("`{path}` of `{}` is not UTF-8", m.name))?;
            texts.insert(name.to_string(), text);
        }
    }
    let inputs = files.iter().filter(|(path, _)| m.inputs.iter().any(|p| files::fits(p, path))).map(|(p, b)| (p.clone(), file(b.clone()))).collect();
    Ok((modules(m, dir, texts)?, inputs))
}

fn manifest_in(files: &Files, name: &str, from: &str) -> Result<Manifest, Trouble> {
    let bytes = files.get(manifest::NAME).ok_or_else(|| format!("{from} has no {}, so it is no package", manifest::NAME))?;
    let text = String::from_utf8(bytes.clone()).map_err(|_| format!("the manifest of {from} is not UTF-8"))?;
    let m = read_manifest(Path::new(&format!("{from}: {}", manifest::NAME)), text)?.0;
    if m.name != name {
        return Err(Trouble::Other(format!("{from} is the package `{}`, and not `{name}` (MOD-2)", m.name)));
    }
    Ok(m)
}

/// Whoever asks for a package, for messages.
#[derive(Clone)]
struct Asked {
    by: String,
    version: Option<Version>,
}

/// Finds out where each dependency is, by the rules of MOD-21: what the root says about a path counts for all.
struct Search<'r> {
    root: &'r Manifest,
    root_path: &'r Path,
    root_text: &'r str,
    root_dir: &'r Path,
}

impl Search<'_> {
    /// A mistake at a dependency: at its place if the root has it, and otherwise with the name of who has it.
    fn wrong(&self, by: &str, name: &str, code: &'static str, message: String) -> Trouble {
        match self.root.dependencies.get(name).filter(|_| by == self.root.name) {
            Some(d) => Trouble::Manifest { path: self.root_path.to_path_buf(), text: self.root_text.to_string(), problems: vec![Diagnostic::error(code, d.span.start, d.span.end, message)] },
            None => Trouble::Other(format!("{message} (`{by}` needs it; {code})")),
        }
    }

    /// Where a dependency of a package in `dir` is: a directory, or a repository. A package from a repository has no
    /// directory that a path could start from.
    fn place(&self, by: &str, name: &str, d: &Dependency, dir: Option<&Path>) -> Result<Place, Trouble> {
        let own = self.root.dependencies.get(name);
        if let Some(From::Path(p)) = own.map(|o| &o.from) {
            return Ok(Place::Directory(self.root_dir.join(p)));
        }
        match &d.from {
            From::Git(url) => Ok(Place::Repository(url.clone())),
            From::Path(p) => match dir {
                Some(dir) => Ok(Place::Directory(dir.join(p))),
                None => Err(Trouble::Other(format!("`{by}` comes from a repository and depends on the path `{p}`, which is nowhere else; a package that others fetch can only depend on repositories (MOD-21)"))),
            },
        }
    }

    fn same_place(&self, a: &Place, b: &Place) -> bool {
        match (a, b) {
            (Place::Repository(a), Place::Repository(b)) => a == b,
            (Place::Directory(a), Place::Directory(b)) => match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
                (Ok(a), Ok(b)) => a == b,
                _ => a == b,
            },
            _ => false,
        }
    }

    /// Reads a package in a directory and checks that it is what is asked for.
    fn directory(&self, by: &str, name: &str, asked: Option<Version>, dir: &Path) -> Result<Manifest, Trouble> {
        let path = dir.join(manifest::NAME);
        if !path.is_file() {
            return Err(self.wrong(by, name, "MOD-21", format!("there is no package in {}: it has no {}", dir.display(), manifest::NAME)));
        }
        let (m, _) = read_manifest(&path, read_text(&path)?)?;
        if m.name != name {
            return Err(self.wrong(by, name, "MOD-2", format!("the package in {} is called `{}`, and not `{name}`", dir.display(), m.name)));
        }
        if let Some(v) = asked.filter(|v| !v.accepts(m.version)) {
            return Err(self.wrong(by, name, "MOD-19", format!("the package in {} has version {}, which cannot stand for {v}", dir.display(), m.version)));
        }
        Ok(m)
    }

    fn conflict(&self, name: &str, a: &Asked, b: &Asked) -> Trouble {
        let show = |x: &Asked| format!("`{}` needs {}", x.by, x.version.map_or("a directory".to_string(), |v| format!("{v}")));
        self.wrong(&a.by, name, "MOD-19", format!("a build has one version of each package, and no version of `{name}` fits everybody: {}, and {}", show(a), show(b)))
    }
}

#[derive(Clone, Debug)]
enum Place {
    Directory(PathBuf),
    Repository(String),
}

/// Loads the package in a directory with everything that it depends on. This never fetches anything: what comes from a
/// repository has to be in the lock file and on the shelf.
pub fn load(dir: &Path, wanted: &Wanted) -> Result<Project, Trouble> {
    let path = dir.join(manifest::NAME);
    let (root, text) = read_manifest(&path, read_text(&path)?)?;
    let search = Search { root: &root, root_path: &path, root_text: &text, root_dir: dir };
    let lock_path = dir.join(lock::NAME);
    let lock = if lock_path.is_file() { lock::read(&read_text(&lock_path)?)? } else { Lock::new() };
    let mut shelf = None;
    let mut packages: BTreeMap<String, Loaded> = BTreeMap::new();
    let mut places: BTreeMap<String, (Place, Asked)> = BTreeMap::new();
    let mut open: VecDeque<(String, Manifest, Option<PathBuf>)> = VecDeque::from([(root.name.clone(), root.clone(), Some(dir.to_path_buf()))]);
    while let Some((by, m, from)) = open.pop_front() {
        for (name, d) in &m.dependencies {
            let asked = Asked { by: by.clone(), version: d.version };
            let place = search.place(&by, name, d, from.as_deref())?;
            if *name == root.name {
                return Err(circle(&by, name));
            }
            if let Some((other, before)) = places.get(name) {
                if !search.same_place(other, &place) {
                    return Err(search.wrong(&by, name, "MOD-21", format!("`{name}` comes from two places: {} says {}, and {} says {}. A path in the manifest of `{}` decides for all", before.by, show(other), by, show(&place), root.name)));
                }
                let there = packages[name].manifest.version;
                if d.version.is_some_and(|v| !v.accepts(there)) {
                    return Err(match other {
                        Place::Repository(_) if d.version.is_some_and(|v| v.line() == there.line()) => behind(&by, name),
                        _ => search.conflict(name, &asked, before),
                    });
                }
                continue;
            }
            let loaded = match &place {
                Place::Directory(at) => {
                    let m = search.directory(&by, name, d.version, at)?;
                    let (modules, inputs) = from_directory(&m, at)?;
                    Loaded { manifest: m, origin: Origin::Path, dir: at.clone(), modules, inputs }
                }
                Place::Repository(url) => {
                    let Some(e) = lock.get(name).filter(|e| e.git == *url && d.version.is_some_and(|v| v.accepts(e.version))) else { return Err(behind(&by, name)) };
                    if shelf.is_none() {
                        shelf = Some(Shelf::place()?);
                    }
                    let Some((at, files)) = shelf.as_ref().expect("it is there").get(&e.hash)? else {
                        return Err(Trouble::Other(format!("`{name}` {} is not on this machine yet; `opc fetch` gets it, and building never uses the network (MOD-16)", e.version)));
                    };
                    let m = manifest_in(&files, name, &format!("{url} at v{}", e.version))?;
                    let (modules, inputs) = from_files(&m, &at, &files)?;
                    Loaded { manifest: m, origin: Origin::Git(e.clone()), dir: at, modules, inputs }
                }
            };
            let next = matches!(place, Place::Directory(_)).then(|| loaded.dir.clone());
            open.push_back((name.clone(), loaded.manifest.clone(), next));
            packages.insert(name.clone(), loaded);
            places.insert(name.clone(), (place, asked));
        }
    }
    let (modules, inputs) = from_directory(&root, dir)?;
    let name = root.name.clone();
    packages.insert(name.clone(), Loaded { manifest: root.clone(), origin: Origin::Root, dir: dir.to_path_buf(), modules, inputs });
    let mut project = Project { root: name, packages, features: BTreeMap::new() };
    project.check_circles()?;
    for (name, p) in &project.packages {
        if let Some(pattern) = p.manifest.inputs.iter().find(|i| !p.inputs.keys().any(|k| files::fits(i, k))) {
            return Err(Trouble::Other(format!("no file of `{name}` fits `{pattern}`, which its manifest lists under `inputs` (CMP-5)")));
        }
    }
    project.features = project.turn_on(wanted)?;
    Ok(project)
}

fn show(p: &Place) -> String {
    match p {
        Place::Directory(d) => d.display().to_string(),
        Place::Repository(u) => u.clone(),
    }
}

fn behind(by: &str, name: &str) -> Trouble {
    Trouble::Other(format!("{} does not have the version of `{name}` that `{by}` needs; `opc fetch` brings it up to date (MOD-16)", lock::NAME))
}

fn circle(by: &str, name: &str) -> Trouble {
    Trouble::Other(format!("`{name}` needs `{by}`, which needs `{name}`: packages cannot depend on each other in a circle (MOD-2)"))
}

impl Project {
    fn check_circles(&self) -> Result<(), Trouble> {
        fn visit<'p>(p: &'p Project, name: &'p str, way: &mut Vec<&'p str>, done: &mut BTreeSet<&'p str>) -> Result<(), Trouble> {
            if let Some(i) = way.iter().position(|w| *w == name) {
                return Err(circle(way.get(i + 1).copied().unwrap_or(name), name));
            }
            if !done.contains(name) {
                way.push(name);
                for d in p.packages[name].manifest.dependencies.keys() {
                    visit(p, d, way, done)?;
                }
                way.pop();
                done.insert(name);
            }
            Ok(())
        }
        visit(self, &self.root, &mut Vec::new(), &mut BTreeSet::new())
    }

    /// Which features are on: what somebody asks for, and what those turn on (MOD-22).
    fn turn_on(&self, wanted: &Wanted) -> Result<BTreeMap<String, BTreeSet<String>>, Trouble> {
        let mut out: BTreeMap<String, BTreeSet<String>> = self.packages.keys().map(|n| (n.clone(), BTreeSet::new())).collect();
        let mut want = |by: &str, name: &str, features: &[String], plain: bool| -> Result<(), Trouble> {
            let m = &self.packages[name].manifest;
            let default = (!plain && m.features.contains_key("default")).then(|| "default".to_string());
            let mut open: Vec<String> = features.iter().cloned().chain(default).collect();
            while let Some(f) = open.pop() {
                let Some(more) = m.features.get(&f) else {
                    let known: Vec<&str> = m.features.keys().map(String::as_str).collect();
                    let known = if known.is_empty() { "it has none".to_string() } else { format!("it has {}", known.join(", ")) };
                    return Err(Trouble::Other(format!("{by} the feature `{f}` of `{name}`, which its manifest does not declare; {known} (MOD-22)")));
                };
                if out.get_mut(name).expect("every package is there").insert(f) {
                    open.extend(more.iter().cloned());
                }
            }
            Ok(())
        };
        want("this build asks for", &self.root, &wanted.features, wanted.plain)?;
        for (by, p) in &self.packages {
            for (name, d) in &p.manifest.dependencies {
                want(&format!("`{by}` asks for"), name, &d.features, d.plain)?;
            }
        }
        Ok(out)
    }

    pub fn root(&self) -> &Loaded {
        &self.packages[&self.root]
    }

    /// What the compiler has to know.
    pub fn for_compiler(&self) -> Packages {
        let each = self.packages.iter().map(|(name, p)| {
            let m = &p.manifest;
            (name.clone(), Package {
                declared: m.features.keys().cloned().collect(),
                features: self.features[name].clone(),
                uses: m.dependencies.keys().cloned().collect(),
                safe: !m.unsafe_code,
                effects: m.effects.clone(),
                inputs: p.inputs.clone(),
                root: p.origin == Origin::Root,
                fuel: m.fuel,
            })
        });
        Arc::new(each.collect())
    }

    /// The libraries of the system that any of the packages needs.
    pub fn libraries(&self) -> BTreeSet<&str> {
        self.packages.values().flat_map(|p| p.manifest.link.iter().map(String::as_str)).collect()
    }
}

/// What a fetch has changed.
#[derive(Debug, Default)]
pub struct Report {
    pub lock: Lock,
    /// Packages that were not in the lock file, or in another version, with that one.
    pub changed: Vec<(String, Option<Version>, Version)>,
    pub removed: Vec<String>,
    /// How many packages came from elsewhere now.
    pub fetched: usize,
}

/// Chooses a version of every package, gets those that are not here, and writes the lock file. The version is the oldest
/// that is new enough for everybody (MOD-19), so nothing changes before a manifest asks for it. A package that wants to do
/// more than its last version is refused, unless `accept` names it.
pub fn fetch(dir: &Path, accept: &[String]) -> Result<Report, Trouble> {
    let path = dir.join(manifest::NAME);
    let (root, text) = read_manifest(&path, read_text(&path)?)?;
    let search = Search { root: &root, root_path: &path, root_text: &text, root_dir: dir };
    let lock_path = dir.join(lock::NAME);
    let old = if lock_path.is_file() { lock::read(&read_text(&lock_path)?)? } else { Lock::new() };
    let shelf = Shelf::place()?;
    std::fs::create_dir_all(&shelf.0).map_err(|e| format!("cannot create {}: {e}", shelf.0.display()))?;
    let mut fetched = 0;
    let mut get = |name: &str, url: &str, v: Version| -> Result<(Entry, Manifest), Trouble> {
        let known = old.get(name).filter(|e| e.git == url && e.version == v);
        let place = known.map(|e| (e.commit.clone(), e.hash.clone())).or_else(|| shelf.known(url, &v.to_string()));
        let here = place.as_ref().map(|(_, hash)| shelf.get(hash)).transpose()?.flatten();
        let (commit, files, hash) = match (place, here) {
            (Some((commit, hash)), Some((_, files))) => (commit, files, hash),
            _ => {
                let (commit, files) = git::fetch(url, v)?;
                fetched += 1;
                let hash = files::hash(&files);
                if let Some(e) = known.filter(|e| e.hash != hash) {
                    return Err(Trouble::Other(format!(
                        "`v{v}` in {url} is not what {} knows as `{name}` {v}: the hash is {hash}, and was {}. Somebody has changed a version that was already given out. If you trust the new one, remove `{name}` from {}",
                        lock::NAME, e.hash, lock::NAME
                    )));
                }
                shelf.put(&files)?;
                shelf.remember(url, &v.to_string(), &commit, &hash);
                (commit, files, hash)
            }
        };
        let m = manifest_in(&files, name, &format!("{url} at v{v}"))?;
        if m.version != v {
            return Err(Trouble::Other(format!("the tag `v{v}` in {url} has a manifest with version {} (MOD-21)", m.version)));
        }
        Ok((Entry { version: v, git: url.to_string(), commit, hash, unsafe_code: m.unsafe_code, effects: m.effects.clone() }, m))
    };
    // Every version that somebody asks for is looked at, and the latest of them is taken.
    let mut chosen: BTreeMap<String, (Place, Asked, Option<Entry>, Manifest)> = BTreeMap::new();
    let mut seen: BTreeSet<(String, Option<Version>)> = BTreeSet::new();
    let mut open: VecDeque<(String, Manifest, Option<PathBuf>)> = VecDeque::from([(root.name.clone(), root.clone(), Some(dir.to_path_buf()))]);
    while let Some((by, m, from)) = open.pop_front() {
        for (name, d) in &m.dependencies {
            if *name == root.name {
                return Err(circle(&by, name));
            }
            let asked = Asked { by: by.clone(), version: d.version };
            let place = search.place(&by, name, d, from.as_deref())?;
            if let Some((other, before, ..)) = chosen.get(name) {
                if !search.same_place(other, &place) {
                    return Err(search.wrong(&by, name, "MOD-21", format!("`{name}` comes from two places: {} says {}, and {} says {}. A path in the manifest of `{}` decides for all", before.by, show(other), by, show(&place), root.name)));
                }
                if let (Some(a), Some(b)) = (before.version, d.version)
                    && a.line() != b.line()
                {
                    return Err(search.conflict(name, &asked, before));
                }
            }
            let is_new = seen.insert((name.clone(), d.version));
            match &place {
                Place::Directory(at) => {
                    let m = search.directory(&by, name, d.version, at)?;
                    if !chosen.contains_key(name) {
                        open.push_back((name.clone(), m.clone(), Some(at.clone())));
                        chosen.insert(name.clone(), (place, asked, None, m));
                    }
                }
                Place::Repository(url) if is_new => {
                    let v = d.version.expect("the manifest was checked");
                    let (entry, m) = get(name, url, v)?;
                    open.push_back((name.clone(), m.clone(), None));
                    if chosen.get(name).is_none_or(|c| c.1.version.is_none_or(|old| old < v)) {
                        chosen.insert(name.clone(), (place, asked, Some(entry), m));
                    }
                }
                Place::Repository(_) => {}
            }
        }
    }
    // An older version of a package may have asked for something that nobody needs now.
    let mut needed = BTreeSet::new();
    let mut open: Vec<&Manifest> = vec![&root];
    while let Some(m) = open.pop() {
        for name in m.dependencies.keys() {
            if needed.insert(name.clone()) {
                open.push(&chosen[name].3);
            }
        }
    }
    let lock: Lock = chosen.into_iter().filter(|(n, _)| needed.contains(n)).filter_map(|(n, c)| Some((n, c.2?))).collect();
    let mut report = Report { fetched, ..Report::default() };
    for (name, e) in &lock {
        let before = old.get(name);
        if let Some(more) = before.map(|b| e.gains(b)).filter(|g| !g.is_empty() && !accept.contains(name)) {
            return Err(Trouble::Other(format!(
                "`{name}` {} can do more than {}, which was used until now: {}. Look at what has changed, and if that is right, `opc fetch --accept {name}` takes it (MOD-20)",
                e.version, before.expect("it was compared").version, more.join(", ")
            )));
        }
        if before.is_none_or(|b| b.version != e.version || b.git != e.git) {
            report.changed.push((name.clone(), before.map(|b| b.version), e.version));
        }
    }
    report.removed = old.keys().filter(|n| !lock.contains_key(*n)).cloned().collect();
    let new = lock::write(&lock);
    if lock.is_empty() && !lock_path.exists() {
        // A package that needs nothing from elsewhere has no lock file.
    } else if std::fs::read_to_string(&lock_path).ok().as_deref() != Some(&new) {
        std::fs::write(&lock_path, new).map_err(|e| format!("cannot write {}: {e}", lock_path.display()))?;
    }
    report.lock = lock;
    Ok(report)
}
