//! The LIR of all test programs is valid and can be read back from its text, and LIR that is damaged is
//! found out: every kind of damage is done to many real functions, and each time the verifier has to
//! name the rule that it breaks.

use opoka_lir::dominance::Dominance;
use opoka_lir::*;
use opoka_lower::{lower, Job, Start};
use opoka_mir::Layouts;
use opoka_query::{with_program, Build, Input};
use std::collections::BTreeMap;

/// Calls `work` for the tests of each program in `tests/run`, as LIR.
fn each_program(work: impl Fn(&str, &Module) + Send + Sync) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/run");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    files.sort();
    assert!(files.len() >= 8, "only {} programs were found", files.len());
    for file in files.iter().filter(|f| !f.ends_with("arithmetic.op")) {
        let name = file.file_stem().unwrap().to_str().unwrap();
        let text = std::fs::read_to_string(file).unwrap();
        let checked = opoka_syntax::check::check(name, &text);
        assert!(checked.diagnostics.is_empty(), "{name} has problems");
        let module = with_program(&[Input { path: name, text: &text, tree: &checked.tree }], &Build::host(true), |p| {
            let layouts = Layouts::new(&p.cx);
            let tests = opoka_interp::tests_of(p, name);
            lower(p, &layouts, Job { start: Start::Tests(&tests), files: &BTreeMap::new(), graphs: None, variables: false }).unwrap_or_else(|e| panic!("{name}: {}", e.message))
        });
        work(name, &module);
    }
}

#[test]
fn the_lir_of_all_programs_is_valid_and_reads_back() {
    each_program(|name, m| {
        assert!(m.functions.len() > 10, "only {} functions", m.functions.len());
        if let Some(first) = verify(m).first() {
            panic!("{name}: {first}\n{}", first.function.map_or(String::new(), |f| m.show(&m.functions[f.index()])));
        }
        let text = m.to_string();
        let again = parse(&text).unwrap_or_else(|e| panic!("{name}: {e}: {}", text.lines().nth(e.line - 1).unwrap_or("")));
        for (a, b) in m.functions.iter().zip(&again.functions) {
            assert!(a == b, "{name}: this is read as something else:\n{}\n{}", m.show(a), again.show(b));
        }
        assert!(*m == again, "{name}: the data is read as something else");
        assert!(text == again.to_string(), "{name}: the text is written in another way the second time");
    });
}

/// LIR that is interpreted does what the program says: each test passes, and each trap traps. Nothing in
/// it is undefined.
#[test]
fn programs_run_as_lir() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/");
    let mut count = 0;
    for part in ["run", "traps"] {
        for file in std::fs::read_dir(format!("{dir}{part}")).unwrap().map(|f| f.unwrap().path()) {
            let name = file.file_stem().unwrap().to_str().unwrap().to_string();
            let text = std::fs::read_to_string(&file).unwrap();
            let checked = opoka_syntax::check::check(&name, &text);
            count += with_program(&[Input { path: &name, text: &text, tree: &checked.tree }], &Build::host(true), |p| {
                let layouts = Layouts::new(&p.cx);
                let tests = opoka_interp::tests_of(p, &name);
                let m = lower(p, &layouts, Job { start: Start::Tests(&tests), files: &BTreeMap::new(), graphs: None, variables: false }).unwrap_or_else(|e| panic!("{name}: {}", e.message));
                for (i, d) in tests.iter().enumerate() {
                    let (status, seen) = opoka_lir::run::run_main(&m, &[&i.to_string()], 1 << 30);
                    let expected = if part == "run" { Ok(0) } else { Err(opoka_lir::run::Stop::Ended(134)) };
                    let output: String = seen.output.iter().map(|o| String::from_utf8_lossy(&o.1)).collect();
                    assert_eq!(status, expected, "{name}: {}: {output}", p.cx.path(*d));
                    assert!(part == "run" && seen.open == 0 || output.contains("trap: "), "{name}: {}: {} allocations are left, {output}", p.cx.path(*d), seen.open);
                }
                tests.len()
            });
        }
    }
    println!("{count} tests");
    assert!(count > 100);
}

/// What Opoka's checker has accepted as the effects of a function covers what its code does: the
/// instructions, the functions that it calls, and the types of the pointers that it calls through. One
/// thing is counted elsewhere, where it is provided: what formatted text is written to (TYP-24).
#[test]
fn declared_effects_cover_what_code_does() {
    let count = std::sync::atomic::AtomicUsize::new(0);
    let known = |e: &opoka_types::ty::Effects| {
        use opoka_types::ty::*;
        let has = |bit: u8| e.known & bit != 0;
        opoka_lir::Effects { alloc: has(ALLOC), block: has(BLOCK), io: has(IO), suspend: has(SUSPEND), trap: has(TRAP) }
    };
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/");
    for part in ["run", "native", "traps"] {
        for file in std::fs::read_dir(format!("{dir}{part}")).unwrap().map(|f| f.unwrap().path()) {
            let name = file.file_stem().unwrap().to_str().unwrap();
            let text = std::fs::read_to_string(&file).unwrap();
            let checked = opoka_syntax::check::check(name, &text);
            with_program(&[Input { path: name, text: &text, tree: &checked.tree }], &Build::host(true), |p| {
                let layouts = Layouts::new(&p.cx);
                let tests = opoka_interp::tests_of(p, name);
                let mut said = BTreeMap::new();
                let mut see = |i: &opoka_mir::mir::Instance, m: &opoka_mir::mir::Mir| {
                    use opoka_mir::mir::{Callee, Instance, Term};
                    let Instance::Fn(d, _) = i else { return };
                    // Those that a user chooses are not in the instance.
                    let own = &p.cx.sig(*d).ty.effects;
                    if !own.params.is_empty() || !own.of.is_empty() {
                        return;
                    }
                    said.insert(m.name.clone(), known(own));
                    for b in &m.blocks {
                        if let Term::Call(c) = &b.term
                            && let Callee::Pointer(_, s) | Callee::Callable(_, s) | Callee::Virtual(_, s) = &c.callee
                            && !m.name.starts_with("core.fmt.Formatter.") {
                                assert!(known(own).covers(known(&s.effects)), "{name}: `{}` calls a pointer with {:?}", m.name, known(&s.effects).names());
                            }
                    }
                };
                let mut m = lower(p, &layouts, Job { start: Start::Tests(&tests), files: &BTreeMap::new(), graphs: Some(&mut see), variables: false }).unwrap_or_else(|e| panic!("{name}: {}", e.message));
                // LIR lets a pointer lead to every function of the same machine types. The types above
                // have said more.
                let calls = m.functions.iter_mut().flat_map(|f| &mut f.blocks).flat_map(|b| &mut b.insts);
                calls.filter(|x| matches!(x.op, Op::Call(Callee::Pointer(..), _))).for_each(|x| x.op = Op::Pause);
                // Its assembly has the option `noio`. LIR does not know that, so that no optimiser removes or moves it.
                for f in m.functions.iter_mut().filter(|f| f.shown == "assembly.flags") {
                    let own = f.blocks.iter_mut().flat_map(|b| &mut b.insts);
                    own.for_each(|x| if let Op::Asm(a) = &mut x.op { a.options.pure = true });
                }
                effects::infer(&mut m);
                for f in &m.functions {
                    if let Some(e) = said.get(&f.shown) {
                        assert!(e.covers(f.signature.may), "{name}: `{}` declares {:?} and does {:?}", f.shown, e.names(), f.signature.may.names());
                        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }
    }
    let count = count.into_inner();
    println!("{count} functions");
    assert!(count > 1000, "only {count} functions");
}

type Damage = fn(&Module, &Function, &mut dyn FnMut(Function));

/// The kinds of damage, and the rules that they break.
const DAMAGES: &[(&str, u8, Damage)] = &[
    ("a value that does not exist", 1, |_, f, out| {
        for (b, i) in instructions(f) {
            let mut x = f.clone();
            let mut done = false;
            x.blocks[b].insts[i].op.uses_mut(&mut |v| if !std::mem::replace(&mut done, true) { v.0 += 1 << 20 });
            if done {
                out(x);
            }
        }
    }),
    ("a block that does not exist", 1, |_, f, out| {
        for b in 0..f.blocks.len() {
            for k in 0..f.blocks[b].end.targets().len() {
                let mut x = f.clone();
                x.blocks[b].end.targets_mut()[k].block = Block(f.blocks.len() as u32);
                out(x);
            }
        }
    }),
    ("a slot that does not exist", 1, |_, f, out| {
        for (b, i) in instructions(f) {
            let mut x = f.clone();
            if let Some(Address { base: Base::Slot(s), .. }) = x.blocks[b].insts[i].op.address_mut() {
                s.0 = f.slots.len() as u32;
                out(x);
            }
        }
    }),
    ("a value that is defined twice", 2, |_, f, out| {
        for (b, i) in instructions(f) {
            if let [r, ..] = f.blocks[b].insts[i].results[..]
                && r.0 > 0 {
                    let mut x = f.clone();
                    x.blocks[b].insts[i].results[0] = Value(r.0 - 1);
                    out(x);
                }
        }
    }),
    ("an instruction that comes too early", 2, |_, f, out| {
        for (b, i) in instructions(f) {
            let Some(next) = f.blocks[b].insts.get(i + 1) else { continue };
            let mut needs = false;
            next.op.uses(&mut |v| needs |= f.blocks[b].insts[i].results.contains(&v));
            if needs {
                let mut x = f.clone();
                x.blocks[b].insts.swap(i, i + 1);
                out(x);
            }
        }
    }),
    ("a definition on one of several ways", 2, |_, f, out| {
        let ways = Dominance::new(f);
        for (b, i) in instructions(f) {
            let [r] = f.blocks[b].insts[i].results[..] else { continue };
            let here = Block(b as u32);
            // Another block uses it, and a third one does not lie on every way there.
            let user = (0..f.blocks.len()).find(|u| {
                let mut uses = false;
                f.blocks[*u].insts.iter().for_each(|x| x.op.uses(&mut |v| uses |= v == r));
                f.blocks[*u].end.uses(&mut |v| uses |= v == r);
                *u != b && uses
            });
            let Some(user) = user else { continue };
            let aside = (0..f.blocks.len() as u32).map(Block).find(|a| *a != here && ways.dominates(here, *a) && !ways.dominates(*a, Block(user as u32)));
            if let Some(a) = aside {
                let mut x = f.clone();
                let moved = x.blocks[b].insts.remove(i);
                x.blocks[a.index()].insts.insert(0, moved);
                out(x);
            }
        }
    }),
    ("an operand of another type", 3, |_, f, out| {
        for (b, i) in instructions(f) {
            let mut x = f.clone();
            let n = x.values.len() as u32;
            if let Op::Binary(_, _, y) | Op::Compare(_, _, y) | Op::Overflowing(_, _, y) = &mut x.blocks[b].insts[i].op {
                let other = if f.ty(*y) == Type::I16 { Type::I64 } else { Type::I16 };
                *y = Value(n);
                x.values.push(other);
                x.blocks[b].insts.insert(i, Inst { results: vec![Value(n)], op: Op::Int(other, 1), at: Loc::default() });
                out(x);
            }
        }
    }),
    ("a result of another type", 3, |_, f, out| {
        for (b, i) in instructions(f) {
            let inst = &f.blocks[b].insts[i];
            if let ([r, ..], false) = (&inst.results[..], matches!(inst.op, Op::Call(..))) {
                let mut x = f.clone();
                x.values[r.index()] = if f.ty(*r) == Type::F32 { Type::F64 } else { Type::F32 };
                out(x);
            }
        }
    }),
    ("a block that gets too little", 4, |_, f, out| {
        for b in 0..f.blocks.len() {
            for k in 0..f.blocks[b].end.targets().len() {
                let mut x = f.clone();
                if x.blocks[b].end.targets_mut()[k].args.pop().is_some() {
                    out(x);
                }
            }
        }
    }),
    ("a case that occurs twice", 4, |_, f, out| {
        for b in 0..f.blocks.len() {
            let mut x = f.clone();
            if let End::Switch(_, cases, _) = &mut x.blocks[b].end {
                cases.push(cases[0].clone());
                out(x);
            }
        }
    }),
    ("a way back to the start", 4, |_, f, out| {
        for b in 0..f.blocks.len() {
            let mut x = f.clone();
            if let End::Jump(t) = &mut x.blocks[b].end {
                t.block = Block(0);
                out(x);
            }
        }
    }),
    ("a call with an argument too many", 5, |_, f, out| {
        for (b, i) in instructions(f) {
            let mut x = f.clone();
            if let Op::Call(_, args) = &mut x.blocks[b].insts[i].op
                && let Some(last) = args.last().copied() {
                    args.push(last);
                    out(x);
                }
        }
    }),
    ("a result that is not returned", 5, |_, f, out| {
        for b in 0..f.blocks.len() {
            let mut x = f.clone();
            if let End::Return(values) = &mut x.blocks[b].end
                && values.pop().is_some() {
                    out(x);
                }
        }
    }),
    ("an access behind the end of a slot", 6, |_, f, out| {
        for (b, i) in instructions(f) {
            let mut x = f.clone();
            if let Op::Load(_, a, _) | Op::Store(_, a, _) = &mut x.blocks[b].insts[i].op
                && let Base::Slot(s) = a.base {
                    a.offset = f.slots[s.index()].size as i32;
                    out(x);
                }
        }
    }),
    ("an access with an alignment of three", 6, |_, f, out| {
        for (b, i) in instructions(f) {
            let mut x = f.clone();
            if let Op::Load(_, _, how) | Op::Store(_, _, how) = &mut x.blocks[b].insts[i].op {
                how.align = 3;
                out(x);
            }
        }
    }),
    ("a text that is written to", 6, |m, f, out| {
        let Some(text) = m.data.iter().position(|d| !d.writable && d.bytes.len() >= 16) else { return };
        for (b, i) in instructions(f) {
            let mut x = f.clone();
            if let Op::Store(_, a, _) = &mut x.blocks[b].insts[i].op {
                *a = DataId(text as u32).into();
                out(x);
            }
        }
    }),
    ("an effect that is not said", 10, |_, f, out| {
        let all = [Effects { alloc: true, ..Effects::NONE }, Effects { block: true, ..Effects::NONE }, Effects::IO, Effects { suspend: true, ..Effects::NONE }, Effects::TRAP];
        for e in all.into_iter().filter(|e| f.signature.may.covers(*e)) {
            let mut x = f.clone();
            x.signature.may = f.signature.may.without(e);
            out(x);
        }
    }),
    ("a fact about a pointer that is none", 7, |_, f, out| {
        for k in 0..f.signature.params.len() {
            let mut x = f.clone();
            let p = &mut x.signature.params[k];
            if p.ty.is_ptr() {
                p.facts.range = Some((0, 1));
            } else {
                p.facts.no_alias = true;
            }
            out(x);
        }
    }),
];

fn instructions(f: &Function) -> Vec<(usize, usize)> {
    f.blocks.iter().enumerate().flat_map(|(b, x)| (0..x.insts.len()).map(move |i| (b, i))).collect()
}

#[test]
fn every_kind_of_damage_is_found() {
    let counts = std::sync::Mutex::new(BTreeMap::<&str, u32>::new());
    each_program(|_, m| {
        for (what, rule, damage) in DAMAGES {
            for f in m.functions.iter().filter(|f| f.is_defined() && f.values.len() < 400) {
                damage(m, f, &mut |x| {
                    let found = verify_function(m, &x);
                    assert!(found.iter().any(|f| f.rule == *rule), "{what} was not found, only {found:?}:\n{}", m.show(f));
                    *counts.lock().unwrap().entry(what).or_default() += 1;
                });
            }
        }
    });
    let counts = counts.into_inner().unwrap();
    for (what, _, _) in DAMAGES {
        assert!(counts.get(what).is_some_and(|n| *n >= 20), "{what} was only tried {:?} times", counts.get(what));
    }
    println!("{counts:#?}: {}", counts.values().sum::<u32>());
}
