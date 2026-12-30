//! The middle of the compiler. [`lower()`] turns a checked function into a graph of blocks ([`mir`]),
//! [`elaborate()`] decides which values are destroyed where, and [`layout`] says how values lie in
//! memory. The interpreter and the code generators work on the result.

mod build;
pub mod elaborate;
pub mod layout;
mod lower;
pub mod mir;
mod ops;
pub mod paths;
mod provided;
mod tasks;
pub mod text;
pub mod verify;

pub use build::Unsupported;
pub use elaborate::elaborate;
pub use layout::{Layout, Layouts, NoLayout, Shape};
pub use lower::{lower, name_of};
pub use tasks::{endless, suspends};
pub use verify::{verify, Stage};

use opoka_types::cx::{Cx, Proof};
use opoka_types::ty::{Arg, TraitRef, Ty, TyKind};
use opoka_types::Program;
use mir::{Callee, Instance, Mir, Pos};

/// The graph of a function that is ready to run: each value is destroyed exactly once. It is verified
/// after each step.
pub fn ready<'a>(p: &Program<'a>, layouts: &Layouts<'_, 'a>, inst: &Instance) -> Result<Mir, Unsupported> {
    if let Some(e) = growing(p, inst) {
        return Err(e);
    }
    if let Instance::Task(task, of) = inst {
        // It is made of a graph that is ready.
        let m = tasks::make(p, layouts, *task, of, name_of(p, inst))?;
        return sound(layouts, &m, Stage::Ready).map(|()| m);
    }
    let mut m = lower(p, layouts, inst, true)?;
    sound(layouts, &m, Stage::Lowered)?;
    elaborate(&mut m, layouts);
    sound(layouts, &m, Stage::Ready)?;
    Ok(m)
}

/// Refuses code for types that only grow, which would never end.
fn growing(p: &Program, inst: &Instance) -> Option<Unsupported> {
    let cx = &p.cx;
    let args: &[Arg] = match inst {
        Instance::Fn(_, a) | Instance::Closure(_, a) | Instance::Bare(_, a) | Instance::Value(_, a) | Instance::Provided(_, _, a) => a,
        Instance::Drop(_) | Instance::Call(_) => &[],
        Instance::Task(_, of) => return growing(p, of),
    };
    let own = if let Instance::Drop(t) | Instance::Call(t) | Instance::Provided(_, t, _) = inst { Some(*t) } else { None };
    // What the compiler makes for a type is needed by a function, which is the better one to name. Only a type that has
    // itself inside with larger arguments gets further.
    if !args.iter().filter_map(Arg::ty).any(|t| cx.types.is_huge(t, 1)) && !own.is_some_and(|t| cx.types.is_huge(t, 2)) {
        return None;
    }
    let (mut module, mut span, mut name) = match inst {
        Instance::Fn(d, _) | Instance::Value(d, _) | Instance::Provided(d, ..) => (cx.def(*d).module, cx.def(*d).node.span, cx.path(*d)),
        Instance::Closure(c, _) | Instance::Bare(c, _) => {
            let of = cx.closures.borrow()[*c as usize].owner;
            (cx.def(of).module, cx.def(of).node.span, cx.path(of))
        }
        _ => match own.map(|t| cx.types.kind(t)).as_deref() {
            Some(TyKind::Adt(d, _)) => (cx.def(*d).module, cx.def(*d).node.span, cx.path(*d)),
            _ => (0, Default::default(), "the end of a value".into()),
        },
    };
    // The code may be the library's, and the type that grows the program's.
    let mut at = args.iter().filter_map(Arg::ty).chain(own).find(|t| cx.types.is_huge(*t, 1));
    while let (true, Some(t)) = (cx.modules[module].library, at) {
        at = match &*cx.types.kind(t) {
            TyKind::Adt(d, _) if !cx.modules[cx.def(*d).module].library => {
                (module, span, name) = (cx.def(*d).module, cx.def(*d).node.span, cx.path(*d));
                None
            }
            TyKind::Adt(_, a) | TyKind::Closure(_, a) => a.iter().find_map(Arg::ty),
            TyKind::Tuple(e) => e.first().copied(),
            _ => None,
        };
    }
    let message = format!("`{name}` is needed for a type with more than 100 levels or 10,000 parts: something needs itself with a larger type each time, which never ends (TYP-36)");
    Some(Unsupported { pos: Pos { module: module as u32, start: span.start, end: span.end }, message })
}

/// A graph that breaks a rule goes no further: whatever is made of it would be wrong without a sign.
fn sound(layouts: &Layouts, m: &Mir, stage: Stage) -> Result<(), Unsupported> {
    let Some(first) = verify(layouts, m, stage).into_iter().next() else { return Ok(()) };
    let block = &m.blocks[first.block as usize];
    let pos = block.stmts.get(first.stmt).map_or(block.pos, |s| s.pos);
    Err(Unsupported { pos, message: format!("this compiler made a wrong graph for `{}`, which is a mistake in the compiler: {first}", m.name) })
}

/// The table of a trait object: what destroys the value, if anything does, and its methods.
pub fn table(layouts: &Layouts, me: Ty, object: Ty) -> (Option<Instance>, Vec<Instance>) {
    let b = build::Builder::new(layouts, String::new(), Vec::new(), Default::default(), true, 0);
    let methods = b.slots(object).into_iter().map(|(r, m)| {
        let own = TraitRef { def: r.def, args: std::iter::once(Arg::Ty(me)).chain(r.args[1..].iter().cloned()).collect() };
        match b.method(&own, m, Vec::new()) {
            Callee::Direct(i) => i,
            _ => unreachable!("the type of a value behind `dyn` is known"),
        }
    });
    let methods = methods.collect();
    (layouts.needs_drop(me).then_some(Instance::Drop(me)), methods)
}

/// The method at a position of a trait object's table.
pub fn slot(layouts: &Layouts, object: Ty, slot: u32) -> Option<opoka_types::ty::DefId> {
    let b = build::Builder::new(layouts, String::new(), Vec::new(), Default::default(), true, 0);
    b.slots(object).get(slot as usize).map(|s| s.1)
}

/// Where a place in the source is, as `module:line:column`.
pub fn describe(cx: &Cx, pos: Pos) -> String {
    let Some(m) = cx.modules.get(pos.module as usize) else { return String::new() };
    let (line, column) = cx.position(pos.module as usize, pos.start);
    format!("{}:{line}:{column}", m.path)
}

/// Whether a type is a trait object.
pub fn is_object(cx: &Cx, t: Ty) -> bool {
    matches!(&*cx.types.kind(t), TyKind::Dyn(_))
}

/// Whether a type implements a trait of the language.
pub fn implements(cx: &Cx, t: Ty, name: &str) -> Option<Proof> {
    let def = cx.lang(name)?;
    cx.prove(&TraitRef { def, args: vec![Arg::Ty(t)] }, &[])
}
