//! What is kept of an earlier build is what a new one would make. Programs are changed at random in all ways that the optimiser can
//! notice, and after each change they are optimised twice: with what has been kept so far, and from nothing.

use opoka_lir::*;
use opoka_lower::{lower, Job, Start};
use opoka_mir::Layouts;
use opoka_opt::{kept::Kept, optimise, Options};
use opoka_query::{with_program, Build, Input};
use std::collections::BTreeMap;

struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let x = (self.0 ^ self.0 >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let x = (x ^ x >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((x ^ x >> 31) % n.max(1) as u64) as usize
    }
}

const WAYS: &[&str] = &["number", "call", "attribute", "table", "data", "writable", "lines", "order", "twin", "effects", "facts", "linkage", "address", "place", "nothing"];

/// Changes one thing. The answer is whether there was something of that kind.
fn change(m: &mut Module, way: &str, d: &mut Dice) -> bool {
    let defined: Vec<usize> = (0..m.functions.len()).filter(|i| m.functions[*i].is_defined()).collect();
    let i = defined[d.below(defined.len())];
    let at = d.below(1 << 30);
    // For some use of a function another one that takes and gives the same.
    let other = |m: &Module, of: &dyn Fn(&Op) -> Option<Func>| -> Option<(Func, Func)> {
        let mut used: Vec<Func> = m.functions.iter().flat_map(|f| &f.blocks).flat_map(|b| &b.insts).filter_map(|x| of(&x.op)).collect();
        used.extend(m.data.iter().flat_map(|d| &d.addresses).filter_map(|a| if let (Symbol::Func(g), "table") = (a.1, way) { Some(g) } else { None }));
        let all: Vec<(Func, Func)> = used.iter().flat_map(|g| defined.iter().map(|k| (*g, Func(*k as u32)))).filter(|(g, k)| g != k && m.functions[g.index()].signature == m.functions[k.index()].signature).collect();
        all.get(at % all.len().max(1)).copied()
    };
    let all = |m: &mut Module, change: &dyn Fn(&mut Op) -> bool| {
        let mut ops: Vec<&mut Op> = m.functions.iter_mut().flat_map(|f| &mut f.blocks).flat_map(|b| &mut b.insts).map(|x| &mut x.op).collect();
        let (n, start) = (ops.len(), at % ops.len());
        (0..n).any(|k| change(ops[(start + k) % n]))
    };
    match way {
        "number" => return all(m, &|op| if let Op::Int(_, n) = op { *n ^= 1; true } else { false }),
        // Another function that takes and gives the same is called, which makes circles as well.
        "call" => {
            let Some((old, new)) = other(m, &|op| if let Op::Call(Callee::Known(g), _) = op { Some(*g) } else { None }) else { return false };
            return all(m, &|op| match op { Op::Call(Callee::Known(g), _) if *g == old => { *g = new; true } _ => false });
        }
        "address" => {
            let Some((old, new)) = other(m, &|op| if let Op::Func(g) = op { Some(*g) } else { None }) else { return false };
            return all(m, &|op| match op { Op::Func(g) if *g == old => { *g = new; true } _ => false });
        }
        "attribute" => {
            let a = &mut m.functions[i].attributes;
            match d.below(4) {
                0 => a.cold ^= true,
                1 => a.inline = Some(true),
                2 => a.inline = Some(false),
                _ => a.inline = None,
            }
        }
        "table" => {
            let Some((old, new)) = other(m, &|_| None) else { return false };
            *m.data.iter_mut().flat_map(|d| &mut d.addresses).find_map(|a| if let Symbol::Func(g) = &mut a.1 { (*g == old).then_some(g) } else { None }).unwrap() = new;
        }
        "data" | "writable" => {
            let n = m.data.len();
            let start = d.below(n);
            let Some(k) = (0..n).map(|k| (start + k) % n).find(|k| !m.data[*k].bytes.is_empty()) else { return false };
            let data = &mut m.data[k];
            if way == "writable" {
                data.writable ^= true;
            } else {
                let at = d.below(data.bytes.len());
                if data.addresses.iter().any(|a| (a.0 as usize..a.0 as usize + 8).contains(&at)) {
                    return false;
                }
                data.bytes[at] ^= 1;
            }
        }
        // Lines are put in or taken out above a function.
        "lines" => {
            let Some((file, line)) = m.functions[i].place else { return false };
            let by = 1 + d.below(3) as u32;
            let more = |f: u32, l: &mut u32| if f == file && *l >= line { *l += by };
            for f in &mut m.functions {
                if let Some((f, l)) = &mut f.place {
                    more(*f, l);
                }
                for b in &mut f.blocks {
                    b.insts.iter_mut().map(|x| &mut x.at).chain([&mut b.at]).for_each(|a| more(a.file, &mut a.line));
                }
            }
        }
        // Its code is that of another place now.
        "place" => {
            let places: Vec<(u32, u32)> = m.functions.iter().filter_map(|f| f.place).collect();
            let new = places[d.below(places.len())];
            let f = &mut m.functions[i];
            let Some(old) = f.place.replace(new) else { return false };
            for a in f.blocks.iter_mut().flat_map(|b| b.insts.iter_mut().map(|x| &mut x.at).chain([&mut b.at])) {
                if (a.file, a.line) >= old && a.file == old.0 {
                    (a.file, a.line) = (new.0, a.line - old.1 + new.1);
                }
            }
        }
        "order" | "twin" => {
            let text = m.to_string();
            let mut parts: Vec<String> = Vec::new();
            for l in text.split_inclusive('\n') {
                if l.starts_with("fn ") || l.starts_with("data ") || parts.is_empty() {
                    parts.push(String::new());
                }
                parts.last_mut().unwrap().push_str(l);
            }
            let first = 1 + parts[1..].iter().position(|p| p.starts_with("fn ")).unwrap();
            if way == "order" {
                // Data stays before functions, each among its own.
                let (a, b) = if d.below(2) == 0 && first > 2 { (1, first) } else { (first, parts.len()) };
                let (x, y) = (a + d.below(b - a), a + d.below(b - a));
                parts.swap(x, y);
            } else {
                let at = first + d.below(parts.len() - first);
                let twin = parts[at].clone();
                let name = twin.split_whitespace().find(|w| w.starts_with('@')).unwrap().to_string();
                if !twin.contains('{') || twin.starts_with("fn export") {
                    return false;
                }
                let new = format!("{name}.twin{}", d.below(1 << 30));
                parts.insert(first, twin.replacen(&name, &new, 1));
                let last = parts.len();
                // It is called now and then, or it would go away.
                for p in &mut parts[first + 1..last] {
                    if d.below(2) == 0 {
                        *p = p.replacen(&format!("call {name} "), &format!("call {new} "), 1).replacen(&format!("call {name}("), &format!("call {new}("), 1);
                    }
                }
            }
            let Ok(new) = parse(&parts.concat()) else { return false };
            *m = Module { types: m.types.clone(), ..new };
        }
        "effects" => m.functions[i].signature.may.io ^= true,
        "facts" => {
            let s = &mut m.functions[i].signature;
            let n = s.params.len() + s.results.len();
            let k = d.below(n);
            let Some(p) = s.params.iter_mut().chain(&mut s.results).nth(k) else { return false };
            p.facts = Facts::default();
        }
        "linkage" => {
            let f = &mut m.functions[i];
            f.linkage = match f.linkage {
                Linkage::Local if !f.name.contains('$') => Linkage::Export,
                _ => return false,
            };
        }
        _ => {}
    }
    true
}

/// Optimises a program with what has been kept and without, and gives how many functions were kept and how many there are.
fn same(m: &Module, bytes: &mut Vec<u8>, when: &str) -> (usize, usize) {
    if std::env::var("SHOW").is_ok() { eprintln!("{when}"); std::fs::write("/tmp/last.lir", m.to_string()).unwrap(); }
    let (mut fresh, mut with) = (m.clone(), m.clone());
    optimise(&mut fresh, &mut Options { verify: false, ..Options::default() }).unwrap();
    let mut o = Options { verify: false, kept: Some(Kept::read(bytes)), ..Options::default() };
    optimise(&mut with, &mut o).unwrap();
    assert!(with == fresh, "{when} the program is another one with what was kept\n{}", {
        let differ = with.functions.iter().zip(&fresh.functions).find(|(a, b)| a != b);
        differ.map_or(format!("{with}\n{fresh}"), |(a, b)| format!("{}\n{}", with.show(a), fresh.show(b)))
    });
    let kept = o.kept.unwrap();
    *bytes = kept.write();
    kept.used()
}

fn number(name: &str, usual: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(usual)
}

/// Small programs in which functions call each other in circles, where it matters which one is optimised first.
#[test]
fn what_is_kept_goes_with_the_order_in_circles() {
    let (mut used, mut all) = (0, 0);
    for seed in 0..number("CIRCLES", 400) {
        let mut d = Dice(seed as u64);
        let n = 3 + d.below(6);
        let mut text = String::from("lir 1\ntarget \"x86_64-linux\"\nfile \"a.op\"\nfile \"b.op\"\n\ndata @table align 8 = zero 16 with 8: @f1\ndata @cell write align 4 = zero 4\n\n");
        for f in 0..n {
            let (file, line) = (d.below(2), 10 * f + 1);
            text += &format!("fn {}@f{f} \"f{f}\" in {file}:{line} (v0: i32) -> i32{} {{\nb0:\n", if f == 0 { "export " } else { "" }, ["", " inline", " noinline", ""][d.below(4)]);
            let mut last = 0;
            for v in 0..1 + d.below(4) {
                let (a, b, c) = (3 * v + 1, 3 * v + 2, 3 * v + 3);
                text += &format!("  v{a} = call @f{}(v{last}) !{file}:{}:3\n  v{b} = int i32 {} !{file}:{}:3\n  v{c} = add i32 v{a}, v{b} !{file}:{}:4\n", d.below(n), line + v, d.below(4), line + v, line + v);
                last = c;
            }
            text += &format!("  return v{last}\n}}\n\n");
        }
        let mut now = parse(&text).unwrap_or_else(|e| panic!("{e:?}\n{text}"));
        let mut bytes = Vec::new();
        for round in 0..12 {
            let way = if round == 0 { "nothing" } else { WAYS[d.below(WAYS.len())] };
            let mut next = now.clone();
            if change(&mut next, way, &mut d) && verify(&next).is_empty() {
                let s = same(&next, &mut bytes, &format!("seed {seed}, round {round}: after a change of kind `{way}`"));
                (used, all) = (used + s.0, all + s.1);
                now = next;
            }
        }
    }
    println!("{used} of {all} functions were kept");
    assert!(used * 4 > all);
}

#[test]
fn what_is_kept_is_what_would_be_made() {
    let (rounds, seed) = (number("ROUNDS", 20), number("SEED", 1));
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/run");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    files.sort();
    let sums = std::sync::Mutex::new((0, 0, BTreeMap::<&str, (usize, usize, usize)>::new()));
    opoka_target::together(files, |k, file| {
        let name = file.file_stem().unwrap().to_str().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let checked = opoka_syntax::check::check(name, &text);
        let first = with_program(&[Input { path: name, text: &text, tree: &checked.tree }], &Build::host(true), |p| {
            let tests = opoka_interp::tests_of(p, name);
            lower(p, &Layouts::new(&p.cx), Job { start: Start::Tests(&tests), files: &BTreeMap::new(), graphs: None, variables: false }).unwrap_or_else(|e| panic!("{name}: {}", e.message))
        });
        // The key of a function is made of its text, so the text has to say everything.
        assert!(parse(&first.to_string()).unwrap() == first, "{name} is not what its text says");
        let mut d = Dice((seed * 1000 + k) as u64);
        let (mut now, mut bytes) = (first.clone(), Vec::new());
        for round in 0..rounds {
            let way = if round == 0 { "nothing" } else { WAYS[d.below(WAYS.len())] };
            let mut next = now.clone();
            if !change(&mut next, way, &mut d) || !verify(&next).is_empty() {
                continue;
            }
            let (used, all) = same(&next, &mut bytes, &format!("{name}, seed {seed}, round {round}: after a change of kind `{way}`"));
            let mut s = sums.lock().unwrap();
            if round > 0 {
                s.0 += used;
                s.1 += all;
                let w = s.2.entry(way).or_default();
                *w = (w.0 + 1, w.1 + used, w.2 + all);
            }
            assert!(way != "nothing" || round == 0 || used == all, "{name}: {used} of {all} are used again although nothing has changed");
            now = next;
        }
    });
    let s = sums.into_inner().unwrap();
    println!("{} of {} functions were kept; changes, kept, all: {:?}", s.0, s.1, s.2);
    assert_eq!(s.2.len(), WAYS.len(), "some kind of change never happened: {:?}", s.2);
    assert!(s.0 * 2 > s.1, "only {} of {} functions were kept", s.0, s.1);
}

#[test]
fn damaged_results_are_not_used() {
    let text = "lir 1\ntarget \"x86_64-linux\"\n\nfn export @f (v0: i32) -> i32 {\nb0:\n  v1 = int i32 3\n  v2 = add i32 v0, v1\n  return v2\n}\n";
    let m = parse(text).unwrap();
    let build = |bytes: &[u8]| {
        let (mut m, mut o) = (m.clone(), Options { kept: Some(Kept::read(bytes)), ..Options::default() });
        optimise(&mut m, &mut o).unwrap();
        let kept = o.kept.unwrap();
        (m, kept.used(), kept.write())
    };
    let (first, used, good) = build(&[]);
    assert_eq!(used, (0, 1));
    assert_eq!(build(&good), (first.clone(), (1, 1), good.clone()));
    for cut in 0..good.len() {
        assert_eq!(build(&good[..cut]), (first.clone(), (0, 1), good.clone()), "with {cut} bytes");
    }
}
