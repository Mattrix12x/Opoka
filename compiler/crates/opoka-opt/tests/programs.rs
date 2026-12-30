//! Optimised programs do what they did before. All test programs are optimised, verified after each
//! pass, and run in the interpreter of LIR, which also finds what is undefined.

use opoka_lir::run::{run_main, Stop};
use opoka_lir::*;
use opoka_lower::{lower, Job, Start};
use opoka_mir::Layouts;
use opoka_opt::{optimise, Options};
use opoka_query::{with_program, Build, Input};
use std::collections::BTreeMap;

/// Calls `work` with the name of each test program, its LIR, and the names of its tests.
fn each_program(parts: &[&str], work: impl Fn(&str, &str, Module, Vec<String>) + Send + Sync) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/");
    for part in parts {
        let mut files: Vec<_> = std::fs::read_dir(format!("{dir}{part}")).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort();
        for file in files {
            let name = file.file_stem().unwrap().to_str().unwrap();
            if std::env::var("ONLY").is_ok_and(|o| o != name) {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap();
            let checked = opoka_syntax::check::check(name, &text);
            assert!(checked.diagnostics.is_empty(), "{name} has problems");
            with_program(&[Input { path: name, text: &text, tree: &checked.tree }], &Build::host(true), |p| {
                let layouts = Layouts::new(&p.cx);
                let tests = opoka_interp::tests_of(p, name);
                let m = lower(p, &layouts, Job { start: Start::Tests(&tests), files: &BTreeMap::new(), graphs: None, variables: false }).unwrap_or_else(|e| panic!("{name}: {}", e.message));
                work(part, name, m, tests.iter().map(|d| p.cx.path(*d)).collect());
            });
        }
    }
}

fn count(m: &Module) -> usize {
    m.functions.iter().flat_map(|f| &f.blocks).map(|b| b.insts.len()).sum()
}

#[test]
fn optimised_programs_do_the_same() {
    let sums = std::sync::Mutex::new((0, 0usize, 0usize, 0u64, 0u64));
    each_program(&["run", "traps"], |part, name, before, tests| {
        let mut m = before.clone();
        let mut o = Options { verify: true, ..Options::default() };
        o.without.extend(std::env::var("WITHOUT").iter().flat_map(|w| w.split(',')).map(String::from));
        optimise(&mut m, &mut o).unwrap_or_else(|e| panic!("{name}: {e}"));
        if let Some(first) = verify(&m).first() {
            panic!("{name}: {first}\n{}", first.function.map_or(String::new(), |f| m.show(&m.functions[f.index()])));
        }
        for (i, test) in tests.iter().enumerate() {
            let steps = |m: &Module| {
                let left = std::cell::Cell::new(0);
                let r = run_main(m, &[&i.to_string()], 1 << 30);
                (r, left.get())
            };
            let ((old, a), _) = steps(&before);
            let ((new, b), _) = steps(&m);
            assert_eq!(new, old, "{name}: {test}");
            assert_eq!(a.output, b.output, "{name}: {test}");
            // Memory that has moved into the stack frame needs no `free`.
            assert!(b.open <= a.open, "{name}: {test}: {} allocations are left instead of {}", b.open, a.open);
            assert_eq!(old, if part == "run" { Ok(0) } else { Err(Stop::Ended(134)) }, "{name}: {test}");
        }
        let mut s = sums.lock().unwrap();
        s.0 += tests.len();
        s.1 += count(&before);
        s.2 += count(&m);
        if std::env::var("SHOW").is_ok() {
            println!("{m}");
        }
    });
    let s = sums.into_inner().unwrap();
    println!("{} tests; {} instructions became {}", s.0, s.1, s.2);
    assert!(s.0 > 100 || std::env::var("ONLY").is_ok());
}
