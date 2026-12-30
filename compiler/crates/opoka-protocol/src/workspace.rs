//! A set of modules in memory: what the protocol's methods work on.

use opoka_query::Store;
use opoka_diag::Diagnostic;
use opoka_syntax::check::{check_for, merge, Checked};
use opoka_syntax::decl::{decls, Decl, Place};
use opoka_syntax::edit::{apply, Edit, Refusal};
use opoka_syntax::names::{in_prelude, uses};
use opoka_syntax::print::print;
use opoka_target::Build;
use opoka_tree::path::child;
use opoka_tree::{field as f, hash, Kind, Node, Value};
use std::collections::{BTreeMap, BTreeSet};

pub struct Module {
    pub text: String,
    pub checked: Checked,
    /// Where each DeclPath leads. A name that is declared twice leads to several places.
    index: BTreeMap<String, Vec<Place>>,
    /// The path of each imported name.
    imports: BTreeMap<String, Vec<String>>,
}

impl Module {
    fn new(name: &str, text: String, build: &Build) -> Module {
        let checked = check_for(name, &text, build);
        let mut index: BTreeMap<String, Vec<Place>> = BTreeMap::new();
        for d in decls(name, &checked.tree) {
            index.entry(d.path).or_default().push(d.place);
        }
        let mut imports = BTreeMap::new();
        for n in checked.tree.list(f::FILE_ITEMS).iter().filter(|n| n.kind == Kind::Use) {
            let path = n.texts(f::USE_PATH).to_vec();
            let name = n.text(f::USE_ALIAS).map(str::to_string).or(path.last().cloned());
            imports.insert(name.unwrap_or_default(), path);
        }
        Module { text, checked, index, imports }
    }
}

#[derive(Default)]
pub struct Workspace {
    /// The machine that the modules are for. It is set before a module is opened.
    pub build: Build,
    pub modules: BTreeMap<String, Module>,
    /// Keeps what checks find from one run to the next.
    pub store: Option<Store>,
    /// Modules of other packages, which are part of the program but not what is worked on, with their files.
    pub others: BTreeMap<String, String>,
    /// The files that modules come from, for clients that work with files.
    pub files: BTreeMap<String, String>,
    /// Which lints are on.
    pub levels: opoka_lint::Levels,
    /// Libraries of the system that packages say they need.
    pub libraries: Vec<String>,
}

/// What the names of a declaration refer to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Dependencies {
    /// Declarations of open modules.
    pub declarations: BTreeSet<String>,
    /// Imported names whose modules are not open.
    pub external: BTreeSet<String>,
    /// Names that are neither declared, imported nor in the prelude.
    pub unresolved: BTreeSet<String>,
    /// Members of values, which only types can resolve.
    pub members: BTreeSet<String>,
}

/// How a declaration changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    Removed,
    /// What its users rely on changed (REP-15).
    Interface,
    /// Only what its users cannot see changed.
    Body,
}

pub struct Outcome {
    /// The new text of each module that changed, with the problems it has now.
    pub modules: BTreeMap<String, (String, Vec<Diagnostic>)>,
    pub changed: Vec<(String, Change)>,
    /// The declarations that use one whose interface changed or that is gone.
    pub recheck: BTreeSet<String>,
    pub lost_comments: Vec<(usize, Vec<String>)>,
}

pub enum EditError {
    /// The refused edits, by index.
    Refused(Vec<(usize, Refusal)>),
    /// The edits fit, but the text of this module would not parse, or two of its declarations would
    /// have one address, and that was not so before.
    Broken { module: String, after: Box<Module> },
}

impl Workspace {
    pub fn open(&mut self, name: &str, text: String) {
        self.modules.insert(name.to_string(), Module::new(name, text, &self.build));
    }

    /// Opens several modules, on all processors.
    pub fn open_all(&mut self, all: Vec<(String, String)>) {
        let read = opoka_target::together(all, |_, (name, text)| (Module::new(&name, text, &self.build), name));
        self.modules.extend(read.into_iter().map(|(m, name)| (name, m)));
    }

    /// The open modules, as the compiler takes them.
    pub fn inputs(&self) -> Vec<opoka_types::Input<'_>> {
        self.modules.iter().map(|(path, m)| opoka_types::Input { path, text: &m.text, tree: &m.checked.tree }).collect()
    }

    /// What is wrong with some of the modules: their own problems, and those that the whole program
    /// shows.
    pub fn problems(&self, names: &[&str]) -> BTreeMap<String, Vec<Diagnostic>> {
        let mut found = opoka_query::check(&self.inputs(), &self.build, |m| names.contains(&m), self.store.as_ref()).problems;
        let mut out = BTreeMap::new();
        for &name in names {
            let checked = &self.modules[name].checked;
            let mut list = checked.diagnostics.clone();
            merge(name, &checked.tree, found.remove(name).unwrap_or_default(), &mut list);
            opoka_types::drop_explained(&mut list);
            out.insert(name.to_string(), list);
        }
        out
    }

    /// What the lints find in some of the modules. The whole program has no errors.
    pub fn lints(&self, names: &[&str]) -> BTreeMap<String, Vec<Diagnostic>> {
        opoka_query::with_program(&self.inputs(), &self.build.with_tests(true), |p| opoka_lint::check(p, &self.levels, |s| names.contains(&s.path)))
    }

    /// The modules that are worked on.
    pub fn own(&self) -> Vec<&str> {
        self.modules.keys().map(String::as_str).filter(|m| !self.others.contains_key(*m)).collect()
    }

    /// Applies the fixes that are certain to a module: those of syntax, then those that follow from its
    /// types, until none is left. Returns the line and the title of each.
    pub fn repair(&mut self, name: &str) -> Vec<(usize, String)> {
        let (text, mut done) = opoka_syntax::repair::repair(name, &self.modules[name].text);
        self.open(name, text);
        done.extend(self.rounds(name, |ws| ws.problems(&[name]).remove(name).unwrap_or_default()));
        done
    }

    /// Applies the fixes of lints that are certain. The module has no errors before, and none after it.
    pub fn tidy(&mut self, name: &str) -> Vec<(usize, String)> {
        self.rounds(name, |ws| {
            let errors = ws.problems(&[name]).remove(name).unwrap_or_default();
            if errors.is_empty() { ws.lints(&[name]).remove(name).unwrap_or_default() } else { errors }
        })
    }

    fn rounds(&mut self, name: &str, problems: impl Fn(&Workspace) -> Vec<Diagnostic>) -> Vec<(usize, String)> {
        let mut done = Vec::new();
        let count = |list: &[Diagnostic], d: &Diagnostic| list.iter().filter(|x| (x.code, &x.message, &x.decl, &x.node) == (d.code, &d.message, &d.decl, &d.node)).count();
        let mut found = problems(self);
        let mut declared = BTreeSet::new();
        // What a fix did not help, by what identifies a problem.
        let mut refused: BTreeSet<(&'static str, String, Option<String>)> = BTreeSet::new();
        let who = |d: &Diagnostic| (d.code, d.message.clone(), d.decl.clone());
        // Fixes are tried together, and one by one if that does not work.
        let mut alone = 0;
        for _ in 0..100 {
            // A clause that the round before has written can grow. Only one that somebody else wrote is a decision.
            for d in found.iter_mut().filter(|d| d.code == "EFF-6" && d.decl.as_ref().is_some_and(|x| declared.contains(x))) {
                d.fixes.iter_mut().for_each(|f| f.grade = opoka_diag::Grade::Auto);
            }
            let text = self.modules[name].text.clone();
            let certain = |d: &&Diagnostic| d.fixes.first().is_some_and(|f| f.grade == opoka_diag::Grade::Auto) && !refused.contains(&who(d));
            let all: Vec<Diagnostic> = found.iter().filter(certain).cloned().collect();
            let chosen = if alone == 0 { &all[..] } else { all.get(..1).unwrap_or_default() };
            let (next, applied) = opoka_syntax::repair::round(&text, chosen);
            if applied.is_empty() {
                break;
            }
            self.open(name, next);
            let left = problems(self);
            // If a problem is still there after its fix, or there are more of its kind or an earlier one, the round is taken back. A fix can show
            // what was hidden before: the import of a type lets the checks see how it is used.
            let last = applied.iter().map(|a| opoka_diag::stage(chosen[a.problem].code)).max().unwrap_or(0);
            let errors = |list: &[Diagnostic]| list.iter().filter(|d| opoka_diag::stage(d.code) <= last && !d.code.starts_with("LNT-")).count();
            if errors(&left) > errors(&found) || applied.iter().any(|a| count(&left, &chosen[a.problem]) >= count(&found, &chosen[a.problem])) {
                self.open(name, text);
                if applied.len() == 1 {
                    refused.insert(who(&chosen[applied[0].problem]));
                }
                alone = all.len().max(1);
                continue;
            }
            alone = alone.saturating_sub(1);
            declared.extend(applied.iter().map(|a| &chosen[a.problem]).filter(|d| d.code == "EFF-6").filter_map(|d| d.decl.clone()));
            done.extend(applied.into_iter().map(|a| (a.line, a.title)));
            found = left;
        }
        done
    }

    /// The open module that a DeclPath starts with, or is.
    pub fn module_of(&self, path: &str) -> Option<&str> {
        let mut prefixes = path.rmatch_indices('.').map(|(i, _)| &path[..i]);
        let found = self.modules.get_key_value(path).or_else(|| prefixes.find_map(|p| self.modules.get_key_value(p)));
        found.map(|(k, _)| k.as_str())
    }

    /// The declaration a DeclPath names.
    pub fn decl(&self, path: &str) -> Result<(&str, Decl<'_>), String> {
        let module = self.module_of(path).ok_or_else(|| self.no_module(path))?;
        if module == path {
            return Err(format!("`{path}` is a module; this takes a declaration in it"));
        }
        let m = &self.modules[module];
        match m.index.get(path).map(Vec::as_slice) {
            Some(&[place]) => {
                let file = &m.checked.tree;
                let node = place.steps(file).into_iter().fold(file, |n, at| child(n, at).expect("the index matches the tree"));
                Ok((module, Decl { path: path.to_string(), place, node }))
            }
            None => Err(format!("no declaration is named `{path}`")),
            Some(_) => Err(format!("`{path}` names more than one declaration, so it addresses none (REP-9)")),
        }
    }

    /// Whether a DeclPath names something in an open module.
    fn exists(&self, path: &str) -> bool {
        self.module_of(path).is_some_and(|m| self.modules[m].index.contains_key(path))
    }

    pub fn no_module(&self, path: &str) -> String {
        let open: Vec<&str> = self.modules.keys().map(String::as_str).collect();
        match open.is_empty() {
            true => format!("no module is open, so `{path}` names nothing; use `open` first"),
            false => format!("`{path}` is in no open module; the open modules are {}", open.join(", ")),
        }
    }

    /// Follows the names a declaration uses, in the order of MOD-8.
    pub fn dependencies(&self, module: &str, decl: &Node, place: Place) -> Dependencies {
        let m = &self.modules[module];
        let mut out = Dependencies::default();
        let block = match place {
            Place::Member(i, _) => m.checked.tree.list(f::FILE_ITEMS).get(i),
            Place::Item(_) => None,
        };
        let u = uses(decl, block);
        out.members.extend(u.members);
        for path in u.names.into_iter().map(|u| u.path) {
            let first = path[0].as_str();
            let item = format!("{module}.{first}");
            if decl.kind == Kind::Use {
                self.follow(&mut out, &path);
            } else if m.index.contains_key(&item) {
                self.add(&mut out, item, &path[1..]);
            } else if let Some(import) = m.imports.get(first) {
                self.follow(&mut out, &[import.as_slice(), &path[1..]].concat());
            } else if in_prelude(first) {
                // The prelude never changes within a language version.
            } else if path.len() > 1 {
                self.follow(&mut out, &path);
            } else {
                out.unresolved.insert(first.to_string());
            }
        }
        out
    }

    /// A path that starts at a package.
    fn follow(&self, out: &mut Dependencies, path: &[String]) {
        let full = path.join(".");
        match self.module_of(&full) {
            Some(module) if module != full => {
                let depth = module.split('.').count();
                let item = format!("{module}.{}", path[depth]);
                if self.exists(&item) {
                    self.add(out, item, &path[depth + 1..]);
                } else {
                    out.unresolved.insert(item);
                }
            }
            _ => {
                out.external.insert(full);
            }
        }
    }

    /// Adds an item, and the member of it that the path names.
    fn add(&self, out: &mut Dependencies, item: String, rest: &[String]) {
        if let Some(member) = rest.first().map(|m| format!("{item}.{m}"))
            && self.exists(&member) {
                out.declarations.insert(member);
            }
        out.declarations.insert(item);
    }

    /// The declarations that use the one named `path`, and those that use a member of its name on
    /// a value, which may be this one.
    pub fn dependents(&self, path: &str) -> (BTreeSet<String>, BTreeSet<String>) {
        let member = path.rsplit('.').next().unwrap_or(path);
        let (mut sure, mut possible) = (BTreeSet::new(), BTreeSet::new());
        for (module, m) in &self.modules {
            for d in decls(module, &m.checked.tree) {
                // Members are listed on their own, so a block of members counts for its header.
                let on = self.dependencies(module, &header(d.node), d.place);
                if on.declarations.contains(path) {
                    sure.insert(d.path);
                } else if on.members.contains(member) {
                    possible.insert(d.path);
                }
            }
        }
        sure.remove(path);
        possible.remove(path);
        (sure, possible)
    }

    /// Applies a batch of edits to every module it addresses, or to none.
    pub fn edit(&mut self, edits: &[Edit], keep: bool) -> Result<Outcome, EditError> {
        let mut by_module: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut refused = Vec::new();
        for (i, e) in edits.iter().enumerate() {
            match self.module_of(&e.target) {
                Some(m) => by_module.entry(m.to_string()).or_default().push(i),
                None => refused.push((i, Refusal::Target(self.no_module(&e.target)))),
            }
        }
        let mut trees = BTreeMap::new();
        let mut lost_comments = Vec::new();
        for (module, indexes) in &by_module {
            let batch: Vec<Edit> = indexes.iter().map(|&i| edits[i].clone()).collect();
            match apply(module, &self.modules[module].checked.tree, &batch) {
                Ok(a) => {
                    lost_comments.extend(a.lost_comments.into_iter().map(|(i, c)| (indexes[i], c)));
                    trees.insert(module.clone(), a.file);
                }
                Err(r) => refused.extend(r.into_iter().map(|(i, r)| {
                    let r = if let Refusal::Overlap(o) = r { Refusal::Overlap(indexes[o]) } else { r };
                    (indexes[i], r)
                })),
            }
        }
        if !refused.is_empty() {
            refused.sort_by_key(|&(i, _)| i);
            return Err(EditError::Refused(refused));
        }
        lost_comments.sort_by_key(|&(i, _)| i);
        // Reading the printed text back gives the canonical tree (REP-6), and shows any error that
        // only the combination of the edits causes.
        let mut after = BTreeMap::new();
        for (module, tree) in trees {
            let text = print(&check_for(&module, &print(&tree), &self.build).tree);
            let new_module = Module::new(&module, text, &self.build);
            let mut before = self.modules[&module].checked.structure.clone();
            let new = new_module.checked.structure.iter().any(|e| match before.iter().position(|b| b == e) {
                Some(i) => {
                    before.remove(i);
                    false
                }
                None => true,
            });
            if new {
                return Err(EditError::Broken { module, after: Box::new(new_module) });
            }
            after.insert(module, new_module);
        }
        let mut changed = Vec::new();
        for (module, new) in &after {
            changed.extend(changes(module, &self.modules[module].checked.tree, &new.checked.tree));
        }
        // Users of what is gone are found before the change, users of what is new after it.
        let mut recheck = BTreeSet::new();
        let affects = |c: Change| matches!(c, Change::Removed | Change::Interface);
        for (path, _) in changed.iter().filter(|&&(_, c)| affects(c)) {
            recheck.extend(self.dependents(path).0);
        }
        let mut old = Vec::new();
        let names: Vec<String> = after.keys().cloned().collect();
        for (module, new) in after {
            old.extend(self.modules.insert(module.clone(), new).map(|m| (module, m)));
        }
        for (path, _) in changed.iter().filter(|&&(_, c)| affects(c) || c == Change::Added) {
            recheck.extend(self.dependents(path).0);
        }
        recheck.retain(|p| self.decl(p).is_ok());
        for (path, _) in &changed {
            recheck.remove(path);
        }
        let mut found = self.problems(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let modules = names.into_iter().map(|n| { let d = found.remove(&n).unwrap_or_default(); (n.clone(), (self.modules[&n].text.clone(), d)) }).collect();
        if !keep {
            self.modules.extend(old);
        }
        Ok(Outcome { modules, changed, recheck, lost_comments })
    }
}

/// A declaration without the members that have addresses of their own.
pub fn header(n: &Node) -> Node {
    let members = match n.kind {
        Kind::Impl => f::IMPL_MEMBERS,
        Kind::Trait => f::TRAIT_MEMBERS,
        Kind::ExternBlock => f::EXTERN_BLOCK_MEMBERS,
        _ => return n.clone(),
    };
    let mut n = n.clone();
    n.set(members, Value::List(Vec::new()));
    n
}

/// The declarations that differ between two trees of a module, in the order of the new one.
fn changes(module: &str, old: &Node, new: &Node) -> Vec<(String, Change)> {
    // Items with errors have no hashes, and are compared as text.
    let hashes = |tree: &Node| -> Vec<(String, String, String)> {
        let of = |n: &Node, h: fn(&Node) -> Result<hash::Hash, String>| h(n).map_or_else(|_| n.text(f::ERROR_RAW).unwrap_or("").to_string(), |h| h.to_string());
        decls(module, tree)
            .into_iter()
            .map(|d| {
                let own = header(d.node);
                (d.path, of(&own, hash::interface_hash), of(&own, hash::body_hash))
            })
            .collect()
    };
    let mut gone: BTreeMap<String, (String, String)> = hashes(old).into_iter().map(|(p, i, b)| (p, (i, b))).collect();
    let mut out = Vec::new();
    for (path, interface, body) in hashes(new) {
        let change = match gone.remove(&path) {
            None => Change::Added,
            Some((i, _)) if i != interface => Change::Interface,
            Some((_, b)) if b != body => Change::Body,
            Some(_) => continue,
        };
        out.push((path, change));
    }
    out.extend(gone.into_keys().map(|path| (path, Change::Removed)));
    out
}
