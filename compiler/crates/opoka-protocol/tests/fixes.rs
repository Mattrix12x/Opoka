//! `fix` turns the programs of `fixes.txt` into what is written below them.

use opoka_diag::Grade;
use opoka_protocol::Workspace;

/// The advice that comes first is what most people mean, also where it is not certain.
#[test]
fn the_best_advice_comes_first() {
    for (body, code, title) in [
        ("(sum: u64, count: usize) -> f64 {\n    return sum / count;", "TYP-45", "write `f64.round_from(sum) / f64.round_from(count)`"),
        ("(sum: u32) -> f64 {\n    return (sum + 1) / 2;", "TYP-45", "write `f64.from(sum + 1) / 2.0`"),
        ("(v: Span[i64]) -> i64 {\n    var sum: i64 = 0;\n    for i in 0..3 {\n        sum += v[i] * i;\n    }\n    return sum;", "TYP-45", "count with `usize`: write `0_usize`"),
        ("(n: u64) -> f64 {\n    return n;", "TYP-45", "write `f64.round_from(n)`"),
        ("(a: u32, b: &mut u32) {\n    let g = fn (x: u32) {\n        *b = x + a;\n    };\n    g(1);", "SYN-37", "capture them: `fn [b, a]`"),
        ("[T](x: T, y: T) -> bool {\n    return true;\n}\n\nfn g(t: str) -> bool {\n    return f(t, t);", "TYP-30", "let `T` take borrows: write `ref T`"),
        ("[F: Fn()](all: &mut Vec[Slot[F]], f: static F) {\n    return;\n}\n\nstruct Slot[F] {\n    f: F,", "TYP-30", "write `static F`"),
        ("[F: Fn()](all: &mut Vec[Box[static F]], g: F) effects [alloc, trap] {\n    all.push(Box.new(g));", "TYP-3", "write `g: static F`"),
        ("(d: u32) -> u16 {\n    return u16.from(d);", "TYP-44", "write `u16.truncate(d)`"),
        ("(d: u8) -> bool {\n    return d == '(';", "TYP-45", "write `b'('`"),
        ("(d: char) -> bool {\n    return d == \"(\";", "TYP-3", "write `'('`"),
        ("(d: u64) -> f64 {\n    return f64.from(d);", "TYP-44", "write `f64.round_from(d)`"),
    ] {
        let mut ws = Workspace::default();
        ws.open("m", format!("fn f{body}\n}}\n"));
        let problems = ws.problems(&["m"]).remove("m").unwrap_or_default();
        let first = problems.iter().find(|d| d.code == code).unwrap_or_else(|| panic!("no {code} in {body}: {problems:?}"));
        assert_eq!(first.fixes.first().map(|f| f.title.as_str()), Some(title), "{body}");
        // What is advised is right.
        let text = first.fixes[0].apply(&format!("fn f{body}\n}}\n"));
        let mut ws = Workspace::default();
        ws.open("m", text.clone());
        let left: Vec<String> = ws.problems(&["m"]).remove("m").unwrap_or_default().iter().map(|d| d.message.clone()).collect();
        assert!(!left.contains(&first.message), "{text}: {left:?}");
    }
}

#[test]
fn every_kind_of_fix_does_what_is_written() {
    let text = include_str!("fixes.txt");
    let mut wrong = Vec::new();
    let mut count = 0;
    for case in text.split("\n#### ").skip(1) {
        let (name, body) = case.split_once('\n').unwrap();
        let (before, after) = body.split_once("\n----\n").unwrap_or_else(|| panic!("{name} has no `----`"));
        let (after, left) = after.split_once("\n? ").unwrap_or((after, ""));
        let (before, after) = (before.trim_end(), after.trim_end());
        let mut ws = Workspace::default();
        ws.open("m", format!("{before}\n"));
        let done = ws.repair("m");
        let got = ws.modules["m"].text.trim_end().to_string();
        let problems = ws.problems(&["m"]).remove("m").unwrap_or_default();
        // What is left offers something, unless it is marked with `!`.
        let codes: Vec<String> = problems.iter().map(|d| format!("{}{}", d.code, if d.fixes.is_empty() && d.hint.is_none() { "!" } else { "" })).collect();
        if got != after || codes != left.split_whitespace().collect::<Vec<_>>() {
            let list: Vec<String> = problems.iter().map(|d| format!("{} {} {:?} {:?}", d.code, d.message, d.hint, d.fixes.iter().map(|f| &f.title).collect::<Vec<_>>())).collect();
            wrong.push(format!("== {name}\n{got}\n-- fixes: {done:?}\n-- left: {}", list.join("\n         ")));
        }
        assert!(problems.iter().all(|d| d.fixes.first().is_none_or(|f| f.grade != Grade::Auto)), "{name}: a certain fix was not applied");
        count += 1;
    }
    assert!(wrong.is_empty(), "{} of {count} cases are wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(count >= 18, "only {count} cases were found");
}

/// An agent that always takes the first advice, certain or not, must not end up where it has been, and no fix may leave a program that
/// cannot be parsed any more. `tests/tools/repairs.py` does the same with programs from elsewhere.
#[test]
fn advice_does_not_lead_in_circles() {
    let marks = |t: &str| t.replace("<CR>", "\r").replace("<BOM>", "\u{feff}").replace("<ZWSP>", "\u{200b}").replace("<BIDI>", "\u{202e}");
    let mut programs: Vec<String> = Vec::new();
    for case in include_str!("fixes.txt").split("\n#### ").skip(1) {
        programs.extend(case.split_once('\n').and_then(|c| c.1.split_once("\n----\n")).map(|c| format!("{}\n", c.0)));
    }
    for (file, mark) in [(include_str!("../../opoka-query/tests/codes.txt"), "\n== "), (include_str!("../../opoka-query/tests/ownership.txt"), "\n#### ")] {
        programs.extend(file.split(mark).skip(1).filter_map(|c| Some(marks(c.split_once('\n')?.1))));
    }
    // What the fuzzer and small mistakes led to.
    programs.extend([
        "use core.iter;\n\nfn f(x: u32) -> Option[iter.u32] {\n    return Option.none;\n}\n",
        "fn f(x: u32) {\n    match x {\n        1 => x == 2,\n        _ => {}\n    }\n}\n",
        "struct A {\n    n: u32,\n}\n\nimpl A {\n    fn a(&self) -> u32 {\n        return less;\n    }\n\n    fn b(&self) -> u32 {\n        let less2: u32 = self.n;\n        return less2;\n    }\n}\n",
        "fn f(t: str) -> usize {\n    var s: str = t;\n    s += \"x\";\n    return s.len();\n}\n",
        "@derive(Format)\nstruct A {\n    f: fn(),\n}\n\nfn f(a: &A) effects [alloc, trap] -> String {\n    return String.format(f\"{*a}\");\n}\n",
        "static TABLE: [CStr; 2] = [];\n",
    ].map(String::from));
    assert!(programs.len() > 300, "only {} programs", programs.len());
    for program in programs {
        let mut seen = vec![program.clone()];
        let mut story = String::new();
        for step in 0.. {
            assert!(step < 60, "no end:{story}\n{program}");
            let now = seen.last().unwrap().clone();
            let mut ws = Workspace::default();
            ws.open("m", now.clone());
            let problems = ws.problems(&["m"]).remove("m").unwrap_or_default();
            let broken = problems.iter().any(|d| d.node.as_deref().is_some_and(|n| n.contains("error")) || d.message.starts_with("unexpected"));
            let Some((d, fix)) = problems.iter().find_map(|d| Some((d, d.fixes.first()?))) else { break };
            let after = fix.apply(&now);
            story += &format!("\n{} {} -> {}", d.code, d.message, fix.title);
            assert!(!seen.contains(&after), "in a circle:{story}\n{after}");
            let mut next = Workspace::default();
            next.open("m", after.clone());
            let then = next.problems(&["m"]).remove("m").unwrap_or_default();
            assert!(broken || !then.iter().any(|d| d.message.starts_with("unexpected")), "a fix breaks the program:{story}\n{after}");
            seen.push(after);
        }
    }
}
