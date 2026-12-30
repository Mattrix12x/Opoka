//! Fixes: what is offered for each foreign habit, and how well damaged programs are repaired.

mod common;

use opoka_diag::Grade::{self, Auto, Review};
use opoka_syntax::check::check;
use opoka_syntax::decl::decls;
use opoka_syntax::generated::KEYWORDS;
use opoka_syntax::lexer::{lex, lex_all};
use opoka_syntax::repair::repair;
use opoka_tree::hash::body_hash;
use opoka_tree::Kind;
use common::Rng;
use std::collections::BTreeMap;

fn tokens(text: &str) -> Vec<String> {
    lex_all(text).0.tokens.into_iter().map(|t| t.text).collect()
}

/// One token deleted, repeated, replaced, exchanged with the next, or one inserted. Only tokens
/// that give the text its structure are inserted; names and values say what the program means.
fn damage(text: &str, r: &mut Rng) -> (&'static str, String) {
    const STRUCTURE: &[&str] = &[";", ",", ")", "]", "}", "(", "[", "{", ":", "=", "=>", "->", "."];
    let t: Vec<(usize, usize)> = lex(text).unwrap().tokens.iter().filter(|t| t.end > t.start).map(|t| (t.start, t.end)).collect();
    let i = r.below(t.len() - 1);
    let ((a, b), (c, d)) = (t[i], t[i + 1]);
    // A name or a value cannot be restored, so only damage to the rest is measured.
    let word = |(a, b): (usize, usize)| text[a..b].starts_with(|c: char| c.is_ascii_alphanumeric() || "_\"'".contains(c)) && !KEYWORDS.contains(&&text[a..b]);
    match r.below(6) {
        0 | 1 | 4 if word(t[i]) => ("lose name", if r.below(2) == 0 { format!("{} {}", &text[..a], &text[b..]) } else { format!("{}{}{}", &text[..a], r.pick(STRUCTURE), &text[b..]) }),
        0 | 1 => ("delete", format!("{} {}", &text[..a], &text[b..])),
        2 => ("repeat", format!("{} {}", &text[..b], &text[a..])),
        3 => ("insert", format!("{}{} {}", &text[..a], r.pick(STRUCTURE), &text[a..])),
        4 => ("replace", format!("{}{}{}", &text[..a], r.pick(STRUCTURE), &text[b..])),
        _ => ("exchange", format!("{}{} {} {}{}", &text[..a], &text[c..d], &text[b..c], &text[a..b], &text[d..])),
    }
}

/// What the first fix makes of each invalid example, and its grade. The other examples have none.
const EXPECTED: &[(&str, Grade, &str)] = &[
    ("and-or-mixing", Auto, "return (a and b) or c;"),
    ("angle-bracket-call", Auto, "max[i32](5, 3)"),
    ("angle-bracket-generics", Auto, "fn largest[T: Ord](a: T, b: T) -> T {"),
    ("unsafe-extern-block", Auto, "\nextern \"c\" {"),
    ("arm-semicolon", Auto, "0 => stop(),"),
    ("arrow-member", Auto, "return s.side;"),
    ("assert-statement", Auto, "assert(a == b);"),
    ("assignment-in-condition", Review, "if x == 5 {"),
    ("await-suffix", Auto, "await task;"),
    ("bang-negation", Auto, "return not done;"),
    ("bitwise-comparison", Auto, "return (status & 0x20) == 0;"),
    ("bitwise-mixing", Auto, "return (a & b) | c;"),
    ("block-comment", Auto, "// A C-style comment."),
    ("byte-literal-two", Auto, "return b == b\"\\r\\n\";"),
    ("c-style-for", Review, "for i in 0..n {"),
    ("chained-comparison", Auto, "return a < b and b < c;"),
    ("colon-result", Auto, "fn double(x: u32) -> u32 {"),
    ("comparison-bitwise-right", Auto, "return expected == (value & mask);"),
    ("discard-without-let", Auto, "    let _ = next();"),
    ("double-colon-path", Auto, "use std.collections::HashMap;"),
    ("effects-after-result", Auto, "fn name(id: u32) effects [alloc] -> String {"),
    ("export-keyword", Auto, "\n@export(\"twice\")\npub extern \"c\" fn twice(x: u32) -> u32 {"),
    ("field-semicolons", Auto, "x: i32,\n    y: i32,"),
    ("float-trailing-dot", Auto, "return 1.0 / 2.0;"),
    ("grouped-import", Auto, "use std.collections.HashMap;\nuse std.collections.Set;"),
    ("if-as-value", Auto, "let s: i32 = x < 0 ? -1 : 1;"),
    ("if-let", Auto, "match items.first() { Option.some(x) => {"),
    ("import", Auto, "use std.io;"),
    ("increment", Auto, "m += 1;"),
    ("let-mut", Auto, "var n: u32 = 0;"),
    ("let-without-value", Auto, "var x: u32;"),
    ("lifetime-parameter", Review, "fn first(items: &Span[u8]) -> &'a u8 {"),
    ("logical-and-symbol", Auto, "return a and b;"),
    ("missing-brace", Review, "        go();\n    }\n}"),
    ("missing-brace-at-end", Review, "        go();\n    }\n}"),
    ("missing-let", Review, "let x: i32 = 5;"),
    ("missing-semicolon", Review, "let x: u32 = 42;"),
    ("cfg-equals", Auto, "@cfg(all(test, os(\"linux\")))"),
    ("cfg-not", Auto, "@cfg(none(os(\"windows\")))"),
    ("named-rest", Auto, "fn printf(format: Ptr[u8], ...) effects [io] -> i32;"),
    ("new-value", Review, "return Point(0, 0);"),
    ("is-not", Auto, "return not (x is Option.none);"),
    ("not-is", Auto, "return not (x is Option.none);"),
    ("not-comparison", Auto, "return not (a == b);"),
    ("open-range", Auto, "return items[0..1][0];"),
    ("pub-crate", Auto, "internal fn helper() {"),
    ("python-def", Auto, "fn area(w: u32, h: u32) -> u32 {"),
    ("question-mark-propagation", Auto, "let port: u16 = try parse_u16(text);"),
    ("rust-attribute", Auto, "@test\n"),
    ("single-quoted-string", Auto, "say(\"hello\");"),
    ("slice-type", Auto, "fn sum(items: Span[u32]) -> u32 {"),
    ("static-mut", Auto, "static var COUNT: u32 = 0;"),
    ("stray-semicolon", Auto, "}\n"),
    ("struct-literal-braces", Auto, "return Point(x: 0, y: 0);"),
    ("tail-expression", Auto, "return a + b;"),
    ("throw", Auto, "fail e;"),
    ("type-first", Review, "let x: i32 = 5;"),
    ("typed-self", Auto, "fn reset(&mut self) {"),
    ("unit-struct", Auto, "struct Marker { }"),
    ("variant-braces", Auto, "circle(radius: f32),"),
];

#[test]
fn foreign_habits_have_exact_fixes() {
    let mut wrong = Vec::new();
    let mut names = Vec::new();
    for entry in std::fs::read_dir(common::repo_root().join("specification/examples/invalid")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap().to_string();
        let text = std::fs::read_to_string(&path).unwrap();
        let first = check("m", &text).diagnostics.into_iter().next().expect("the example is invalid");
        match (EXPECTED.iter().find(|x| x.0 == name), first.fixes.first()) {
            (None, None) => {}
            (Some((_, grade, line)), Some(f)) if f.grade == *grade && f.apply(&text).contains(line) => {}
            (e, f) => wrong.push(format!("{name}: expected {e:?}, got {:?}", f.map(|f| (f.grade, f.apply(&text))))),
        }
        names.push(name);
    }
    wrong.extend(EXPECTED.iter().filter(|x| !names.contains(&x.0.to_string())).map(|x| format!("there is no example {}", x.0)));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Fixes in places where the simple case is not enough.
#[test]
fn rewrites_know_their_context() {
    let first = |body: &str| -> String {
        let text = format!("fn f() {{\n    {body}\n}}\n");
        let c = check("m", &text);
        let f = c.diagnostics.first().and_then(|d| d.fixes.first()).unwrap_or_else(|| panic!("no fix for {body}: {:?}", c.diagnostics.first()));
        let grade = if f.grade == Auto { "" } else { "? " };
        format!("{grade}{}", f.apply(&text).lines().nth(1).unwrap().trim())
    };
    for (body, expected) in [
        ("let x: u8 = a()?.b;", "let x: u8 = (try a()).b;"),
        ("let x: u8 = a.b(c)[0]?;", "let x: u8 = try a.b(c)[0];"),
        ("let x: bool = '0' <= c <= '9';", "let x: bool = '0' <= c and c <= '9';"),
        ("let x: bool = b'a' <= t[i] <= b'z';", "let x: bool = b'a' <= t[i] and t[i] <= b'z';"),
        ("let x: P = P { a, b: 1, c };", "let x: P = P(a: a, b: 1, c: c);"),
        ("let x: P = P {};", "let x: P = P();"),
        ("let x: Vec<Vec<u8>> = y;", "let x: Vec[Vec[u8]] = y;"),
        ("let x: bool = 0 <= n + 1 < m;", "let x: bool = 0 <= n + 1 and n + 1 < m;"),
        ("let x: bool = c or a < b < d;", "let x: bool = c or (a < b and b < d);"),
        ("let x: bool = a == b == c;", "? let x: bool = a == b and b == c;"),
        // C and Go group these in different ways.
        ("let x: u8 = a << 2 + 1;", "? let x: u8 = a << (2 + 1);"),
        ("let x: u8 = a | b ^ c;", "? let x: u8 = a | (b ^ c);"),
        ("let x: u8 = a ^ b | c;", "let x: u8 = (a ^ b) | c;"),
        ("let x: u8 = a << 2 << 3;", "let x: u8 = (a << 2) << 3;"),
        ("let x: bool = a or b and c or d;", "let x: bool = a or (b and c) or d;"),
        ("if let Some(x) = o { g(x) } else { h(); }", "match o { Option.some(x) => { g(x) } _ => { h(); } }"),
        ("for (int i = 0; i <= n; i++) { g(i); }", "? for i in 0..=n { g(i); }"),
        ("let s: str = \u{201c}a b\u{201d};", "let s: str = \"a b\";"),
        ("# a comment", "// a comment"),
        ("println!(\"x\");", "io.println(\"x\");"),
        ("let x: f32 = 1.5f32;", "let x: f32 = 1.5_f32;"),
        ("let y: u8 = if a ? b : c { 1 } else { 2 };", "let y: u8 = (a ? b : c) ? 1 : 2;"),
    ] {
        assert_eq!(first(body), expected, "for {body}");
    }
    // One habit after another.
    let (fixed, _) = repair("m", "struct P {\n    a: u8,\n}\nfn f(a: u8) -> P {\n    P { a }\n}\n");
    assert!(fixed.contains("    return P(a: a);\n") && check("m", &fixed).is_ok(), "{fixed}");
    // A value and a statement in the last place of a block.
    let tail = |text: &str| -> Vec<String> {
        check("m", text).diagnostics[0].fixes.iter().map(|f| format!("{}{}", if f.grade == Auto { "" } else { "? " }, f.title)).collect()
    };
    assert_eq!(tail("fn f() -> u8 {\n    g()\n}\n"), ["return the value"]);
    assert_eq!(tail("fn f() {\n    g()\n}\n"), ["end the statement with `;`"]);
    assert_eq!(tail("fn f(a: bool) -> u8 {\n    if a {\n        g()\n    }\n    return 1;\n}\n"), ["? return the value", "? end the statement with `;`"]);
    assert_eq!(tail("fn f(a: bool) -> u8 {\n    if a {\n        x = 1\n    }\n    return 1;\n}\n"), ["end the statement with `;`"]);
}

/// Repairing a module applies every certain fix, however many rounds it takes.
#[test]
fn certain_fixes_are_applied_together() {
    let text = "use alloc::vec::Vec;\r\n\r\nstruct P {\r\n    x: i32;\r\n}\r\n\r\nfn sum(items: &[i32], p: P) -> i32 {\r\n    let mut s: i32 = 0i32;\r\n    \
                for i in 0..items.len() {\r\n        if i != 0 && !p.x == 3 {\r\n            s += items[i]\r\n        }\r\n    }\r\n    s\r\n}\r\n";
    let (fixed, done) = repair("m", text);
    assert!(check("m", &fixed).is_ok(), "{fixed}\n{done:?}");
    assert!(fixed.contains("if i != 0 and not (p.x == 3) {") && fixed.contains("var s: i32 = 0_i32;") && fixed.contains("return s;"), "{fixed}");
    assert_eq!(repair("m", &fixed), (fixed.clone(), vec![]));
}

#[derive(Default)]
struct Score {
    damaged: usize,
    /// How many still parse; no check of form can see them.
    silent: usize,
    diagnostics: usize,
    first: usize,
    offered: usize,
    clean: usize,
    others: usize,
    kept: usize,
}

/// Measures repairs on programs with one damaged token. `OPOKA_FUZZ=N` measures N programs and
/// `--nocapture` prints the table.
#[test]
fn damaged_programs_are_repaired() {
    let count = std::env::var("OPOKA_FUZZ").ok().and_then(|n| n.parse().ok()).unwrap_or(600);
    let sources: Vec<String> = common::parsing_sources().into_iter().map(|s| s.1).filter(|t| check("m", t).is_ok()).collect();
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let mut scores: BTreeMap<&str, Score> = BTreeMap::new();
    for _ in 0..count {
        let text = &sources[r.below(sources.len())];
        let (how, broken) = damage(text, &mut r);
        if tokens(&broken) == tokens(text) {
            continue;
        }
        let s = scores.entry(how).or_default();
        s.damaged += 1;
        let c = std::panic::catch_unwind(|| check("m", &broken)).unwrap_or_else(|_| panic!("PROGRAM {how}\n{broken}\n====="));
        let Some(first) = c.diagnostics.first() else {
            s.silent += 1;
            continue;
        };
        s.diagnostics += c.diagnostics.len();
        let fixed: Vec<String> = first.fixes.iter().map(|f| f.apply(&broken)).collect();
        s.first += fixed.first().is_some_and(|f| tokens(f) == tokens(text)) as usize;
        s.offered += fixed.iter().any(|f| tokens(f) == tokens(text)) as usize;
        s.clean += fixed.first().is_some_and(|f| check("m", f).is_ok()) as usize;
        // The declarations that were not damaged keep their addresses and their hashes.
        let before = check("m", text).tree;
        let hashes = |tree: &opoka_tree::Node| -> Vec<(String, String)> {
            let simple = decls("m", tree).into_iter().filter(|d| !matches!(d.node.kind, Kind::Impl | Kind::Trait | Kind::ExternBlock | Kind::Error));
            simple.filter_map(|d| Some((d.path, body_hash(d.node).ok()?.to_string()))).collect()
        };
        let (old, new) = (hashes(&before), hashes(&c.tree));
        s.others += old.len().saturating_sub(1);
        s.kept += old.iter().filter(|h| new.contains(h)).count().min(old.len().saturating_sub(1));
    }
    let share = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
    let show = |name: &str, s: &Score| {
        let seen = s.damaged - s.silent;
        let messages = s.diagnostics as f64 / seen.max(1) as f64;
        let shares = [share(s.first, seen), share(s.offered, seen), share(s.clean, seen), share(s.kept, s.others)];
        println!("{name:9} {:>6} {:>7.1} {messages:>8.2} {:>7.1} {:>7.1} {:>7.1} {:>7.1}", s.damaged, share(s.silent, s.damaged), shares[0], shares[1], shares[2], shares[3]);
        shares
    };
    println!("{:9} {:>6} {:>7} {:>8} {:>7} {:>7} {:>7} {:>7}", "damage", "number", "silent%", "messages", "first%", "among%", "clean%", "others%");
    let mut all = Score::default();
    for (how, s) in &scores {
        show(how, s);
        // A lost name cannot be restored, so it says nothing about repairs.
        if *how != "lose name" {
            for (a, b) in [
                (&mut all.damaged, s.damaged), (&mut all.silent, s.silent), (&mut all.diagnostics, s.diagnostics), (&mut all.first, s.first),
                (&mut all.offered, s.offered), (&mut all.clean, s.clean), (&mut all.others, s.others), (&mut all.kept, s.kept),
            ] {
                *a += b;
            }
        }
    }
    let [first, offered, _, kept] = show("structure", &all);
    let messages = all.diagnostics as f64 / (all.damaged - all.silent) as f64;
    assert!(first > 65.0 && offered > 70.0, "fewer programs are restored than before: {first:.1}%, {offered:.1}%");
    assert!(kept > 98.0 && messages < 1.2, "one mistake spreads: {kept:.1}% of the other declarations kept, {messages:.2} messages");
}
