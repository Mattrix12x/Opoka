//! Every short function out of a set of statements, and not only some of them: those that the checker accepts do
//! nothing undefined, whichever way their conditions go. That is a proof for this set and this length, and mistakes in
//! rules about ownership mostly show in very short programs already.
//!
//! `LENGTH=4 cargo test --release -p opoka-query --test small_scope -- --nocapture` takes the next length.

use opoka_interp::{Host, Limits, Outcome, Stop};
use opoka_query::{with_program, Build, Input};
use opoka_syntax::check::check_for;
use std::collections::BTreeSet;

/// `S` owns memory, so that everything that is used after its end, twice or not at all is noticed. `c()` is true in
/// the runs whose number has the bit set.
const HEAD: &str = "use core.sync.Atomic;
use core.sync.Ordering;

static WAY: Atomic[u32] = Atomic.new(0);
static LAST: Atomic[u32] = Atomic.new(0);

fn c() effects [] -> bool {
    let n: u32 = WAY.load(Ordering.relaxed);
    WAY.store(n >> 1, Ordering.relaxed);
    return (n & 1) == 1;
}

struct S {
    a: Box[u32],
}

fn s(n: u32) effects [alloc, trap] -> S {
    return S(a: Box.new(n));
}

impl Drop for S {
    fn drop(&mut self) effects [] {
        *self.a = 9;
    }
}

ref struct R {
    r: &S,
}

ref enum E {
    one(&S),
    pair(&S, &S),
    no,
}

ref struct D {
    r: &S,
}

impl Drop for D {
    fn drop(&mut self) effects [] {
        LAST.store(*self.r.a, Ordering.relaxed);
    }
}

struct Keep[ref F] {
    f: F,
}

fn look(x: &S) {
    assert(*x.a < 9);
}

fn bump(x: &mut S) {
    *x.a = (*x.a + 1) % 8;
}

fn take(x: S) {
    assert(*x.a < 9);
}

fn same(x: &S) -> &S in x {
    return x;
}

fn part(x: &mut S) -> &mut u32 in x {
    return &mut x.a;
}

fn put(l: &mut Vec[&S] in x, x: &S) effects [alloc, trap] {
    l.push(x);
}
";

const START: &str = "    var x: S = s(1);
    var y: S = s(2);
    var r: &S = &x;
    var o: Option[S] = Option.none;
    var l: Vec[&S] = Vec.new();
    var q: (S, S) = (s(3), s(4));
    var a: [&S; 2] = [&x, &x];
    var b: Box[&S] = Box.new(&x);
    var e: E = E.no;
    var d: Option[(D, u8)] = Option.none;
";

/// Each statement stands at each place. The variables above are all that they speak of.
const STATEMENTS: &[&str] = &[
    "x = s(5);",
    "x = y;",
    "y = x;",
    "r = &x;",
    "r = &y;",
    "r = same(&q.0);",
    "look(r);",
    "look(&x);",
    "take(x);",
    "take(y);",
    "take(q.0);",
    "bump(&mut x);",
    "bump(&mut q.0);",
    "*part(&mut y) = 6;",
    "core.mem.swap(&mut x, &mut y);",
    "o = Option.some(x);",
    "o = Option.some(y);",
    "o = Option.none;",
    "x = o orelse s(6);",
    "match &o { Option.some(z) => { r = z; } Option.none => { } }",
    "match o { Option.some(z) => { take(z); } Option.none => { } }",
    "put(&mut l, &x);",
    "put(&mut l, r);",
    "if not l.is_empty() { r = l[0]; }",
    "l = Vec.new();",
    "q.1 = x;",
    "q = (y, s(7));",
    "if c() { take(x); }",
    "if c() { r = &y; } else { x = s(8 % 8); }",
    "while c() { look(r); x = s(7); }",
    "while c() { let t: S = s(0); r = &t; }",
    "if c() { return; }",
    "defer { look(&y); }",
    "{ let f = fn [&mut x] () { bump(x); }; r = &y; }",
    "{ let f = fn [y] () { look(&y); }; f(); }",
    "{ let k: R = R(r: &y); r = k.r; }",
    "a[0] = &y;",
    "r = a[1];",
    "r = a.span()[0];",
    "a = [r, &q.1];",
    "*b = &y;",
    "r = *b;",
    "e = E.pair(&q.0, &y);",
    "match e { E.one(z) => { r = z; } E.pair(z, _) => { r = z; } E.no => { } }",
    "match &mut e { E.one(z) => { *z = &y; } E.pair(_, z) => { *z = &x; } E.no => { } }",
    "{ let k = Keep(f: fn [r] () { look(r); }); y = s(1); (k.f)(); }",
    "{ let p: &mut S = &mut y; let g = fn [p] () { bump(p); }; g(); g(); }",
    "x = core.mem.replace(&mut y, s(2));",
    "d = Option.some((D(r: &y), 1));",
    "d = Option.none;",
];

/// The same for values that are `static`. They can be kept in `Kept`, which is looked at after the function has ended.
const LASTING_HEAD: &str = r#"
ref struct Hold {
    at: &mut &S,
}

impl Hold {
    fn slot(&mut self) -> &mut &S in self {
        return &mut *self.at;
    }

    fn inner(self) -> &mut &S in self {
        return self.at;
    }
}

trait Put {
    fn put(&mut self in x, x: &S);
}

impl Put for Hold {
    fn put(&mut self in x, x: &S) {
        *self.at = x;
    }
}

fn forever(n: u32) effects [alloc, trap] -> static &S {
    unsafe("nothing frees it") {
        return Box.new(s(n)).into_raw().to_ref();
    }
}

fn lasting() effects [alloc, trap] -> static &mut &S {
    unsafe("nothing frees it") {
        return Box.new(forever(1)).into_raw().cast[&S]().to_mut();
    }
}

fn several() effects [alloc, trap] -> static SpanMut[&S] {
    unsafe("nothing frees it") {
        return SpanMut.from_raw(Box.new([forever(2), forever(3)]).into_raw().cast[&S](), 2);
    }
}

struct Kept {
    g: Option[static &mut &S],
    h: Option[static Hold],
    v: Option[static SpanMut[&S]],
    w: Vec[static &mut &S],
    m: Option[static &mut S],
}

fn kept() -> Kept {
    return Kept(g: Option.none, h: Option.none, v: Option.none, w: Vec.new(), m: Option.none);
}

fn after(k: Kept) {
    let Kept(g, h, v, w, m) = k;
    if g.is_some() {
        look(*(g orelse return));
    }
    if h.is_some() {
        look(*(h orelse return).at);
    }
    if v.is_some() {
        let all: SpanMut[&S] = v orelse return;
        look(all[0]);
        look(all[1]);
    }
    for p in &w {
        look(**p);
    }
    if m.is_some() {
        look(m orelse return);
    }
}

fn any[ref T](to: &mut T in x, x: T) {
    *to = x;
}

fn first[ref T](all: &mut Vec[T]) -> &mut T in all {
    return &mut all[0];
}
"#;

const LASTING_START: &str = "    var x: S = s(1);
    var r: &S = &x;
    var k: static &S = forever(4);
    var g: static &mut &S = lasting();
    var h: static Hold = Hold(at: lasting());
    var v: static SpanMut[&S] = several();
    var w: Vec[static &mut &S] = Vec.from([lasting()]);
    var b: Box[static Hold] = Box.new(Hold(at: lasting()));
    var o: Option[static &mut &S] = Option.some(lasting());
    var m: static &mut S = Box.leak(Box.new(s(7)));
";

const LASTING: &[&str] = &[
    "out.g = Option.some(g);",
    "out.h = Option.some(h);",
    "out.v = Option.some(v);",
    "out.w = w;",
    "out.h = Option.some(b.into_inner());",
    "out.g = o;",
    "h = Hold(at: g);",
    "x = s(5);",
    "take(x);",
    "r = &x;",
    "r = k;",
    "look(r);",
    "r = *g;",
    "r = v[0];",
    "r = *h.at;",
    "*g = &x;",
    "*g = r;",
    "*g = k;",
    "g = lasting();",
    "any(&mut *g, r);",
    "any(&mut g, lasting());",
    "core.mem.swap(&mut *g, &mut r);",
    "core.mem.swap(&mut g, &mut w[0]);",
    "core.mem.swap(&mut h, &mut *b);",
    "{ let z: Hold = h; *z.at = r; look(*z.at); }",
    "{ let p: &mut &S = &mut *h.at; any(p, r); }",
    "{ let p: & &S = &*g; r = *p; }",
    "r = core.mem.replace(&mut *g, r);",
    "{ let p: &mut &S = &mut *g; *p = &x; }",
    "{ let p: &mut &S = g; *p = &x; look(*p); }",
    "{ let t = (g, 1_u8); *t.0 = &x; }",
    "{ var f = fn [&mut g, r] () { *g = r; }; f(); }",
    "{ var f = fn [g, r] () { *g = r; }; f(); }",
    "h.put(&x);",
    "h.put(k);",
    "*h.at = r;",
    "h.at = &mut r;",
    "h.at = lasting();",
    "*h.slot() = &x;",
    "{ let p: &mut &S = h.slot(); *p = r; }",
    "{ let p: &mut &S = h.inner(); *p = r; }",
    "{ let d: &mut dyn Put = &mut h; d.put(&x); }",
    "v[0] = &x;",
    "v[0] = k;",
    "v.reverse();",
    "{ let a: [&S; 2] = [r, k]; v.copy_from(a.span()); }",
    "for p in v.iter_mut() { *p = &x; }",
    "{ let (p, q) = v.split_at_mut(1); p[0] = &x; look(q[0]); }",
    "any(&mut v[1], &x);",
    "w.push(g);",
    "*w[0] = &x;",
    "**first(&mut w) = &x;",
    "any(first(&mut w), g);",
    "for p in &mut w { **p = &x; }",
    "for p in w { *p = &x; look(*p); }",
    "b.put(&x);",
    "*b.at = r;",
    "*b.slot() = r;",
    "match &mut o { Option.some(p) => { **p = &x; } Option.none => { } }",
    "match o { Option.some(p) => { *p = &x; look(*p); } Option.none => { } }",
    "out.m = Option.some(m);",
    "*m = s(6);",
    "r = &*m;",
    "*m = x;",
    "x = core.mem.replace(&mut *m, s(8));",
    "bump(m);",
    "if c() { *g = r; }",
    "if c() { r = k; }",
    "while c() { g = lasting(); r = &x; }",
];

/// The functions of one kind: what all of them have at the top, in what they begin, and what they do.
struct Kind {
    head: String,
    params: &'static str,
    start: &'static str,
    statements: &'static [&'static str],
    /// What a test does with a function in each run.
    run: fn(usize) -> String,
}

struct Quiet;

impl Host for Quiet {
    fn write(&mut self, _: i32, bytes: &[u8]) -> i64 {
        bytes.len() as i64
    }
    fn read(&mut self, _: i32, _: usize) -> Option<Vec<u8>> {
        None
    }
}

/// Checks many functions at once, and runs those that are accepted. Returns how many that were.
fn look(kind: &Kind, functions: &[Vec<usize>]) -> usize {
    let mut text = kind.head.clone();
    for (i, f) in functions.iter().enumerate() {
        let body: String = f.iter().map(|k| format!("    {}\n", kind.statements[*k])).collect();
        // The runs of a test stand in it, one after the other.
        text += &format!("\nfn f{i}({}) effects [alloc, trap] {{\n{}{body}}}\n\n@test\nfn t{i}() effects [alloc, trap] {{\n    for way in 0_u32..8 {{\n        WAY.store(way, Ordering.relaxed);\n{}    }}\n}}\n", kind.params, kind.start, (kind.run)(i));
    }
    let build = Build::host(true);
    let checked = check_for("m", &text, &build);
    let whole = |list: Vec<opoka_diag::Diagnostic>| -> BTreeSet<usize> {
        list.iter().filter_map(|d| {
            let start = text[..d.start].rfind("\nfn f")? + 5;
            text[start..].split('(').next()?.parse().ok()
        }).collect()
    };
    let mut wrong = whole(checked.diagnostics.clone());
    assert!(checked.diagnostics.iter().all(|d| !d.code.starts_with("SYN") && !d.code.starts_with("LEX")), "{:?}", checked.diagnostics.first());
    let input = [Input { path: "m", text: &text, tree: &checked.tree }];
    let more = opoka_query::check(&input, &build, |_| true, None).problems.remove("m").unwrap_or_default();
    if let Some(d) = more.iter().find(|d| !["MEM", "MOD", "EFF"].contains(&&d.code[..3]) && d.code != "SYN-37" && d.code != "CON-1") {
        panic!("a statement is wrong in itself: {d:?}\n{}", &text[text[..d.start].rfind("\nfn").unwrap()..d.end]);
    }
    wrong.extend(whole(more));
    if wrong.len() == functions.len() {
        return 0;
    }
    if !wrong.is_empty() {
        // Without the refused ones, the rest is a program.
        let good: Vec<Vec<usize>> = functions.iter().enumerate().filter(|(i, _)| !wrong.contains(i)).map(|x| x.1.clone()).collect();
        return look(kind, &good);
    }
    with_program(&input, &build, |p| {
        for (i, t) in opoka_interp::tests_of(p, "m").into_iter().enumerate() {
            let ran = opoka_interp::run_within(p, t, &mut Quiet, Limits { fuel: 1_000_000, ..Limits::default() });
            if let Outcome::Stopped(Stop::Undefined { what, function }) = ran.outcome {
                let body: Vec<&str> = functions[i].iter().map(|k| kind.statements[*k]).collect();
                panic!("accepted, and undefined: {what} in {function}\n{}{}", kind.start, body.join("\n"));
            }
        }
    });
    functions.len()
}

/// Tries every function of a kind, and says how many are accepted, of how many.
fn all_of(kind: &Kind) -> (usize, usize) {
    let length: u32 = std::env::var("LENGTH").ok().and_then(|l| l.parse().ok()).unwrap_or(2);
    let n = kind.statements.len();
    let total = n.pow(length);
    let all = |i: usize| (0..length).scan(i, |i, _| { let k = *i % n; *i /= n; Some(k) }).collect::<Vec<usize>>();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let accepted = std::sync::atomic::AtomicUsize::new(0);
    const PART: usize = 400;
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(1, usize::from) {
            s.spawn(|| loop {
                let from = next.fetch_add(PART, std::sync::atomic::Ordering::Relaxed);
                if from >= total {
                    break;
                }
                let part: Vec<Vec<usize>> = (from..total.min(from + PART)).map(all).collect();
                accepted.fetch_add(look(kind, &part), std::sync::atomic::Ordering::Relaxed);
            });
        }
    });
    let accepted = accepted.into_inner();
    println!("{total} functions of {length} statements: {accepted} accepted, and none of them does anything undefined");
    (accepted, total)
}

#[test]
fn what_is_accepted_is_sound() {
    let (accepted, total) = all_of(&Kind { head: HEAD.into(), params: "", start: START, statements: STATEMENTS, run: |i| format!("        f{i}();\n") });
    assert!(accepted * 20 > total, "only {accepted} of {total} are accepted");
}

#[test]
fn what_is_accepted_with_static_values_is_sound() {
    let run = |i| format!("        var k{i}: Kept = kept();\n        f{i}(&mut k{i});\n        after(k{i});\n");
    let (accepted, total) = all_of(&Kind { head: format!("{HEAD}{LASTING_HEAD}"), params: "out: &mut Kept", start: LASTING_START, statements: LASTING, run });
    assert!(accepted * 10 > total, "only {accepted} of {total} are accepted");
}
