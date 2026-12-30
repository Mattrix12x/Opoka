//! The interpreter. It runs the same graphs as the code generators translate, in a memory where every
//! access is checked, so it finds undefined behaviour that machine code would hide (UNS-10).

mod addresses;
mod code;
mod loans;
mod machine;
pub mod memory;
mod number;
mod order;
mod show;
mod threads;

pub use addresses::{Origin, Points};
pub use machine::{About, Host, Machine, Reply, Request, Stop, NOT_FOUND, NOT_PERMITTED};

use opoka_mir::mir::Instance;
use opoka_mir::Layouts;
use opoka_types::cx::DefKind;
use opoka_types::ty::{Arg, DefId};
use opoka_types::Program;

/// How a program ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// `main` or the test returned.
    Returned,
    /// It failed, and the error has been written to standard error.
    Failed,
    Stopped(Stop),
}

/// `main` of a module.
pub fn main_of(p: &Program, module: &str) -> Option<DefId> {
    let m = p.cx.modules.iter().position(|m| m.path == module)?;
    p.cx.all().find(|d| p.cx.def(*d).module == m && p.cx.def(*d).kind == DefKind::Fn && p.cx.def(*d).parent.is_none() && p.cx.def(*d).name == "main")
}

/// The functions marked `@test` in a module, in source order.
pub fn tests_of(p: &Program, module: &str) -> Vec<DefId> {
    marked(p, module, "test")
}

/// The functions of a module that have an attribute.
pub fn marked(p: &Program, module: &str, attribute: &str) -> Vec<DefId> {
    let Some(m) = p.cx.modules.iter().position(|m| m.path == module) else { return Vec::new() };
    let is_test = |d: &DefId| {
        let def = p.cx.def(*d);
        def.module == m && def.kind == DefKind::Fn && def.node.list(opoka_tree::field::FN_ATTRS).iter().any(|a| a.text(opoka_tree::field::ATTR_NAME) == Some(attribute))
    };
    p.cx.all().filter(is_test).collect()
}

/// A run of a program.
pub struct Ran {
    pub outcome: Outcome,
    /// Whether it had several threads, so that it can go differently in another order.
    pub several: bool,
    pub steps: u64,
}

/// Runs a function without parameters as a program of its own. If it starts threads, `order` says in which of the
/// possible orders they do what others notice.
pub fn run(p: &Program, function: DefId, host: &mut dyn Host, fuel: u64, order: u64) -> Ran {
    run_within(p, function, host, Limits { fuel, order, until: None })
}

/// How far a run may go, and which of the possible orders its threads have.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub fuel: u64,
    pub order: u64,
    pub until: Option<std::time::Instant>,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { fuel: u64::MAX, order: 0, until: None }
    }
}

pub fn run_within(p: &Program, function: DefId, host: &mut dyn Host, limits: Limits) -> Ran {
    let layouts = Layouts::new(&p.cx);
    let mut m = Machine::new(p, &layouts, host);
    (m.fuel, m.order, m.until) = (limits.fuel, limits.order, limits.until);
    let i = Instance::Fn(function, Vec::new());
    let started = match p.cx.absolute(&["std", "sys", "keep_arguments"]) {
        Some((opoka_types::cx::Res::Def(keep), _)) if p.cx.absolute(&["std", "env", "args"]).is_some() => m.keep_arguments(&Instance::Fn(keep, Vec::new())),
        _ => Ok(()),
    };
    let done = started.and_then(|()| m.evaluate(&i)).and_then(|(at, failed)| {
        if !failed {
            return Ok(Outcome::Returned);
        }
        let error = p.cx.sig(function).ty.fails.expect("it failed");
        let error = p.cx.types.plain(error);
        let Some((opoka_types::cx::Res::Def(report), _)) = p.cx.absolute(&["std", "rt", "report_failure"]) else { return Ok(Outcome::Failed) };
        m.call_with(&Instance::Fn(report, vec![Arg::Ty(error)]), at)?;
        Ok(Outcome::Failed)
    });
    let (several, steps) = (m.several, m.steps);
    let outcome = match done {
        Ok(o) => o,
        Err(Stop::Trap { what, place, about }) => {
            let mut text = format!("trap: {what}\n  at {place}\n");
            text.extend(about.calls.iter().map(|c| format!("  called from {c}\n")));
            if let Some(s) = &about.sides {
                text += &format!("  left:  {}\n  right: {}\n", s.0, s.1);
            }
            host.write(2, text.as_bytes());
            Outcome::Stopped(Stop::Trap { what, place, about })
        }
        Err(s) => Outcome::Stopped(s),
    };
    Ran { outcome, several, steps }
}

/// The orders in which a test with threads runs if nobody says how many, and the steps after which no other is tried.
pub const ORDERS: u64 = 64;
const ORDER_STEPS: u64 = 50_000_000;

/// Runs a test in more orders than order 0. Gives the first one in which it does not return, and what is wrong then.
pub fn wrong_order(p: &Program, test: DefId, fuel: u64, orders: u64) -> Option<(u64, Outcome)> {
    let mut left = ORDER_STEPS;
    for order in 1..orders {
        let ran = run(p, test, &mut Nobody, fuel, order);
        if ran.outcome != Outcome::Returned {
            return Some((order, ran.outcome));
        }
        left = left.checked_sub(ran.steps)?;
    }
    None
}

/// A world that takes every text and has none.
struct Nobody;

impl Host for Nobody {
    fn write(&mut self, _: i32, bytes: &[u8]) -> i64 {
        bytes.len() as i64
    }
    fn read(&mut self, _: i32, _: usize) -> Option<Vec<u8>> {
        Some(Vec::new())
    }
}

/// Compile-time code has no world outside (CMP-5).
pub struct Nowhere;

impl Host for Nowhere {
    fn write(&mut self, _: i32, _: &[u8]) -> i64 {
        -1
    }
    fn read(&mut self, _: i32, _: usize) -> Option<Vec<u8>> {
        None
    }
}

/// The value of a constant of type `usize`, for a type that needs it.
pub fn length(p: &Program, d: DefId) -> Result<u64, String> {
    let layouts = Layouts::new(&p.cx);
    let mut host = Nowhere;
    let mut m = Machine::new(p, &layouts, &mut host);
    m.fuel = COMPILE_TIME_FUEL;
    let at = m.evaluate(&Instance::Value(d, Vec::new())).map_err(|s| explain(&s))?.0;
    m.memory().read(at, 8).map(|v| v as u64).map_err(|w| w.0)
}

/// The steps that one evaluation at compile time may take (CMP-4).
pub const COMPILE_TIME_FUEL: u64 = 100_000_000;

/// Why a program stopped, in words.
pub fn explain(s: &Stop) -> String {
    match s {
        Stop::Trap { what, place, about: _ } => format!("it traps: {what} at {place}"),
        Stop::Undefined { what, function } => format!("undefined behaviour: {what} in {function}"),
        Stop::Exit(status) => format!("it ends the program with status {status}"),
        Stop::Fuel => "it takes too many steps".into(),
        Stop::Unsupported { message, place } if place.is_empty() => message.clone(),
        Stop::Unknown { what, place } => format!("{what} (at {place})"),
        Stop::Stuck { threads } => format!("every thread waits for another one: {}", threads.join("; ")),
        Stop::Unsupported { message, place } => format!("{message} (at {place})"),
    }
}
