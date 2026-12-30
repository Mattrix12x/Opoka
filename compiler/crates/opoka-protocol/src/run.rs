//! Running what is in the workspace, and what is known about its types (PRO-20, PRO-21). A program
//! runs in the interpreter, which has no files, no network and no clock: it reads the text that the
//! request gives, and what it writes becomes part of the response.

use crate::methods::{checked, module, not_found, reply, target, text, Params, Reply};
use crate::{Error, Workspace, REFUSED};
use opoka_diag::Lines;
use opoka_interp::{Host, Outcome, Ran, Stop};
use opoka_types::cx::DefKind;
use opoka_types::hir::{walk, Expr, ExprKind};
use opoka_types::ty::DefId;
use opoka_types::Program;
use serde_json::{json, Value};

/// How many steps a program may take if the request does not say.
const STEPS: u64 = 20_000_000;
/// How much of what a program writes is returned.
const OUTPUT: usize = 1 << 20;

/// The world of a program that a request runs.
#[derive(Default)]
struct Request {
    input: Vec<u8>,
    read: usize,
    out: Vec<u8>,
    err: Vec<u8>,
}

impl Host for Request {
    fn write(&mut self, fd: i32, bytes: &[u8]) -> i64 {
        let to = match fd {
            1 => &mut self.out,
            2 => &mut self.err,
            _ => return -1,
        };
        let room = OUTPUT.saturating_sub(to.len());
        to.extend(&bytes[..bytes.len().min(room)]);
        bytes.len() as i64
    }
    fn read(&mut self, fd: i32, count: usize) -> Option<Vec<u8>> {
        if fd != 0 {
            return None;
        }
        let end = self.input.len().min(self.read.saturating_add(count));
        let part = self.input[self.read..end].to_vec();
        self.read = end;
        Some(part)
    }
}

/// Runs a function in one order and says how it went.
fn execute(p: &Program, function: DefId, input: &str, steps: u64, order: u64) -> (Value, Ran) {
    let mut host = Request { input: input.as_bytes().to_vec(), ..Request::default() };
    let ran = opoka_interp::run(p, function, &mut host, steps, order);
    let (word, about) = match &ran.outcome {
        Outcome::Returned => ("returned", None),
        Outcome::Failed => ("failed", None),
        Outcome::Stopped(s) => match s {
            Stop::Trap { what, place, about: more } => {
                // `module:line:column`; a module's path has no colon.
                let mut at = place.rsplitn(3, ':');
                let mut number = || at.next().and_then(|n| n.parse::<u64>().ok());
                let (col, line) = (number(), number());
                let mut about = json!({"what": what, "module": at.next(), "line": line, "col": col});
                if let Some(s) = &more.sides {
                    (about["left"], about["right"]) = (json!(s.0), json!(s.1));
                }
                if !more.calls.is_empty() {
                    about["calls"] = json!(more.calls);
                }
                ("trapped", Some(about))
            }
            Stop::Undefined { what, function } => ("undefined", Some(json!({"what": what, "in": function}))),
            Stop::Exit(status) => ("exited", Some(json!({"status": status}))),
            Stop::Fuel => ("out_of_steps", Some(json!({"steps": steps}))),
            Stop::Unsupported { message, place } => ("unsupported", Some(json!({"what": message, "at": place}))),
            Stop::Unknown { what, place } => ("unsupported", Some(json!({"what": what, "at": place}))),
            Stop::Stuck { threads } => ("stuck", Some(json!({"threads": threads}))),
        },
    };
    let shown = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    let mut r = json!({"outcome": word, "stdout": shown(host.out), "stderr": shown(host.err)});
    if let Some(about) = about {
        r["about"] = about;
    }
    if order > 0 {
        r["order"] = json!(order);
    }
    (r, ran)
}

fn number(p: &Params, name: &str) -> Option<u64> {
    p.get(name).and_then(Value::as_u64)
}

/// Only a program without problems can run.
fn sound(ws: &Workspace) -> Result<(), Error> {
    let names: Vec<&str> = ws.modules.keys().map(String::as_str).collect();
    let r = checked(ws, &names, Default::default());
    let count = r["errors"].as_u64().unwrap_or(0);
    if count == 0 {
        return Ok(());
    }
    let mut e = Error::new(REFUSED, format!("the program has {count} problem{}, so it cannot run", if count == 1 { "" } else { "s" }));
    e.data = Some(json!({"diagnostics": r["diagnostics"]}));
    Err(e)
}

fn steps(p: &Params) -> u64 {
    number(p, "steps").unwrap_or(STEPS)
}

pub(crate) fn run_main(ws: &mut Workspace, p: &Params) -> Reply {
    let only = p.get("module").and_then(Value::as_str);
    if let Some(name) = only {
        module(ws, name)?;
    }
    sound(ws)?;
    let names: Vec<String> = ws.modules.keys().filter(|n| only.is_none_or(|o| o == *n)).cloned().collect();
    let done = opoka_query::with_program(&ws.inputs(), &ws.build.with_tests(false), |program| {
        let mains: Vec<DefId> = names.iter().filter_map(|n| opoka_interp::main_of(program, n)).collect();
        match mains[..] {
            [main] => Ok(execute(program, main, text(p, "input"), steps(p), number(p, "order").unwrap_or(0)).0),
            [] => Err("there is no `fn main()` to run (MOD-17)".to_string()),
            _ => Err("several modules have a `main`; say which one with `module`".to_string()),
        }
    });
    done.map_err(not_found).and_then(reply)
}

pub(crate) fn run_tests(ws: &mut Workspace, p: &Params) -> Reply {
    let only = p.get("module").and_then(Value::as_str);
    if let Some(name) = only {
        module(ws, name)?;
    }
    sound(ws)?;
    let names: Vec<String> = ws.modules.keys().filter(|n| only.is_none_or(|o| o == *n)).cloned().collect();
    let one = p.get("decl").and_then(Value::as_str);
    let tests: Vec<Value> = opoka_query::with_program(&ws.inputs(), &ws.build.with_tests(true), |program| {
        let all = names.iter().flat_map(|n| opoka_interp::tests_of(program, n));
        let chosen = all.map(|t| (program.cx.path(t), t)).filter(|t| one.is_none_or(|o| o == t.0));
        chosen
            .map(|(path, t)| {
                let order = number(p, "order");
                let (mut r, ran) = execute(program, t, "", steps(p), order.unwrap_or(0));
                if ran.several && ran.outcome == Outcome::Returned && order.is_none() {
                    let orders = number(p, "orders").unwrap_or(opoka_interp::ORDERS);
                    if let Some((wrong, _)) = opoka_interp::wrong_order(program, t, steps(p), orders) {
                        r = execute(program, t, "", steps(p), wrong).0;
                    }
                }
                r["decl"] = json!(path);
                r
            })
            .collect()
    });
    if let (true, Some(decl)) = (tests.is_empty(), one) {
        return Err(not_found(format!("no test is named `{decl}`; a test is a function with `@test`")));
    }
    let passed = tests.iter().filter(|t| t["outcome"] == "returned").count();
    reply(json!({"passed": passed, "failed": tests.len() - passed, "tests": tests}))
}

/// The type of an expression or of a variable.
pub(crate) fn type_of(ws: &mut Workspace, p: &Params) -> Reply {
    let (name, d) = ws.decl(text(p, "decl")).map_err(not_found)?;
    let at = text(p, "node");
    let (name, span, own) = (name.to_string(), target(ws, p)?.span, d.node.span);
    let line = Lines::new(&ws.modules[&name].text).position(span.start as usize).0;
    let found = opoka_query::with_program(&ws.inputs(), &ws.build.with_tests(true), |program| {
        let cx = &program.cx;
        let of = cx.all().find(|d| cx.modules[cx.def(*d).module].path == name && cx.def(*d).node.span == own && cx.def(*d).kind != DefKind::Impl)?;
        let body = program.body(of)?;
        // What it is used as comes first, and then, below the coercions, what the program writes.
        let mut seen: Vec<String> = Vec::new();
        let mut written = false;
        let mut look = |e: &Expr| {
            if e.span == span && !written && !matches!(*e.kind, ExprKind::Error) {
                seen.push(cx.show(e.ty));
                written = !matches!(*e.kind, ExprKind::Coerce(..));
            }
        };
        walk(&body, &mut look);
        let closures: Vec<_> = cx.closures.borrow().iter().filter(|c| c.owner == of).filter_map(|c| c.body.clone()).collect();
        closures.iter().for_each(|b| walk(b, &mut look));
        if seen.is_empty() {
            let locals = std::iter::once(&body).chain(&closures).flat_map(|b| b.locals.iter());
            seen.extend(locals.filter(|l| l.span == span && !l.name.is_empty()).map(|l| cx.show(l.ty)));
        }
        Some((seen.last()?.clone(), seen.first()?.clone()))
    });
    let Some((written, wanted)) = found else {
        return Err(not_found(format!("`{at}` of `{}` is no expression and no variable with a type, or it has an error", text(p, "decl"))));
    };
    let mut r = json!({"decl": text(p, "decl"), "node": at, "line": line, "type": written});
    if written != wanted {
        r["used_as"] = json!(wanted);
    }
    reply(r)
}
