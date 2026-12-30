//! The graphs of all test programs are right, and a graph that is damaged is found out: every kind of
//! damage is done to many real graphs, and each time the verifier has to name the rule that it breaks.

use opoka_mir::mir::*;
use opoka_mir::paths::{solve, Paths};
use opoka_mir::text::Names;
use opoka_mir::verify::{verify, verify_call, Stage};
use opoka_mir::Layouts;
use opoka_query::{with_program, Build, Input, Program};
use opoka_types::cx::DefKind;
use opoka_types::ty::{Const, TyKind};
use std::collections::{BTreeMap, HashMap};

/// Calls `work` for each program in `tests/run`, with all graphs that its tests need.
fn each_program(work: impl Fn(&Layouts, &Graphs) + Send + Sync) {
    each_program_with(|_, layouts, graphs| work(layouts, graphs));
}
fn each_program_with(work: impl for<'x, 'p, 'a> Fn(&'x Program<'a>, &'x Layouts<'p, 'a>, &'x Graphs) + Send + Sync) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/run");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    files.sort();
    assert!(files.len() >= 8, "only {} programs were found", files.len());
    for file in files.iter().filter(|f| !f.ends_with("arithmetic.op")) {
        let name = file.file_stem().unwrap().to_str().unwrap();
        let text = std::fs::read_to_string(file).unwrap();
        let checked = opoka_syntax::check::check(name, &text);
        assert!(checked.diagnostics.is_empty(), "{name} has problems");
        with_program(&[Input { path: name, text: &text, tree: &checked.tree }], &Build::host(true), |p| {
            let layouts = Layouts::new(&p.cx);
            work(p, &layouts, &graphs(p, &layouts, name));
        });
    }
}

type Graphs = Vec<(Instance, Mir)>;

/// The graphs of a program's tests and of everything that they call.
fn graphs<'a>(p: &Program<'a>, layouts: &Layouts<'_, 'a>, module: &str) -> Graphs {
    let mut open: Vec<Instance> = opoka_interp::tests_of(p, module).into_iter().map(|d| Instance::Fn(d, Vec::new())).collect();
    let mut known: HashMap<Instance, ()> = HashMap::new();
    let mut out = Vec::new();
    while let Some(i) = open.pop() {
        if known.insert(i.clone(), ()).is_some() {
            continue;
        }
        let m = opoka_mir::ready(p, layouts, &i).unwrap_or_else(|e| panic!("{}", e.message));
        for b in &m.blocks {
            match &b.term {
                Term::Call(c) => {
                    if let Callee::Direct(i) = &c.callee {
                        open.push(i.clone());
                    }
                }
                Term::Drop(p, _) if !opoka_mir::is_object(layouts.cx, p.ty(&m)) => open.push(Instance::Drop(p.ty(&m))),
                _ => {}
            }
        }
        out.push((i, m));
    }
    out
}

#[test]
fn the_graphs_of_all_programs_are_right() {
    each_program(|layouts, graphs| {
        assert!(graphs.len() > 5, "only {} graphs", graphs.len());
        let by_name: HashMap<&Instance, &Mir> = graphs.iter().map(|(i, m)| (i, m)).collect();
        for (_, m) in graphs {
            assert_eq!(verify(layouts, m, Stage::Ready), [], "{}\n{}", m.name, m.show(layouts));
            for b in &m.blocks {
                if let Term::Call(c) = &b.term
                    && let Callee::Direct(i) = &c.callee {
                        assert_eq!(verify_call(layouts, m, c, by_name[i]), None, "{} calls {}", m.name, by_name[i].name);
                    }
            }
        }
    });
}

/// The text of a graph says everything about it: what is read back is the same graph. That holds for
/// graphs that are ready to run, and for the generic ones that the ownership checks look at.
#[test]
fn graphs_read_back_from_their_text() {
    let count = std::sync::Mutex::new((0, 0));
    let same = |names: &Names, graphs: &[&Mir]| {
        let text: String = graphs.iter().map(|m| names.write(m)).collect();
        let again = names.read(&text).unwrap_or_else(|e| panic!("{e}: {}", text.lines().nth(e.line - 1).unwrap_or("")));
        assert_eq!(again.len(), graphs.len());
        for (a, b) in graphs.iter().zip(&again) {
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "this is read as another graph:\n{}", names.write(a));
        }
    };
    each_program_with(|p, layouts, graphs| {
        let names = Names::new(layouts);
        same(&names, &graphs.iter().map(|g| &g.1).collect::<Vec<_>>());
        let cx = layouts.cx;
        let functions = cx.all().filter(|d| cx.def(*d).kind == DefKind::Fn).map(|d| Instance::Fn(d, cx.generics(d).identity(&cx.types)));
        let generic: Vec<Mir> = functions.filter_map(|i| opoka_mir::lower(p, layouts, &i, false).ok()).collect();
        same(&names, &generic.iter().collect::<Vec<_>>());
        let mut n = count.lock().unwrap();
        *n = (n.0 + graphs.len(), n.1 + generic.len());
    });
    let (ready, generic) = count.into_inner().unwrap();
    println!("{ready} graphs, and {generic} generic ones");
    assert!(ready > 800 && generic > 2000, "only {ready} and {generic}");
}

/// Texts that are no graphs of this program are refused where they are wrong.
#[test]
fn texts_that_are_no_graphs() {
    each_program_with(|_, layouts, _| {
        let names = Names::new(layouts);
        let module = layouts.cx.modules.iter().find(|m| !m.library).unwrap().path;
        let around = |line: &str| format!("graph \"g\" in {module} params 1 {{\n  let _0: bool\n  let _1: (i64, str)\nb0:\n  {line}\n  return\n}}\n");
        for (line, at, what) in [
            ("_0 = eq _1.0, const i64 = 3", 0, ""),
            ("_0 = eq _1.2, const i64 = 3", 11, "this step is not possible"),
            ("_0 = eq _1.d, const i64 = 3", 11, "this step is not possible"),
            ("_7 = _0", 3, "`_7` begins with no local of this graph"),
            ("_0 = wrong _1.0", 8, "there is no operation `wrong`"),
            ("_0 = const core.nothing.At = 3", 14, "this program has no `core.nothing.At`"),
            ("_0 = const i64 = \"text\" 5", 27, "there is no statement"),
            ("jump b1", 3, "there is no statement `jump`"),
            ("_0 = _1.0 !999999:1", 14, "the module has no such line"),
        ] {
            let text = around(line);
            match names.read(&text) {
                Ok(_) => assert_eq!(what, "", "{text}"),
                Err(e) if what == "there is no statement" => assert_eq!(e.line, 5, "{e}"),
                Err(e) => assert_eq!((e.line, e.column, e.message.as_str()), (5, at, what), "{text}"),
            }
        }
    });
}

/// One damaged graph: the rule that it breaks.
type Damage = fn(&Layouts, &Mir, &mut dyn FnMut(Mir));

/// The kinds of damage. Each calls the given function with every graph that it can make of one.
const DAMAGES: &[(&str, &str, Damage)] = &[
    ("a local that does not exist", "MIR-1", |_, m, out| {
        for (b, i) in statements(m) {
            let mut x = m.clone();
            let many = m.locals.len() as Local;
            if let StmtKind::Assign(p, _) = &mut x.blocks[b].stmts[i].kind {
                p.local = many;
                out(x);
            }
        }
    }),
    ("a block that does not exist", "MIR-1", |_, m, out| {
        for b in 0..m.blocks.len() {
            for k in 0..m.blocks[b].term.successors().len() {
                let mut x = m.clone();
                *x.blocks[b].term.successors_mut()[k] = m.blocks.len() as Bb;
                out(x);
            }
        }
    }),
    ("a field that does not exist", "MIR-2", |_, m, out| {
        for (b, i) in statements(m) {
            let mut x = m.clone();
            if let StmtKind::Assign(p, _) = &mut x.blocks[b].stmts[i].kind
                && let Some(Proj::Field(k)) = p.steps.iter_mut().map(|s| &mut s.0).find(|s| matches!(s, Proj::Field(_))) {
                    *k += 100;
                    out(x);
                }
        }
    }),
    ("a step that says another type", "MIR-2", |l, m, out| {
        for (b, i) in statements(m) {
            let mut x = m.clone();
            if let StmtKind::Assign(p, _) = &mut x.blocks[b].stmts[i].kind
                && let Some(s) = p.steps.last_mut() {
                    s.1 = if s.1 == l.cx.types.bool() { l.cx.types.usize() } else { l.cx.types.bool() };
                    out(x);
                }
        }
    }),
    ("a result in a local of another type", "MIR-3", |l, m, out| {
        for (b, i) in statements(m) {
            let StmtKind::Assign(p, _) = &m.blocks[b].stmts[i].kind else { continue };
            if !p.steps.is_empty() {
                continue;
            }
            // A local that no value of this type fits, not even after a conversion.
            let mut x = m.clone();
            let ty = m.locals[p.local as usize].ty;
            let other = if ty == l.cx.types.unit() { l.cx.types.bool() } else { l.cx.types.unit() };
            x.locals.push(LocalDecl { ty: other, name: None, pos: Pos::default(), lasts: false });
            let new = x.locals.len() as Local - 1;
            if let StmtKind::Assign(p, r) = &mut x.blocks[b].stmts[i].kind {
                // `()` is a tuple without parts, which fits a constructor without parts.
                if matches!(r, Rvalue::New(_, parts) if parts.is_empty()) {
                    continue;
                }
                p.local = new;
            }
            out(x);
        }
    }),
    ("a case that occurs twice", "MIR-4", |_, m, out| {
        for b in 0..m.blocks.len() {
            let mut x = m.clone();
            if let Term::Switch(_, cases, other) = &mut x.blocks[b].term {
                cases.push((cases[0].0, *other));
                out(x);
            }
        }
    }),
    ("a value that is never made", "MIR-5", |l, m, out| {
        // The only assignment to a local is left out, and the same block reads the local later.
        let mut makers: BTreeMap<Local, u32> = BTreeMap::new();
        for (b, i) in statements(m) {
            if let StmtKind::Assign(p, _) | StmtKind::Overflowing { value: p, .. } = &m.blocks[b].stmts[i].kind {
                *makers.entry(p.local).or_default() += 1;
            }
        }
        for b in &m.blocks {
            if let Term::Call(c) = &b.term {
                *makers.entry(c.dest.local).or_default() += 1;
                c.fail.iter().for_each(|f| *makers.entry(f.0.local).or_default() += 1);
            }
        }
        for (b, i) in statements(m) {
            let StmtKind::Assign(p, _) = &m.blocks[b].stmts[i].kind else { continue };
            // One without bytes is there anyway, and so is what a pointer leads to if that has none.
            let bytes = |t| l.of(t).is_ok_and(|x| x.size > 0);
            let read = m.blocks[b].stmts[i + 1..].iter().any(|s| match &s.kind {
                StmtKind::Assign(_, r) => Mir::reads(r).iter().any(|o| matches!(o, Operand::Copy(q) | Operand::Move(q) if q.local == p.local && bytes(q.ty(m)))),
                _ => false,
            });
            if p.steps.is_empty() && makers[&p.local] == 1 && read && p.local as usize > m.params && bytes(m.locals[p.local as usize].ty) {
                let mut x = m.clone();
                x.blocks[b].stmts[i].kind = StmtKind::SpinHint;
                out(x);
            }
        }
    }),
    ("a value that is destroyed twice", "MIR-6", |_, m, out| {
        for b in 0..m.blocks.len() {
            let mut x = m.clone();
            let Term::Drop(p, next) = &m.blocks[b].term else { continue };
            if p.steps.iter().any(|s| matches!(s.0, Proj::Deref | Proj::Index(_))) {
                continue;
            }
            let pos = m.blocks[b].pos;
            x.blocks.push(Block::new(Term::Drop(p.clone(), *next), pos));
            x.blocks[b].term = Term::Drop(p.clone(), m.blocks.len() as Bb);
            out(x);
        }
    }),
    ("a value that is not destroyed", "MIR-6", |l, m, out| {
        for b in 0..m.blocks.len() {
            let Term::Drop(p, next) = &m.blocks[b].term else { continue };
            // The local ends in the next block, and surely holds something before.
            let ends = m.blocks[*next as usize].stmts.iter().any(|s| matches!(s.kind, StmtKind::End(e) if e == p.local));
            if p.steps.is_empty() && ends && l.needs_drop(p.ty(m)) && single_entry(m, *next) && is_full(l, m, b, p) {
                let mut x = m.clone();
                x.blocks[b].term = Term::Goto(*next);
                out(x);
            }
        }
    }),
    ("a value that an array of nothing takes", "MIR-6", |l, m, out| {
        for b in 0..m.blocks.len() {
            let Term::Drop(p, next) = &m.blocks[b].term else { continue };
            let ty = p.ty(m);
            if p.steps.is_empty() && l.needs_drop(ty) {
                let mut x = m.clone();
                let none = l.cx.types.mk(TyKind::Array(ty, Const::Value(0)));
                x.locals.push(LocalDecl { ty: none, name: None, pos: Pos::default(), lasts: false });
                let to = Place::of(x.locals.len() as Local - 1);
                let pos = m.blocks[b].pos;
                x.blocks[b].stmts.push(Stmt { kind: StmtKind::Assign(to, Rvalue::Repeat(Operand::Move(p.clone()), 0)), pos });
                x.blocks[b].term = Term::Goto(*next);
                out(x);
            }
        }
    }),
    ("something that is only for the checks", "MIR-7", |_, m, out| {
        for b in 0..m.blocks.len() {
            let mut x = m.clone();
            let pos = m.blocks[b].pos;
            x.blocks[b].stmts.push(Stmt { kind: StmtKind::Open(Place::of(0), 0), pos });
            out(x);
        }
    }),
];

/// Whether a whole local holds a value on every way to the end of a block, with all its parts.
fn is_full(l: &Layouts, m: &Mir, b: usize, p: &Place) -> bool {
    let mut paths = Paths::new(l, true);
    paths.add(m, p);
    for (b, i) in statements(m) {
        if let StmtKind::Assign(_, r) = &m.blocks[b].stmts[i].kind {
            Mir::reads(r).into_iter().for_each(|o| if let Operand::Move(q) = o { paths.add(m, q) });
        }
    }
    for b in &m.blocks {
        if let Term::Call(c) = &b.term {
            c.args.iter().for_each(|o| if let Operand::Move(q) = o { paths.add(m, q) });
        }
    }
    let Some(mut state) = solve(m, &paths).swap_remove(b) else { return false };
    m.blocks[b].stmts.iter().for_each(|s| paths.of_stmt(m, &s.kind, &mut |i, full| state.set(&paths, i, full)));
    let i = paths.find(p).unwrap();
    paths.below(i).iter().all(|k| state.full[*k] && !state.empty[*k])
}

fn statements(m: &Mir) -> Vec<(usize, usize)> {
    m.blocks.iter().enumerate().flat_map(|(b, x)| (0..x.stmts.len()).map(move |i| (b, i))).collect()
}
fn single_entry(m: &Mir, to: Bb) -> bool {
    m.blocks.iter().flat_map(|b| b.term.successors()).filter(|b| *b == to).count() == 1
}

#[test]
fn every_kind_of_damage_is_found() {
    let counts = std::sync::Mutex::new(BTreeMap::<&str, u32>::new());
    each_program(|layouts, graphs| {
        for (what, rule, damage) in DAMAGES {
            for (_, m) in graphs {
                let reached = reachable(m);
                damage(layouts, m, &mut |x| {
                    let found = verify(layouts, &x, Stage::Ready);
                    // Nothing is known about values in blocks that nothing leads to.
                    if matches!(*rule, "MIR-5" | "MIR-6" | "MIR-7") && reached.iter().any(|r| !r) {
                        return;
                    }
                    assert!(found.iter().any(|f| f.rule == *rule), "{what} was not found in `{}`, only {found:?}:\n{}", m.name, x.show(layouts));
                    *counts.lock().unwrap().entry(what).or_default() += 1;
                });
            }
        }
    });
    let counts = counts.into_inner().unwrap();
    for (what, _, _) in DAMAGES {
        assert!(counts.get(what).is_some_and(|n| *n >= 20), "{what} was only tried {:?} times", counts.get(what));
    }
    println!("{counts:#?}");
}

fn reachable(m: &Mir) -> Vec<bool> {
    let mut seen = vec![false; m.blocks.len()];
    let mut open = vec![0];
    while let Some(b) = open.pop() {
        if !std::mem::replace(&mut seen[b as usize], true) {
            open.extend(m.blocks[b as usize].term.successors());
        }
    }
    seen
}
