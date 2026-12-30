//! Semantic analysis of whole programs: what every name refers to, the type of every expression, and
//! the rules about types, effects and failures (chapters 04, 06, 07 and 09).

mod builtin;
mod call;
pub mod check;
pub mod cx;
mod expr;
pub mod hir;
pub mod items;
mod pattern;
mod repair;
mod roles;
pub mod ty;
mod usage;

pub use builtin::methods_of;

pub use cx::Source;
pub use items::Program;

use opoka_diag::Diagnostic;
use opoka_syntax::cfg::select;
use opoka_syntax::derive::expand;
use opoka_target::Build;
use opoka_tree::Node;
use std::collections::BTreeMap;

/// The checks go as deep as the program is nested, and need more stack than a thread has by default.
const STACK: usize = 256 << 20;

/// A module of the program that is looked at.
#[derive(Clone, Copy)]
pub struct Input<'t> {
    pub path: &'t str,
    pub text: &'t str,
    pub tree: &'t Node,
}

/// Runs `work` on a program made of the library and the modules given, as a build includes them.
pub fn with_program<T: Send>(modules: &[Input], build: &Build, work: impl FnOnce(&Program) -> T + Send) -> T {
    let selected: Vec<Option<Node>> = modules.iter().map(|m| select(m.tree, &build.of(m.path))).collect();
    let trees: Vec<&Node> = modules.iter().zip(&selected).map(|(m, s)| s.as_ref().unwrap_or(m.tree)).collect();
    let derived: Vec<Option<Node>> = trees.iter().map(|t| expand(t)).collect();
    let there = |m: &&opoka_library::Module| (build.target.hosted() || !m.needs_a_system()) && !modules.iter().any(|own| own.path == m.path);
    let texts: Vec<&str> = modules.iter().map(|m| m.text).collect();
    // What the library has for one kind of processor only is left out for the others, with what is derived from it.
    let parts: Vec<(&opoka_library::Module, Option<Node>)> = opoka_library::needed(&texts).into_iter().filter(there).map(|m| (m, select(&m.tree, build))).collect();
    let again: Vec<Option<Node>> = parts.iter().map(|(_, s)| s.as_ref().and_then(expand)).collect();
    let library = parts.iter().zip(&again).map(|((m, s), d)| {
        let (tree, derived) = if let Some(t) = s { (t, d.as_ref()) } else { (&m.tree, m.derived.as_ref()) };
        Source { path: m.path, text: m.text, tree, derived, library: true }
    });
    let own = modules.iter().zip(&trees).zip(&derived).map(|((m, t), d)| Source { path: m.path, text: m.text, tree: t, derived: d.as_ref(), library: false });
    let sources: Vec<Source> = library.chain(own).collect();
    std::thread::scope(|s| {
        let run = move || work(&Program::new(sources, build.clone()));
        std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, run).expect("a thread can be started").join().unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

/// The problems that have been found, by module.
pub fn problems(p: &Program) -> BTreeMap<String, Vec<Diagnostic>> {
    let mut out: BTreeMap<String, Vec<Diagnostic>> = BTreeMap::new();
    for x in p.cx.problems.borrow().iter() {
        out.entry(p.cx.modules[x.module].path.to_string()).or_default().push(x.diagnostic.clone());
    }
    out
}

/// An error without an explanation matters only in a module where nothing else is wrong. Some checks
/// are made elsewhere, so whoever joins their results calls this.
pub fn drop_explained(all: &mut Vec<Diagnostic>) {
    if all.iter().any(|d| d.message != items::LOST) {
        all.retain(|d| d.message != items::LOST);
    }
}
