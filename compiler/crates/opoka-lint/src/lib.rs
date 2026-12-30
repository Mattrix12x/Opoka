//! Lints: what the language allows and is most likely not what somebody meant. Each has a name and a number, and
//! `docs/LINTS.md` explains it. They look only at programs without errors.

mod bodies;
mod flow;
mod items;

use opoka_diag::lint::{Level, LINTS};
use opoka_diag::{Diagnostic, Fix, Severity};
use opoka_syntax::decl::decls;
use opoka_tree::{field as f, Kind as K, Node, Span};
use opoka_types::cx::{Cx, Source};
use opoka_types::Program;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Which lints are on, and how much they matter.
#[derive(Clone, Debug, Default)]
pub struct Levels(BTreeMap<&'static str, Level>);

impl Levels {
    /// Sets the level of a lint by its name or its number.
    pub fn set(&mut self, name: &str, level: Level) -> Result<(), String> {
        let lint = LINTS.iter().find(|l| l.name == name || l.code == name).ok_or_else(|| format!("there is no lint `{name}`; `opc lint --list` shows them"))?;
        self.0.insert(lint.code, level);
        Ok(())
    }
    fn of(&self, code: &str) -> Level {
        self.0.get(code).copied().unwrap_or_else(|| LINTS.iter().find(|l| l.code == code).expect("a lint that exists").level)
    }
}

/// Collects what the lints find.
pub(crate) struct Found<'p, 'a> {
    cx: &'p Cx<'a>,
    levels: &'p Levels,
    out: RefCell<Vec<(usize, Diagnostic)>>,
}

impl Found<'_, '_> {
    fn on(&self, code: &str) -> bool {
        self.levels.of(code) != Level::Off
    }

    fn say(&self, code: &'static str, module: usize, at: Span, message: impl Into<String>, hint: Option<&str>, fix: Option<Fix>) {
        let level = self.levels.of(code);
        if level == Level::Off || at.end <= at.start {
            return;
        }
        let mut d = Diagnostic::error(code, at.start as usize, at.end as usize, message);
        d.severity = if level == Level::Error { Severity::Error } else { Severity::Warning };
        d.hint = hint.map(str::to_string);
        d.fixes.extend(fix);
        let mut out = self.out.borrow_mut();
        if !out.iter().any(|(m, x)| *m == module && (x.code, x.start) == (d.code, d.start)) {
            out.push((module, d));
        }
    }

    /// The text of a node.
    fn text(&self, module: usize, at: Span) -> &str {
        self.cx.modules[module].text.get(at.start as usize..at.end as usize).unwrap_or("")
    }
}

/// Looks at the modules that `which` chooses. They have been checked, and have no errors.
pub fn check(p: &Program, levels: &Levels, which: impl Fn(&Source) -> bool) -> BTreeMap<String, Vec<Diagnostic>> {
    let found = Found { cx: &p.cx, levels, out: RefCell::default() };
    let chosen: Vec<bool> = p.cx.modules.iter().map(which).collect();
    items::check(&found, &chosen);
    bodies::check(p, &found, &chosen);
    flow::check(p, &found, &chosen);
    let mut out: BTreeMap<String, Vec<Diagnostic>> = BTreeMap::new();
    for (m, mut d) in found.out.into_inner() {
        let s = &p.cx.modules[m];
        let all = decls(s.path, s.tree);
        // The innermost declaration around it, and what the ones around that allow.
        let around: Vec<_> = all.iter().filter(|x| (x.node.span.start as usize) <= d.start && d.end <= x.node.span.end as usize).collect();
        let allowed = around.iter().any(|x| allows(x.node, d.code)) || s.tree.list(f::FILE_ITEMS).iter().any(|n| n.span.start as usize <= d.start && d.end <= n.span.end as usize && allows(n, d.code));
        if allowed {
            continue;
        }
        d.decl = around.iter().min_by_key(|x| x.node.span.end - x.node.span.start).map(|x| x.path.clone());
        out.entry(s.path.to_string()).or_default().push(d);
    }
    for list in out.values_mut() {
        opoka_diag::sort(list);
    }
    out
}

/// Whether a declaration has `@allow(name, "reason")` for a lint (ATT-17).
fn allows(n: &Node, code: &str) -> bool {
    let first = n.kind.info().fields.first().is_some_and(|x| x.name == "attrs");
    let name = LINTS.iter().find(|l| l.code == code).map_or("", |l| l.name);
    first && n.list(0).iter().any(|a| a.text(f::ATTR_NAME) == Some("allow") && a.list(f::ATTR_ARGS).iter().any(|w| w.kind == K::AttrWord && w.text(f::ATTR_WORD_NAME) == Some(name)))
}
