//! What the fuzz targets share: a mutator that changes programs as trees, and what has to be so for every program.

use opoka_interp::{Host, Limits, Outcome, Stop};
use opoka_lir::run::{run_main, Stop as LirStop};
use opoka_lower::{lower, Job, Start};
use opoka_mir::Layouts;
use opoka_query::{with_program, Build, Input};
use opoka_syntax::check::check_for;
use opoka_tree::{FieldType, Kind, Node, Value};
use std::collections::BTreeMap;

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        let mut x = self.0 | 1;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 16
    }
    pub fn below(&mut self, n: usize) -> usize {
        self.next() as usize % n.max(1)
    }
}

// ---- programs as trees ----

const NUMBERS: &[&str] = &["0", "1", "2", "3", "7", "8", "31", "32", "63", "64", "100", "127", "128", "255", "256", "65535", "2147483647", "2147483648", "4294967295", "9223372036854775807", "18446744073709551615"];

/// Every node below one, with the kinds that may stand where it is and whether it is an element of a list.
fn count(n: &Node) -> usize {
    1 + n.children().map(count).sum::<usize>()
}

/// Calls `f` for the node with a number, in the order of `count`.
fn at<R>(n: &mut Node, k: &mut usize, f: &mut dyn FnMut(&mut Node) -> R) -> Option<R> {
    if *k == 0 {
        return Some(f(n));
    }
    *k -= 1;
    for v in &mut n.fields {
        match v {
            Value::Node(x) => if let Some(r) = at(x, k, f) { return Some(r) },
            Value::List(l) => for x in l { if let Some(r) = at(x, k, f) { return Some(r) } },
            _ => {}
        }
    }
    None
}

fn all<'n>(n: &'n Node, out: &mut Vec<&'n Node>) {
    out.push(n);
    n.children().for_each(|c| all(c, out));
}

/// Changes one thing in a tree that keeps it a tree of the language. `other` gives parts, too.
fn change(tree: &mut Node, other: &Node, r: &mut Random) {
    let before = tree.clone();
    let (mut own, mut given) = (Vec::new(), Vec::new());
    all(&before, &mut own);
    all(other, &mut given);
    let names: Vec<String> = own.iter().flat_map(|n| n.fields.iter().zip(n.kind.info().fields)).filter_map(|(v, i)| match (v, i.ty) {
        (Value::Text(t), FieldType::Ident) => Some(t.clone()),
        _ => None,
    }).collect();
    // A part to put somewhere, mostly from the same program, whose names it knows.
    let part = |r: &mut Random, kinds: &[Kind]| -> Option<Node> {
        let from = if r.below(4) == 0 { &given } else { &own };
        let fit: Vec<&&Node> = from.iter().filter(|n| kinds.contains(&n.kind)).collect();
        (!fit.is_empty()).then(|| (*fit[r.below(fit.len())]).clone())
    };
    let total = own.len();
    for _ in 0..20 {
        let mut k = r.below(total);
        let done = at(tree, &mut k, &mut |n: &mut Node| {
            let fields = n.kind.info().fields;
            if fields.is_empty() {
                return false;
            }
            let i = r.below(fields.len());
            let info = &fields[i];
            match (&mut n.fields[i], info.ty) {
                (Value::Node(x), FieldType::Node(kinds)) => match part(r, kinds) {
                    _ if info.optional && r.below(5) == 0 => n.fields[i] = Value::Absent,
                    Some(p) => **x = p,
                    None => return false,
                },
                (v @ Value::Absent, FieldType::Node(kinds)) if !info.list => match part(r, kinds) {
                    Some(p) => *v = Value::Node(Box::new(p)),
                    None => return false,
                },
                (Value::List(l), FieldType::Node(kinds)) => match r.below(6) {
                    0 if !l.is_empty() => drop(l.remove(r.below(l.len()))),
                    1 if l.len() > 1 => {
                        let (a, b) = (r.below(l.len()), r.below(l.len()));
                        l.swap(a, b);
                    }
                    2 if !l.is_empty() => {
                        let x = l[r.below(l.len())].clone();
                        l.insert(r.below(l.len() + 1), x);
                    }
                    3 if !l.is_empty() => match part(r, kinds) {
                        Some(p) => {
                            let k = r.below(l.len());
                            l[k] = p;
                        }
                        None => return false,
                    },
                    _ => match part(r, kinds) {
                        Some(p) => l.insert(r.below(l.len() + 1), p),
                        None => return false,
                    },
                },
                (Value::Text(t), FieldType::Ident) if !names.is_empty() => *t = names[r.below(names.len())].clone(),
                (Value::Text(t), FieldType::Lexeme) if n.kind == Kind::LitInt => *t = NUMBERS[r.below(NUMBERS.len())].into(),
                (Value::Flag(b), _) => *b = !*b,
                (Value::Word(w), FieldType::Word(words)) => *w = r.below(words.len()) as u8,
                (v @ Value::Absent, FieldType::Word(words)) => *v = Value::Word(r.below(words.len()) as u8),
                _ => return false,
            }
            true
        });
        if done == Some(true) {
            return;
        }
    }
}

/// Changes a program in a few places. A text that is no program comes back as it is.
pub fn mutate(text: &str, other: &str, seed: u64) -> Option<String> {
    let mut r = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5555);
    let mut tree = opoka_syntax::module(text).ok()?;
    let other = opoka_syntax::module(other).unwrap_or_else(|_| tree.clone());
    for _ in 0..1 + r.below(4) {
        change(&mut tree, &other, &mut r);
    }
    if tree.validate().is_err() || count(&tree) > 20_000 {
        return None;
    }
    Some(opoka_syntax::print::print(&tree))
}

/// Programs with one thing less, the larger parts first.
pub fn smaller(text: &str) -> Vec<String> {
    let Ok(tree) = opoka_syntax::module(text) else {
        let lines: Vec<&str> = text.lines().collect();
        return (0..lines.len()).map(|i| lines.iter().enumerate().filter(|x| x.0 != i).map(|x| format!("{}\n", x.1)).collect()).collect();
    };
    let mut out = Vec::new();
    for k in 0..count(&tree) {
        // Without an element of a list, without an optional part, or with something inside in place of all of it.
        let mut step = 0;
        loop {
            let mut t = tree.clone();
            let mut left = step;
            let mut some = |n: &mut Node| {
                for (v, info) in n.fields.iter_mut().zip(n.kind.info().fields) {
                    let ways = match v {
                        Value::List(l) => l.len(),
                        Value::Node(_) if info.optional => 1,
                        Value::Node(_) => 0,
                        _ => continue,
                    };
                    if left < ways {
                        match v {
                            Value::List(l) => drop(l.remove(left)),
                            v => *v = Value::Absent,
                        }
                        return true;
                    }
                    left -= ways;
                    if let (Value::Node(x), FieldType::Node(kinds)) = (v, info.ty) {
                        let inner: Vec<Node> = x.children().filter(|c| kinds.contains(&c.kind)).cloned().collect();
                        if let Some(c) = inner.get(left) {
                            **x = c.clone();
                            return true;
                        }
                        left -= inner.len();
                    }
                }
                false
            };
            if at(&mut t, &mut k.clone(), &mut some) != Some(true) {
                break;
            }
            step += 1;
            if t.validate().is_ok() {
                out.push(opoka_syntax::print::print(&t));
            }
        }
    }
    out.sort_by_key(String::len);
    out.dedup();
    out
}

/// Small programs out of a large one: each test with what it needs.
pub fn parts(text: &str) -> Vec<String> {
    use opoka_syntax::names::uses;
    use opoka_tree::field as f;
    let Ok(file) = opoka_syntax::module(text) else { return Vec::new() };
    let items = file.list(f::FILE_ITEMS);
    let name = |n: &Node| match n.kind {
        Kind::Use => n.text(f::USE_ALIAS).or(n.texts(f::USE_PATH).last().map(String::as_str)).unwrap_or("").to_string(),
        k => k.info().fields.iter().position(|x| x.name == "name").and_then(|i| n.text(i)).unwrap_or("").to_string(),
    };
    let target = |n: &Node| Some(n).filter(|n| n.kind == Kind::Impl).and_then(|n| n.node(f::IMPL_TARGET)).map(opoka_syntax::print::print_flat).unwrap_or_default();
    let is_test = |n: &Node| n.kind == Kind::Fn && n.list(f::FN_ATTRS).iter().any(|a| a.text(f::ATTR_NAME) == Some("test"));
    let mut out = Vec::new();
    for (i, _) in items.iter().enumerate().filter(|x| is_test(x.1)) {
        let mut keep = vec![false; items.len()];
        let mut open = vec![i];
        while let Some(i) = open.pop() {
            if std::mem::replace(&mut keep[i], true) {
                continue;
            }
            let u = uses(&items[i], None);
            let words: Vec<&str> = u.names.iter().map(|n| n.path[0].as_str()).collect();
            for (j, n) in items.iter().enumerate().filter(|(j, _)| !keep[*j]) {
                let own = target(n);
                // An implementation belongs to its type, and a trait may be needed by its methods alone.
                let of_type = !own.is_empty() && own.split(|c: char| !c.is_alphanumeric()).any(|w| w == name(&items[i]) && !w.is_empty());
                let by_method = n.kind == Kind::Use && name(n).starts_with(char::is_uppercase);
                if words.contains(&name(n).as_str()) || of_type || by_method {
                    open.push(j);
                }
            }
        }
        let mut part = file.clone();
        let mut k = keep.iter();
        if let Value::List(l) = &mut part.fields[f::FILE_ITEMS] {
            l.retain(|_| *k.next().unwrap());
        }
        out.push(opoka_syntax::print::print(&part));
    }
    out
}

// ---- what has to be so ----

/// The outside of a program: it hears everything and knows nothing.
#[derive(Default)]
struct Quiet;

impl Host for Quiet {
    fn write(&mut self, _: i32, bytes: &[u8]) -> i64 {
        bytes.len() as i64
    }
    fn read(&mut self, _: i32, _: usize) -> Option<Vec<u8>> {
        Some(Vec::new())
    }
}

const STEPS: u64 = 200_000;

/// Whether the rules of the language promise that nothing undefined happens in a program.
fn promises(tree: &Node) -> bool {
    let mut nodes = Vec::new();
    all(tree, &mut nodes);
    !nodes.iter().any(|n| matches!(n.kind, Kind::UnsafeBlock | Kind::ExternBlock | Kind::Asm) || n.fields.iter().zip(n.kind.info().fields).any(|(v, i)| i.name.contains("unsafe") && !matches!(v, Value::Absent | Value::Flag(false))))
}

#[derive(Debug, PartialEq, Clone)]
enum End {
    Fine,
    Failed,
    Trap,
    Other(i32),
}

/// Looks at a program in every way that there is. Panics if two ways do not agree, or if something is wrong with the
/// compiler. Returns whether the program was accepted.
pub fn look(text: &str) -> bool {
    let build = Build::host(true);
    let checked = check_for("m", text, &build);
    if checked.diagnostics.is_empty() {
        // One form for each tree, and one tree for each form.
        let whole = opoka_syntax::module(text).expect("it has no problems");
        let printed = opoka_syntax::print::print(&whole);
        assert_eq!(opoka_syntax::module(&printed).as_ref(), Ok(&whole), "printing changes the program:\n{printed}");
        assert_eq!(opoka_syntax::print::print(&opoka_syntax::module(&printed).unwrap()), printed, "printing twice changes something");
    }
    let input = [Input { path: "m", text, tree: &checked.tree }];
    let mut problems = checked.diagnostics.clone();
    problems.extend(opoka_query::check(&input, &build, |_| true, None).problems.remove("m").unwrap_or_default());
    opoka_types::drop_explained(&mut problems);
    for d in &problems {
        assert!(!d.message.contains("please report it"), "the compiler has no reason: {}", d.message);
        assert!(d.start <= d.end && d.end <= text.len() && text.is_char_boundary(d.start) && text.is_char_boundary(d.end), "a problem without a place: {d:?}");
        assert!(d.fixes.iter().all(|f| f.is_ordered() && f.replace.iter().all(|r| r.end <= text.len())), "a fix without a place: {d:?}");
    }
    if !problems.is_empty() {
        return false;
    }
    let safe = promises(&checked.tree);
    with_program(&input, &build, |p| {
        opoka_lint::check(p, &opoka_lint::Levels::default(), |s| s.path == "m");
        let layouts = Layouts::new(&p.cx);
        let tests: Vec<_> = opoka_interp::tests_of(p, "m").into_iter().take(4).collect();
        let mut expected = Vec::new();
        for t in &tests {
            let ran = opoka_interp::run_within(p, *t, &mut Quiet, Limits { fuel: STEPS, ..Limits::default() });
            expected.push(match ran.outcome {
                Outcome::Returned => Some(End::Fine),
                Outcome::Failed => Some(End::Failed),
                Outcome::Stopped(Stop::Exit(n)) => Some(End::Other(n)),
                Outcome::Stopped(Stop::Trap { ref what, .. }) if what.contains("memory") || what.contains("stack") => None,
                Outcome::Stopped(Stop::Trap { .. }) => Some(End::Trap),
                Outcome::Stopped(Stop::Undefined { what, function }) => {
                    assert!(!safe, "undefined without unsafe code: {what} in {function}");
                    None
                }
                Outcome::Stopped(Stop::Stuck { .. } | Stop::Fuel | Stop::Unsupported { .. }) => None,
                Outcome::Stopped(Stop::Unknown { what, place }) => panic!("a constant without a value: {what} at {place}"),
            }.filter(|_| !ran.several));
        }
        let made = lower(p, &layouts, Job { start: Start::Tests(&tests), files: &BTreeMap::new(), graphs: None, variables: false });
        let before = match made {
            Ok(m) => m,
            Err(e) if ["this compiler makes", "assembly", "more memory", "TYP-36"].iter().any(|w| e.message.contains(w)) => return,
            Err(e) => panic!("no machine code can be made: {} at {}", e.message, e.place),
        };
        let valid = |m: &opoka_lir::Module, when: &str| if let Some(e) = opoka_lir::verify(m).first() { panic!("{when}, the code is not valid: {e}") };
        valid(&before, "after lowering");
        // Optimising takes ten times as long as all the rest, so it is done for one program in six.
        let mut after = before.clone();
        if opoka_syntax::fnv1a64(text.as_bytes()) % 6 == 0 {
            opoka_opt::optimise(&mut after, &mut opoka_opt::Options::default()).unwrap_or_else(|e| panic!("the optimiser: {e}"));
            valid(&after, "after optimising");
        }
        for (i, want) in expected.iter().enumerate().filter_map(|(i, e)| Some((i, e.as_ref()?))) {
            for (m, when) in [(&before, "after lowering"), (&after, "after optimising")] {
                let got = match run_main(m, &[&i.to_string()], 40 * STEPS).0 {
                    Ok(0) => End::Fine,
                    Ok(1) | Err(LirStop::Ended(1)) => End::Failed,
                    Err(LirStop::Trap | LirStop::Ended(134)) => End::Trap,
                    Ok(n) | Err(LirStop::Ended(n)) => End::Other(n),
                    Err(LirStop::Undefined(w)) if safe => panic!("{when}, test {i} does something undefined: {w}"),
                    Err(_) => continue,
                };
                assert_eq!(got, *want, "{when}, test {i} ends in another way");
            }
        }
    });
    true
}
