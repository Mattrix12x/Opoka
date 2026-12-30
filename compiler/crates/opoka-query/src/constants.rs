//! The values of constants and statics, which are calculated when a program is checked (CMP-1).

use opoka_interp::{explain, Machine, Nowhere, Origin, Points, Stop, COMPILE_TIME_FUEL};
use opoka_mir::mir::Instance;
use opoka_mir::Layouts;
use opoka_tree::{field as f, Node};
use opoka_types::cx::{DefKind, Source, UNSUPPORTED};
use opoka_types::ty::{DefId, Ty, TyKind};
use opoka_types::Program;

/// Calculates every constant and static of the modules chosen, and reports those that have no value
/// or one that a program cannot contain. What has other problems is left alone.
pub fn check(p: &Program, which: impl Fn(&Source) -> bool) {
    let cx = &p.cx;
    let layouts = Layouts::new(cx);
    let chosen: Vec<bool> = cx.modules.iter().map(which).collect();
    let troubled: Vec<(usize, usize)> = cx.problems.borrow().iter().map(|x| (x.module, x.diagnostic.start)).collect();
    for d in cx.all().filter(|d| chosen[cx.def(*d).module]) {
        let def = cx.def(d);
        let given = layouts.alignment(d);
        if given > 1 && cx.generics(d).params.is_empty() {
            let t = if def.kind == DefKind::Static { cx.const_type(d) } else { cx.types.mk(TyKind::Adt(d, Vec::new())) };
            if let Ok(l) = layouts.of(cx.types.plain(t))
                && l.align > given
            {
                let message = format!("`@align({given})` would lower the alignment of `{}`, which is {}", def.name, l.align);
                cx.report(def.module, "MEM-37", def.node, message, None);
            }
        }
        let value = match def.kind {
            DefKind::Const => def.node.node(f::CONST_VALUE),
            DefKind::Static => def.node.node(f::STATIC_VALUE),
            _ => None,
        };
        let Some(value) = value.filter(|_| cx.generics(d).params.is_empty() && !cx.has_no_value(d)) else { continue };
        let span = def.node.span;
        if troubled.iter().any(|(m, at)| *m == def.module && (span.start as usize..=span.end as usize).contains(at)) {
            continue;
        }
        let ty = cx.const_type(d);
        // A static is one value that is never destroyed. Every use of a constant would be one more owner.
        if def.kind == DefKind::Const && layouts.needs_drop(cx.types.plain(cx.norm(ty, &[]))) {
            let message = format!("a constant cannot own anything that has to be destroyed, and a `{}` does", cx.show(ty));
            cx.report(def.module, "CMP-6", value, message, Some("write a function that makes it, or declare a `static` if it is one value for the whole program".into()));
            continue;
        }
        let mut host = Nowhere;
        let mut m = Machine::new(p, &layouts, &mut host);
        let fuel = cx.build.packages.get(cx.package_of(def.module)).and_then(|x| x.fuel).unwrap_or(COMPILE_TIME_FUEL);
        m.fuel = fuel;
        match m.evaluate(&Instance::Value(d, Vec::new())) {
            Err(s) => report(p, d, value, &s, fuel),
            Ok((at, _)) if points_nowhere(&m, at, ty, 0) => {
                let hint = "let it point to a `static` or to a literal".to_string();
                cx.report(def.module, "CMP-6", value, format!("a pointer in `{}` leads to something that only exists while the value is calculated", def.name), Some(hint));
            }
            Ok(_) => {}
        }
    }
}

/// Reports functions that wait for themselves: what such a function needs after a pause has no size (CON-25). Functions
/// with generic parameters are looked at when machine code is made of them.
pub fn check_frames(p: &Program, which: impl Fn(&Source) -> bool) {
    let cx = &p.cx;
    // A graph is only made of what has no other problem.
    if !cx.problems.borrow().is_empty() {
        return;
    }
    let layouts = Layouts::new(cx);
    let chosen: Vec<bool> = cx.modules.iter().map(which).collect();
    for d in cx.all().filter(|d| chosen[cx.def(*d).module] && cx.def(*d).kind == DefKind::Fn) {
        let i = Instance::Fn(d, Vec::new());
        if cx.def(d).node.node(f::FN_BODY).is_none() || !cx.generics(d).params.is_empty() || !opoka_mir::suspends(cx, &i) {
            continue;
        }
        if let Some((pos, name)) = opoka_mir::endless(p, &layouts, &i) {
            let hint = "let a task of its own do that, with `spawn` of a `std.task.Scope`".to_string();
            cx.report_at(pos.module as usize, "CON-25", opoka_tree::Span { start: pos.start, end: pos.end }, format!("`{name}` waits here for a run of itself, so nothing says how much memory it needs"), Some(hint));
        }
    }
}

/// Whether a raw pointer in a value, or in what it borrows, leads to memory that no program has (CMP-6).
fn points_nowhere(m: &Machine, at: u64, ty: Ty, depth: usize) -> bool {
    let Ok(all) = m.addresses(at, ty) else { return false };
    depth < 16 && all.into_iter().any(|(_, (a, points))| match (m.origin(a), points) {
        (Origin::Passing, Points::Anywhere) => true,
        // Statics have been looked at by themselves.
        (Origin::Static(..), _) => false,
        (_, Points::To(e)) => points_nowhere(m, a, e, depth + 1),
        (_, Points::Many(e, n)) => m.size_of(e).is_some_and(|size| (0..n).any(|i| points_nowhere(m, a + i * size, e, depth + 1))),
        _ => false,
    })
}

fn report(p: &Program, d: DefId, value: &Node, s: &Stop, fuel: u64) {
    // What the types found wrong has been said.
    if matches!(s, Stop::Unsupported { message, .. } if message.ends_with("has an error") || p.cx.has_endless() && message.contains("has no size")) {
        return;
    }
    let (module, name) = (p.cx.def(d).module, p.cx.def(d).name);
    let (code, why) = match s {
        Stop::Trap { what, place, .. } => ("CMP-2", format!("{what}, at {place}")),
        Stop::Undefined { .. } => ("CMP-3", explain(s)),
        Stop::Fuel => ("CMP-4", format!("it takes more than {fuel} steps, which `fuel` in the manifest of the package can raise")),
        Stop::Exit(_) | Stop::Unknown { .. } | Stop::Stuck { .. } => ("CMP-3", explain(s)),
        Stop::Unsupported { message, .. } if message.ends_with("depends on itself") => ("CMP-2", explain(s)),
        Stop::Unsupported { .. } => (UNSUPPORTED, explain(s)),
    };
    p.cx.report(module, code, value, format!("`{name}` has no value: {why}"), None);
}
