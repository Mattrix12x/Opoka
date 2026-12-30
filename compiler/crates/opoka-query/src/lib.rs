//! The parts of the compiler in order: whoever asks something about a program asks here.
//!
//! A check goes through names, types, effects and failures (`opoka-types`), then ownership
//! (`opoka-own`), then the values of constants, which the interpreter calculates.

mod constants;
pub mod store;

use opoka_diag::Diagnostic;
pub use opoka_target::Build;
pub use opoka_types::{Input, Program};
pub use store::Store;
use std::collections::BTreeMap;

/// Runs `work` on a program made of the library and the modules given. `build` says for which machine it is
/// and whether test functions belong to it (CMP-7).
pub fn with_program<T: Send>(modules: &[Input], build: &Build, work: impl FnOnce(&Program) -> T + Send) -> T {
    opoka_types::with_program(modules, build, |p| {
        p.cx.evaluator.set(Some(opoka_interp::length));
        work(p)
    })
}

/// The answer to a check.
#[derive(Debug, Default)]
pub struct Found {
    /// What is wrong, by module.
    pub problems: BTreeMap<String, Vec<Diagnostic>>,
    /// The modules that were looked at. The others are as an earlier run found them: without problems.
    pub checked: Vec<String>,
}

/// What is wrong with the modules that `which` chooses, with their tests.
///
/// What a module means depends on its own text and on the interfaces of the others (P6), so a module
/// is not looked at again when neither has changed since it was found to be correct.
pub fn check(modules: &[Input], build: &Build, which: impl Fn(&str) -> bool + Send + Sync, store: Option<&Store>) -> Found {
    let build = &build.with_tests(true);
    let keys = store.map(|_| keys(modules, build)).unwrap_or_default();
    let known: BTreeMap<&str, String> = modules
        .iter()
        .filter(|m| which(m.path))
        .filter_map(|m| Some((m.path, String::from_utf8(store?.get(keys.get(m.path)?)?).ok()?)))
        .collect();
    let all_known = modules.iter().filter(|m| which(m.path)).all(|m| known.contains_key(m.path));
    // Without a link between modules there is no circle to find.
    if all_known && known.values().all(String::is_empty) {
        return Found::default();
    }
    with_program(modules, build, |p| {
        let chosen = |s: &opoka_types::Source| !s.library && which(s.path) && !known.contains_key(s.path);
        p.check(chosen);
        opoka_own::check(p, chosen);
        constants::check(p, chosen);
        constants::check_frames(p, chosen);
        let mut found = Found { problems: opoka_types::problems(p), checked: Vec::new() };
        for m in p.cx.modules.iter().filter(|s| chosen(s)) {
            found.checked.push(m.path.to_string());
            if let (Some(store), Some(key), None) = (store, keys.get(m.path), found.problems.get(m.path)) {
                store.put(key, p.cx.linked(m.path).join(" ").as_bytes());
            }
        }
        for (module, links) in &known {
            p.cx.add_links(module, links.split_whitespace());
        }
        p.cx.check_cycles(&|m| !p.cx.modules[m].library && which(p.cx.modules[m].path));
        found.problems = opoka_types::problems(p);
        found
    })
}

/// What the check of each module depends on, as a hash.
fn keys(modules: &[Input], build: &Build) -> BTreeMap<String, String> {
    use opoka_tree::{field as f, hash, Kind};
    // A constant that code calculates can change with any function.
    let calculated = modules.iter().any(|m| m.tree.list(f::FILE_ITEMS).iter().any(|n| {
        let mut work = vec![n];
        while let Some(n) = work.pop() {
            if n.kind == Kind::Const && n.node(f::CONST_VALUE).is_some_and(calls) {
                return true;
            }
            work.extend(n.children().filter(|c| matches!(c.kind, Kind::Const | Kind::Impl | Kind::Trait)));
        }
        false
    }));
    let interface = |m: &Input| -> String {
        let mut all = Vec::new();
        for n in m.tree.list(f::FILE_ITEMS) {
            match hash::interface_hash(n) {
                Ok(h) if !calculated => all.push(h.0.to_vec()),
                _ => return store::key(&[m.text.as_bytes()]),
            }
        }
        store::key(&all.iter().map(Vec::as_slice).collect::<Vec<_>>())
    };
    let interfaces: Vec<String> = modules.iter().map(interface).collect();
    let target = format!("{build:?}");
    modules
        .iter()
        .map(|m| {
            let mut parts: Vec<&[u8]> = vec![b"check", target.as_bytes(), m.path.as_bytes(), m.text.as_bytes()];
            for (other, i) in modules.iter().zip(&interfaces).filter(|x| x.0.path != m.path) {
                parts.extend([other.path.as_bytes(), i.as_bytes()]);
            }
            (m.path.to_string(), store::key(&parts))
        })
        .collect()
}

fn calls(n: &opoka_tree::Node) -> bool {
    n.kind == opoka_tree::Kind::Call || n.children().any(calls)
}
