//! Writes the Rust sources of the compiler as Opoka (TD-183). Types, methods and what closures capture come from rust-analyzer's
//! libraries, so nothing here is guessed from names.
//!
//!     opoka-port --rust-src DIR --out DIR [--only CRATE,..]
mod body;
mod calls;
mod items;
mod iters;
mod names;
mod pats;
mod types;

use names::Names;
use ra_ap_hir::{Crate, Module, Semantics};
use ra_ap_ide_db::RootDatabase;
use ra_ap_load_cargo::{load_workspace_at, LoadCargoConfig, ProcMacroServerChoice};
use ra_ap_paths::{AbsPathBuf, Utf8PathBuf};
use ra_ap_project_model::CargoConfig;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

pub type Sema<'db> = Semantics<'db, RootDatabase>;

/// Everything that the translation of one module needs.
pub struct Port<'db> {
    pub sema: Sema<'db>,
    pub db: &'db RootDatabase,
    pub names: Names,
    /// What could not be written, with its place.
    pub problems: RefCell<BTreeMap<String, usize>>,
    /// What the module that is written needs from others.
    pub uses: RefCell<BTreeSet<String>>,
    pub here: RefCell<String>,
    /// In a constant, everything is there for ever.
    pub fixed: std::cell::Cell<bool>,
    /// The crate is one in which `'a` says that something is borrowed from the syntax trees.
    pub trees: std::cell::Cell<bool>,
    /// What types have of their own, with the head of its `impl`: a type has one, however many there are in Rust.
    pub members: RefCell<Vec<(String, String)>>,
    /// Tables without a name in Rust, and items inside of functions.
    pub beside: RefCell<String>,
    pub tables: std::cell::Cell<usize>,
    /// What is written by hand, by the path of what it replaces.
    pub by_hand: BTreeMap<String, String>,
    pub replaced: RefCell<BTreeSet<String>>,
    /// Files that become a part of the program: where they are, and where the package has them.
    pub inputs: RefCell<BTreeMap<String, std::path::PathBuf>>,
}

impl Port<'_> {
    pub fn problem(&self, what: impl Into<String>) {
        *self.problems.borrow_mut().entry(what.into()).or_insert(0) += 1;
    }
    /// Notes that a name of the library is used.
    pub fn library(&self, path: &str) -> String {
        // Functions of the support module are called by their whole names, since others can have the same.
        if let Some(name) = path.strip_prefix("opc.support.")
            && name.starts_with(|c: char| c.is_ascii_lowercase())
        {
            self.uses.borrow_mut().insert("opc.support".into());
            return format!("support.{name}");
        }
        self.uses.borrow_mut().insert(path.to_string());
        path.rsplit('.').next().unwrap().to_string()
    }
}

/// The pieces of the files `CRATE.op` in a directory. `//# path` starts one.
fn by_hand(dir: &std::path::Path) -> BTreeMap<String, String> {
    let mut all = BTreeMap::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let krate = e.path().file_stem().unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(e.path()).unwrap();
        for piece in text.split("//# ").skip(1) {
            let (path, body) = piece.split_once('\n').unwrap_or((piece, ""));
            all.insert(format!("{krate}.{}", path.trim()), body.trim_end().to_string() + "\n\n");
        }
    }
    all
}

/// The crates that are written, each as one module, those that others need first.
const CRATES: &[&str] = &["target", "diag", "tree", "lir", "syntax", "asm", "library", "types", "mir", "own", "interp", "lower", "opt", "codegen_llvm", "query"];

/// Modules that a compiler does not need to compile: other forms of the tree, and what only tools ask for.
const LEFT_OUT: &[&str] = &["tree.bin", "tree.hash", "diag.explain", "opt.kept", "opt.prove", "opt.profile", "query.store"];

pub fn modules_of(m: Module, db: &RootDatabase, out: &mut Vec<Module>) {
    out.push(m);
    for c in m.children(db) {
        modules_of(c, db, out);
    }
}

fn main() -> anyhow::Result<()> {
    // The largest functions are deep.
    std::thread::Builder::new().stack_size(1 << 30).spawn(translate)?.join().expect("the translation comes to an end")
}

fn translate() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let root = option("--root").unwrap_or_else(|| "..".into());
    let out = std::path::PathBuf::from(option("--out").expect("--out DIR"));
    let only = option("--only");
    let source = AbsPathBuf::assert(Utf8PathBuf::from(option("--rust-src").expect("--rust-src DIR")));
    let cargo = CargoConfig { sysroot: Some(ra_ap_project_model::RustLibSource::Discover), sysroot_src: Some(source), ..CargoConfig::default() };
    let load = LoadCargoConfig { load_out_dirs_from_check: true, with_proc_macro_server: ProcMacroServerChoice::None, prefill_caches: false, num_worker_threads: 2, proc_macro_processes: 1 };
    let (db, _vfs, _) = load_workspace_at(std::path::Path::new(&root), &cargo, &load, &|_| {})?;
    ra_ap_hir::attach_db(&db, || write(&db, &out, only.as_deref()))
}

fn write(db: &RootDatabase, out: &std::path::Path, only: Option<&str>) -> anyhow::Result<()> {
    let sema = Semantics::new(db);
    let mut crates = Vec::new();
    for name in CRATES {
        let full = format!("opoka_{name}");
        let c = Crate::all(db).into_iter().find(|c| c.display_name(db).is_some_and(|d| d.crate_name().as_str() == full));
        let Some(c) = c else { continue };
        let mut modules = Vec::new();
        modules_of(c.root_module(db), db, &mut modules);
        crates.push((name.to_string(), modules));
    }
    let names = Names::new(db, &sema, &crates);
    let port = Port { sema, db, names, problems: Default::default(), uses: Default::default(), here: Default::default(), fixed: Default::default(), trees: Default::default(), members: Default::default(), beside: Default::default(), tables: Default::default(), by_hand: by_hand(std::path::Path::new("by-hand")), replaced: Default::default(), inputs: Default::default() };
    std::fs::create_dir_all(out)?;
    for (name, modules) in &crates {
        if only.is_some_and(|o| !o.split(',').any(|x| x == name)) {
            continue;
        }
        port.uses.borrow_mut().clear();
        *port.here.borrow_mut() = name.clone();
        port.trees.set(Port::from_trees(name));
        let mut text = String::new();
        for m in modules {
            let own = m.name(db).map_or(String::new(), |n| n.as_str().to_string());
            if !LEFT_OUT.contains(&format!("{name}.{own}").as_str()) {
                port.module(*m, &mut text);
            }
        }
        for (head, body) in port.members.take() {
            text += &format!("{head} {{\n{body}}}\n\n");
        }
        port.tables.set(0);
        // Imports that pieces written by hand need.
        if let Some(more) = port.by_hand.get(&format!("{name}.use")) {
            port.uses.borrow_mut().extend(more.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from));
        }
        text += port.by_hand.get(&format!("{name}.more")).map_or("", |t| t.as_str());
        let uses: String = port.uses.borrow().iter().map(|u| format!("use {u};\n")).collect();
        std::fs::write(out.join(format!("{}.op", names::module(name))), format!("//! Written by `compiler/port` from `opoka-{}`.\n\n{uses}\n{text}", name.replace('_', "-")))?;
        eprintln!("{name}: {} lines", text.lines().count());
    }
    for (to, from) in port.inputs.borrow().iter() {
        let to = out.join("..").join(to);
        std::fs::create_dir_all(to.parent().unwrap())?;
        std::fs::copy(from, to)?;
    }
    for (p, n) in port.problems.borrow().iter() {
        eprintln!("{n:5} {p}");
    }
    for p in port.by_hand.keys().filter(|p| !p.ends_with(".use") && !p.ends_with(".more") && !port.replaced.borrow().contains(*p) && only.is_none_or(|o| o.split(',').any(|x| p.starts_with(&format!("{x}."))))) {
        eprintln!("      by hand, but there is no {p}");
    }
    Ok(())
}
