//! The limits on nesting (REP-20): trees at the limit work in every pass on a small stack, and
//! deeper ones are rejected with a diagnostic, never with a crash.

use opoka_syntax::check::check;
use opoka_syntax::parser::MAX_BRACKETS;
use opoka_syntax::repair::repair;
use opoka_syntax::{canonical, edit, module, names, parser, print, tree};
use opoka_tree::{bin, field as f, hash, json, Kind, Node, Value, MAX_DEPTH};

/// The stack every pass must fit in, in this unoptimised build. It is the default of the main
/// thread on Windows, the smallest of the systems the compiler is meant for.
const STACK: usize = 1 << 20;

fn on_small_stack(job: impl FnOnce() + Send) {
    std::thread::scope(|s| std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, job).unwrap().join().unwrap());
}

/// A program whose tree or text nests `n` times, in each way that syntax can nest.
fn program(shape: &str, n: usize) -> String {
    let body = |b: String| format!("fn f() {{\n{b}\n}}\n");
    let around = |open: &str, inner: &str, close: &str| format!("{}{inner}{}", open.repeat(n), close.repeat(n));
    match shape {
        "operator chain" => body(format!("let x = {};", vec!["a"; n + 1].join(" + "))),
        "method chain" => body(format!("let x = a{};", ".m(1)".repeat(n))),
        "prefix operators" => body(format!("let x = {}a;", "- ".repeat(n))),
        "calls" => body(format!("let x = {};", around("g(", "a", ")"))),
        "arrays" => body(format!("let x = {};", around("[", "a", "]"))),
        "conditions" => body(format!("let x = {};", around("(a ? b : ", "c", ")"))),
        "right operands" => body(format!("let x = {};", around("a * (b + ", "c", ")"))),
        "orelse" => body(format!("let x = {}a;", "a orelse fail ".repeat(n))),
        "closures" => body(around("let x = fn () {\n", "g();", "};\n")),
        "blocks" => body(around("if a {\n", "g();", "}\n")),
        "else if" => body(format!("{}{{ }}", "if a { } else ".repeat(n))),
        "match" => body(around("match a { _ => {\n", "g();", "} }\n")),
        "types" => format!("fn f(x: {}) {{\n}}\n", around("Vec[", "u8", "]")),
        "references" => format!("fn f(x: {}u8) {{\n}}\n", "& ".repeat(n)),
        "function types" => format!("fn f(x: {}) {{\n}}\n", around("fn(", "u8", ")")),
        "patterns" => body(format!("let {} = a;", around("A(", "b", ")"))),
        "attributes" => format!("@a({})\nfn f() {{\n}}\n", around("b(", "c", ")")),
        "parentheses" => body(format!("let x = {};", around("(", "a", ")"))),
        "pattern parentheses" => body(format!("let {} = a;", around("(", "b", ")"))),
        _ => panic!("no shape {shape}"),
    }
}

const SHAPES: &[&str] = &[
    "operator chain", "method chain", "prefix operators", "calls", "arrays", "conditions", "right operands", "orelse", "closures",
    "blocks", "else if", "match", "types", "references", "function types", "patterns", "attributes", "parentheses",
    "pattern parentheses",
];

/// The largest `n` for which the program is accepted. Acceptance only ever ends once.
fn deepest(shape: &str) -> usize {
    let (mut good, mut bad) = (1, 1000);
    assert!(module(&program(shape, good)).is_ok(), "{shape}: {:?}", module(&program(shape, good)).err());
    while bad - good > 1 {
        let mid = (good + bad) / 2;
        if module(&program(shape, mid)).is_ok() { good = mid } else { bad = mid }
    }
    good
}

#[test]
fn every_pass_works_at_the_limit_on_a_small_stack() {
    for shape in SHAPES {
        let n = deepest(shape);
        let text = program(shape, n);
        let t = module(&text).unwrap();
        // The program is at one of the two limits, or one more level would pass it by itself.
        let brackets = {
            let mut depth = 0i32;
            text.chars().map(|c| { depth += "([{".contains(c) as i32 - ")]}".contains(c) as i32; depth }).max().unwrap() as usize
        };
        assert!(t.depth() > MAX_DEPTH - 6 || brackets == MAX_BRACKETS, "{shape}: depth {}, brackets {brackets}", t.depth());

        on_small_stack(|| {
            let parsed = parser::parse(&text);
            let built = tree::build(&parsed, &text);
            assert_eq!(built.root, t);
            let printed = print::print(&t);
            assert_eq!(module(&printed).unwrap(), t.clone(), "{shape}");
            canonical::check(&t).unwrap();
            assert_eq!(canonical::decode_json(&json::encode(&t).unwrap()).unwrap(), t);
            assert_eq!(canonical::decode_bin(&bin::encode(&t).unwrap()).unwrap(), t);
            hash::interface_hash(&t.list(f::FILE_ITEMS)[0]).unwrap();
        });
    }
}

#[test]
fn anything_deeper_is_rejected_with_a_diagnostic() {
    for shape in SHAPES {
        for n in [deepest(shape) + 1, 400, 20_000] {
            let text = program(shape, n);
            on_small_stack(|| {
                let e = module(&text).unwrap_err();
                assert!(e.contains("(REP-20)"), "{shape} {n}: {e}");
            });
        }
    }
    // Unfinished nesting is a syntax error like any other.
    on_small_stack(|| {
        for open in ["(", "[", "{", "f(", "- "] {
            assert!(module(&format!("fn f() {{ let x = {}", open.repeat(20_000))).is_err());
        }
    });
}

#[test]
fn the_diagnostic_names_the_statement_that_is_too_deep() {
    let long = vec!["a"; 300].join(" + ");
    let e = module(&format!("fn f() {{\n    g();\n    if a {{\n        let x = {long};\n    }}\n}}\n")).unwrap_err();
    assert!(e.starts_with("4:9: "), "{e}");
    // Only the item that is too deep is lost.
    let text = format!("fn f() {{\n    let x = {long};\n}}\n\nfn g() {{\n}}\n");
    let built = tree::build(&parser::parse(&text), &text);
    let kinds: Vec<Kind> = built.root.list(f::FILE_ITEMS).iter().map(|n| n.kind).collect();
    assert_eq!(kinds, [Kind::Error, Kind::Fn]);
}

/// Bracket depth never stops a canonical program from being read back: no node writes two
/// brackets around its children, so brackets nest no deeper than the tree.
#[test]
fn printing_nests_brackets_no_deeper_than_the_tree() {
    for shape in SHAPES {
        let t = module(&program(shape, deepest(shape))).unwrap();
        let mut depth = 0i32;
        let printed = print::print(&t);
        let most = printed.chars().map(|c| { depth += "([{".contains(c) as i32 - ")]}".contains(c) as i32; depth }).max().unwrap();
        assert!(most as usize <= t.depth(), "{shape}: brackets {most}, tree {}", t.depth());
    }
}

#[test]
fn decoders_reject_trees_that_are_too_deep() {
    on_small_stack(|| {
        let mut name = Node::new(Kind::Name);
        name.set(f::NAME_NAME, Value::Text("a".into()));
        let nest = |n: usize| (0..n).fold(json::encode_node(&name).unwrap(), |t, _| format!(r#"{{"kind":"unary","op":"neg","operand":{t}}}"#));
        assert!(json::decode_node(&nest(MAX_DEPTH - 1)).is_ok());
        assert!(json::decode_node(&nest(MAX_DEPTH)).unwrap_err().message.contains("REP-20"));
        assert!(json::decode_node(&nest(10_000)).unwrap_err().message.contains("REP-20"));
        // A tree that is too deep can be built, dropped and rejected without recursion.
        let deep = (0..200_000).fold(name.clone(), |t, _| {
            let mut n = Node::new(Kind::Unary);
            n.set(f::UNARY_OPERAND, Value::Node(Box::new(t)));
            n
        });
        assert!(deep.validate().unwrap_err().contains("REP-20"));
        assert!(json::encode(&deep).is_err() && bin::encode(&deep).is_err());
    });
}

/// So do the checks, edits and repairs, with programs that are at the limit and damaged ones.
#[test]
fn checks_and_repairs_work_at_the_limit_on_a_small_stack() {
    for shape in SHAPES {
        let n = deepest(shape);
        let text = program(shape, n);
        on_small_stack(|| {
            let checked = check("m", &text);
            assert!(!checked.tree.has_errors(), "{shape}");
            let file = checked.tree;
            names::uses(&file.list(f::FILE_ITEMS)[0], None);
            let decl = edit::Edit { op: edit::Op::ReplaceDecl, target: "m.f".into(), node: String::new(), text: text.trim_end().to_string() };
            let done = edit::apply("m", &file, &[decl]).unwrap_or_else(|r| panic!("{shape}: {}", r[0].1));
            assert_eq!(done.file.difference(&file), None, "{shape}");
            // Without its last bracket, and with one more level than allowed.
            let cut = text.rfind([')', ']', '}']).unwrap();
            for broken in [format!("{}{}", &text[..cut], &text[cut + 1..]), program(shape, n + 1), program(shape, 3 * n)] {
                let c = check("m", &broken);
                assert!(!c.diagnostics.is_empty(), "{shape}");
                repair("m", &broken);
            }
        });
    }
}
