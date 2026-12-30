//! The laws of the representation (REP-19) and of canonical form (CAN-1), checked on every source
//! in the specification, on reformatted copies of them, and on generated trees.

mod common;

use opoka_syntax::{parser, print, tree};
use opoka_tree::{field as f, FieldType, Kind, Node, Value};
use common::{parsing_sources, repo_root, Rng};

/// Parses and builds a module, requiring no errors, no build issues and a valid tree.
fn module(text: &str) -> Result<Node, String> {
    let parsed = parser::parse(text);
    if let Some(e) = parsed.first_error() {
        return Err(e);
    }
    let built = tree::build(&parsed, text);
    if let Some(i) = built.issues.first() {
        return Err(format!("{}:{}: {} ({})", i.line, i.col, i.message, i.rule));
    }
    built.root.validate()?;
    Ok(built.root)
}

fn difference(a: &Node, b: &Node) -> Option<String> {
    a.difference(b)
}

fn first_line_difference(a: &str, b: &str) -> String {
    for (i, (x, y)) in a.lines().zip(b.lines()).enumerate() {
        if x != y {
            return format!("line {}:\n  - {x}\n  + {y}", i + 1);
        }
    }
    format!("lengths differ: {} vs {} lines", a.lines().count(), b.lines().count())
}

fn strip_trivia(n: &mut Node) {
    n.trivia = Default::default();
    for v in &mut n.fields {
        match v {
            Value::Node(c) => strip_trivia(c),
            Value::List(items) => items.iter_mut().for_each(strip_trivia),
            _ => {}
        }
    }
}

/// Checks `parse(print(t)) == t` and that printing is a fixed point, for one tree.
fn check_round_trip(name: &str, t: &Node, failures: &mut Vec<String>) {
    let printed = print::print(t);
    match module(&printed) {
        Err(e) => failures.push(format!("{name}: the printed text does not parse: {e}\n{printed}")),
        Ok(back) => {
            if let Some(d) = difference(t, &back) {
                failures.push(format!("{name}: printing and parsing changes the tree at {d}\n{printed}"));
            } else if print::print(&back) != printed {
                failures.push(format!("{name}: printing is not a fixed point"));
            }
        }
    }
}

#[test]
fn every_source_builds_a_valid_tree_and_survives_printing() {
    let sources = parsing_sources();
    assert!(sources.len() >= 72, "expected the 9 example files and 63 chapter examples");
    let mut failures = Vec::new();
    for (name, text) in &sources {
        match module(text) {
            Err(e) => failures.push(format!("{name}: {e}")),
            Ok(t) => check_round_trip(name, &t, &mut failures),
        }
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n\n"));
}

#[test]
fn the_example_files_are_in_canonical_form() {
    let mut failures = Vec::new();
    let dir = repo_root().join("specification/examples");
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    for path in files.iter().filter(|p| p.extension().is_some_and(|e| e == "op")) {
        let text = std::fs::read_to_string(path).unwrap();
        let printed = print::print(&module(&text).unwrap());
        if printed != text {
            failures.push(format!("{}: {}", path.display(), first_line_difference(&text, &printed)));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_chapter_examples_are_in_canonical_form() {
    let mut failures = Vec::new();
    for (name, text) in parsing_sources().iter().filter(|(n, _)| n.contains(".md:")) {
        let printed = print::print(&module(text).unwrap());
        if &printed != text {
            failures.push(format!("{name}: {}", first_line_difference(text, &printed)));
        }
    }
    assert!(failures.is_empty(), "{} not canonical:\n{}", failures.len(), failures.join("\n"));
}

/// The text with every gap between tokens replaced by `gap`, comments removed and f-strings
/// kept as written.
fn regap(text: &str, gap: &str) -> String {
    let parsed = parser::parse(text);
    let kind = |t: &opoka_syntax::lexer::Token| opoka_syntax::generated::TERMINALS[t.kind as usize];
    let mut out = String::new();
    let mut in_fstring = false;
    let mut prev_end: Option<usize> = None;
    for t in &parsed.tokens {
        if kind(t) == "EOF" {
            break;
        }
        if let Some(e) = prev_end {
            out.push_str(if in_fstring { &text[e..t.start] } else { gap });
        }
        out.push_str(&text[t.start..t.end]);
        match kind(t) {
            "FSTRING_START" => in_fstring = true,
            "FSTRING_END" => in_fstring = false,
            _ => {}
        }
        prev_end = Some(t.end);
    }
    out
}

#[test]
fn layout_does_not_change_the_canonical_text() {
    let mut failures = Vec::new();
    for (name, text) in &parsing_sources() {
        let mut t = module(text).unwrap();
        strip_trivia(&mut t);
        let want = print::print(&t);
        for gap in [" ", "\n"] {
            let moved = regap(text, gap);
            match module(&moved) {
                Err(e) => failures.push(format!("{name} with gaps {gap:?}: {e}")),
                Ok(u) => {
                    let got = print::print(&u);
                    if got != want {
                        failures.push(format!("{name} with gaps {gap:?}: {}", first_line_difference(&want, &got)));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// ---- generated trees ----

fn word(kind: Kind, field: usize, w: &str) -> Value {
    match kind.info().fields[field].ty {
        FieldType::Word(words) => Value::Word(words.iter().position(|x| *x == w).unwrap() as u8),
        _ => unreachable!(),
    }
}

fn node(kind: Kind, fields: Vec<(usize, Value)>) -> Node {
    let mut n = Node::new(kind);
    for (i, v) in fields {
        n.set(i, v);
    }
    n
}

fn txt(s: &str) -> Value {
    Value::Text(s.to_string())
}

fn one(n: Node) -> Value {
    Value::Node(Box::new(n))
}

fn leaf(r: &mut Rng) -> Node {
    match r.below(6) {
        0 => node(Kind::LitInt, vec![(f::LIT_INT_VALUE, txt(r.pick(&["1", "0x1f", "7_u8"])))]),
        1 => node(Kind::LitFloat, vec![(f::LIT_FLOAT_VALUE, txt("2.5e3"))]),
        2 => node(Kind::LitStr, vec![(f::LIT_STR_VALUE, txt("\"s\""))]),
        3 => node(Kind::LitBool, vec![(f::LIT_BOOL_VALUE, Value::Flag(r.below(2) == 0))]),
        _ => node(Kind::Name, vec![(f::NAME_NAME, txt(r.pick(&["a", "b", "self"])))]),
    }
}

fn ctl(r: &mut Rng, d: u32) -> Node {
    match r.below(4) {
        0 => node(Kind::CtlFail, vec![(f::CTL_FAIL_VALUE, one(expr(r, d)))]),
        1 => node(Kind::CtlReturn, if r.below(2) == 0 { vec![] } else { vec![(f::CTL_RETURN_VALUE, one(expr(r, d)))] }),
        2 => node(Kind::CtlBreak, vec![(f::CTL_BREAK_LABEL, txt("outer"))]),
        _ => node(Kind::CtlContinue, vec![]),
    }
}

fn args(r: &mut Rng, d: u32, min: usize) -> Value {
    let n = min + r.below(3);
    Value::List(
        (0..n)
            .map(|_| {
                let mut a = node(Kind::Arg, vec![(f::ARG_VALUE, one(expr(r, d)))]);
                if r.below(4) == 0 {
                    a.set(f::ARG_NAME, txt("n"));
                }
                a
            })
            .collect(),
    )
}

const UNARY: [&str; 8] = ["neg", "bitnot", "deref", "ref", "ref_mut", "try", "await", "not"];
const BINARY: [&str; 20] = [
    "mul", "div", "rem", "add", "sub", "bitand", "bitor", "bitxor", "shl", "shr", "eq", "ne", "lt", "le", "gt", "ge", "range",
    "range_incl", "and", "or",
];

fn expr(r: &mut Rng, d: u32) -> Node {
    if d == 0 {
        return leaf(r);
    }
    let d = d - 1;
    match r.below(14) {
        0 | 1 => node(
            Kind::Unary,
            vec![(f::UNARY_OP, word(Kind::Unary, f::UNARY_OP, r.pick(&UNARY))), (f::UNARY_OPERAND, one(expr(r, d)))],
        ),
        2..=4 => node(
            Kind::Binary,
            vec![
                (f::BINARY_OP, word(Kind::Binary, f::BINARY_OP, r.pick(&BINARY))),
                (f::BINARY_LHS, one(expr(r, d))),
                (f::BINARY_RHS, one(expr(r, d))),
            ],
        ),
        5 => node(
            Kind::Cond,
            vec![(f::COND_TEST, one(expr(r, d))), (f::COND_THEN, one(expr(r, d))), (f::COND_ELSE, one(expr(r, d)))],
        ),
        6 => {
            let rhs = if r.below(2) == 0 { ctl(r, d) } else { expr(r, d) };
            node(Kind::Orelse, vec![(f::ORELSE_VALUE, one(expr(r, d))), (f::ORELSE_RHS, one(rhs))])
        }
        7 => {
            let handler = match r.below(3) {
                0 => ctl(r, d),
                1 => node(Kind::Block, vec![]),
                _ => expr(r, d),
            };
            node(
                Kind::Catch,
                vec![
                    (f::CATCH_VALUE, one(expr(r, d))),
                    (f::CATCH_BINDER, txt(r.pick(&["e", "_"]))),
                    (f::CATCH_HANDLER, one(handler)),
                ],
            )
        }
        8 => node(Kind::Call, vec![(f::CALL_CALLEE, one(expr(r, d))), (f::CALL_ARGS, args(r, d, 0))]),
        9 => node(Kind::Dot, vec![(f::DOT_BASE, one(expr(r, d))), (f::DOT_MEMBER, txt(r.pick(&["f", "0"])))]),
        10 => node(Kind::Index, vec![(f::INDEX_BASE, one(expr(r, d))), (f::INDEX_ARGS, args(r, d, 1))]),
        11 => {
            let kind = if r.below(2) == 0 { Kind::Tuple } else { Kind::Array };
            let field = if kind == Kind::Tuple { f::TUPLE_ELEMS } else { f::ARRAY_ELEMS };
            let n = r.below(4);
            node(kind, vec![(field, Value::List((0..n).map(|_| expr(r, d)).collect()))])
        }
        12 => {
            let body = node(
                Kind::Block,
                vec![(f::BLOCK_STMTS, Value::List(vec![node(Kind::ExprStmt, vec![(f::EXPR_STMT_EXPR, one(expr(r, d)))])]))],
            );
            node(Kind::Closure, vec![(f::CLOSURE_BODY, one(body))])
        }
        _ => node(Kind::ArrayRepeat, vec![(f::ARRAY_REPEAT_VALUE, one(expr(r, d))), (f::ARRAY_REPEAT_LEN, one(expr(r, d)))]),
    }
}

fn pattern(r: &mut Rng, d: u32) -> Node {
    let path = |r: &mut Rng| Value::Texts(if r.below(2) == 0 { vec!["A".into()] } else { vec!["E".into(), "a".into()] });
    if d == 0 {
        return match r.below(5) {
            0 => node(Kind::PatWild, vec![]),
            1 => node(Kind::PatBind, vec![(f::PAT_BIND_NAME, txt("x"))]),
            2 => node(Kind::PatLit, vec![(f::PAT_LIT_VALUE, txt(r.pick(&["1", "-1", "'c'", "\"s\"", "true"])))]),
            3 => node(
                Kind::PatRange,
                vec![(f::PAT_RANGE_LO, txt("-2")), (f::PAT_RANGE_INCLUSIVE, Value::Flag(r.below(2) == 0)), (f::PAT_RANGE_HI, txt("9"))],
            ),
            _ => node(Kind::PatPath, vec![(f::PAT_PATH_PATH, Value::Texts(vec!["E".into(), "b".into()]))]),
        };
    }
    let d = d - 1;
    match r.below(3) {
        0 => {
            let n = 2 + r.below(2);
            node(Kind::PatOr, vec![(f::PAT_OR_ALTS, Value::List((0..n).map(|_| pattern(r, d)).collect()))])
        }
        1 => {
            let n = r.below(4);
            node(Kind::PatTuple, vec![(f::PAT_TUPLE_ELEMS, Value::List((0..n).map(|_| pattern(r, d)).collect()))])
        }
        _ => {
            let n = r.below(4);
            let subs = (0..n)
                .map(|_| match r.below(4) {
                    0 => node(Kind::PatRest, vec![]),
                    1 => node(Kind::PatField, vec![(f::PAT_FIELD_NAME, txt("k")), (f::PAT_FIELD_VALUE, one(pattern(r, d)))]),
                    _ => pattern(r, d),
                })
                .collect();
            node(Kind::PatCtor, vec![(f::PAT_CTOR_PATH, path(r)), (f::PAT_CTOR_SUBS, Value::List(subs))])
        }
    }
}

fn path_type(r: &mut Rng, d: u32) -> Node {
    let n = 1 + r.below(2);
    let segments = (0..n)
        .map(|_| {
            let name = r.pick(&["T", "core", "Self"]);
            let mut s = node(Kind::Segment, vec![(f::SEGMENT_NAME, txt(name))]);
            // `Self` takes no arguments (`type_segment`).
            if d > 0 && name != "Self" && r.below(3) == 0 {
                let k = 1 + r.below(2);
                let list = (0..k)
                    .map(|_| match r.below(4) {
                        0 => node(Kind::TypeArgInt, vec![(f::TYPE_ARG_INT_VALUE, txt("3"))]),
                        1 => node(Kind::TypeArgExpr, vec![(f::TYPE_ARG_EXPR_EXPR, one(expr(r, 1)))]),
                        _ => ty(r, d - 1),
                    })
                    .collect();
                s.set(f::SEGMENT_ARGS, Value::List(list));
            }
            s
        })
        .collect();
    node(Kind::TypePath, vec![(f::TYPE_PATH_SEGMENTS, Value::List(segments))])
}

/// An `effects` clause in canonical order, never the default `[trap]`.
fn effects(r: &mut Rng) -> Node {
    let names: Vec<String> = match r.below(3) {
        0 => vec![],
        1 => vec!["alloc".into(), "trap".into()],
        _ => vec!["io".into()],
    };
    node(Kind::Effects, vec![(f::EFFECTS_NAMES, Value::Texts(names))])
}

fn bound(r: &mut Rng, d: u32) -> Node {
    let mut b = node(Kind::Bound, vec![(f::BOUND_PATH, one(path_type(r, d)))]);
    if r.below(2) == 0 {
        let k = r.below(3);
        let mut sig = node(Kind::BoundSig, vec![(f::BOUND_SIG_PARAMS, Value::List((0..k).map(|_| ty(r, d)).collect()))]);
        if r.below(2) == 0 {
            sig.set(f::BOUND_SIG_EFFECTS, one(effects(r)));
        }
        if r.below(2) == 0 {
            sig.set(f::BOUND_SIG_RET, one(path_type(r, d)));
        }
        b.set(f::BOUND_SIG, one(sig));
    }
    b
}

fn ty(r: &mut Rng, d: u32) -> Node {
    if d == 0 {
        return if r.below(4) == 0 { node(Kind::TypeNever, vec![]) } else { path_type(r, 0) };
    }
    let d = d - 1;
    match r.below(9) {
        0 => node(Kind::TypeRef, vec![(f::TYPE_REF_MUT, Value::Flag(r.below(2) == 0)), (f::TYPE_REF_INNER, one(ty(r, d)))]),
        1 => node(Kind::TypeStatic, vec![(f::TYPE_STATIC_INNER, one(ty(r, d)))]),
        2 => {
            let k = 1 + r.below(2);
            node(Kind::TypeDyn, vec![(f::TYPE_DYN_BOUNDS, Value::List((0..k).map(|_| bound(r, d)).collect()))])
        }
        3 => {
            let k = r.below(3);
            let mut t = node(Kind::TypeFn, vec![(f::TYPE_FN_PARAMS, Value::List((0..k).map(|_| ty(r, d)).collect()))]);
            if r.below(2) == 0 {
                t.set(f::TYPE_FN_FAILS, one(path_type(r, 0)));
            }
            if r.below(2) == 0 {
                t.set(f::TYPE_FN_EFFECTS, one(effects(r)));
            }
            if r.below(2) == 0 {
                t.set(f::TYPE_FN_RET, one(ty(r, d)));
            }
            t
        }
        4 => {
            let mut t = node(Kind::TypeExternFn, vec![(f::TYPE_EXTERN_FN_ABI, txt("\"c\"")), (f::TYPE_EXTERN_FN_PARAMS, Value::List(vec![ty(r, d)]))]);
            if r.below(2) == 0 {
                t.set(f::TYPE_EXTERN_FN_EFFECTS, one(effects(r)));
            }
            t
        }
        5 => {
            let k = r.below(4);
            node(Kind::TypeTuple, vec![(f::TYPE_TUPLE_ELEMS, Value::List((0..k).map(|_| ty(r, d)).collect()))])
        }
        6 => {
            let len = match r.below(3) {
                0 => node(Kind::LenInt, vec![(f::LEN_INT_VALUE, txt("16"))]),
                1 => node(Kind::LenPath, vec![(f::LEN_PATH_PATH, Value::Texts(vec!["m".into(), "N".into()]))]),
                _ => node(Kind::LenExpr, vec![(f::LEN_EXPR_EXPR, one(expr(r, 1)))]),
            };
            node(Kind::TypeArray, vec![(f::TYPE_ARRAY_ELEM, one(ty(r, d))), (f::TYPE_ARRAY_LEN, one(len))])
        }
        _ => path_type(r, d + 1),
    }
}

/// `fn f() { let PATTERN: TYPE = EXPR; }` as a module.
fn wrap(pattern: Node, ty: Option<Node>, init: Node) -> Node {
    let mut l = node(Kind::Let, vec![(f::LET_PATTERN, one(pattern)), (f::LET_INIT, one(init))]);
    if let Some(t) = ty {
        l.set(f::LET_TYPE, one(t));
    }
    let body = node(Kind::Block, vec![(f::BLOCK_STMTS, Value::List(vec![l]))]);
    let func = node(Kind::Fn, vec![(f::FN_NAME, txt("f")), (f::FN_BODY, one(body))]);
    node(Kind::File, vec![(f::FILE_ITEMS, Value::List(vec![func]))])
}

#[test]
fn generated_trees_survive_printing() {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let mut failures = Vec::new();
    for i in 0..9000 {
        let bind = node(Kind::PatBind, vec![(f::PAT_BIND_NAME, txt("x"))]);
        let t = match i % 3 {
            0 => wrap(bind, None, expr(&mut r, 4)),
            1 => wrap(pattern(&mut r, 3), None, leaf(&mut r)),
            _ => wrap(bind, Some(ty(&mut r, 3)), leaf(&mut r)),
        };
        t.validate().unwrap();
        check_round_trip(&format!("generated tree {i}"), &t, &mut failures);
        if failures.len() > 5 {
            break;
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

// ---- targeted cases ----

fn canonical(text: &str) -> String {
    let t = module(text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let printed = print::print(&t);
    let mut failures = Vec::new();
    check_round_trip("case", &t, &mut failures);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    printed
}

#[test]
fn parentheses_are_exactly_those_the_grammar_needs() {
    let cases = [
        ("fn f() { let x = ((a + b)) * c; }", "let x = (a + b) * c;"),
        ("fn f() { let x = a + (b * c); }", "let x = a + b * c;"),
        ("fn f() { let x = (a & b) == c; }", "let x = (a & b) == c;"),
        ("fn f() { let x = not (a == b); }", "let x = not (a == b);"),
        ("fn f() { let x = (a and b) or c; }", "let x = (a and b) or c;"),
        ("fn f() { let x = a and (b and c); }", "let x = a and (b and c);"),
        ("fn f() { let x = (a << 2) << 3; }", "let x = (a << 2) << 3;"),
        ("fn f() { let x = - -a; }", "let x = - -a;"),
        ("fn f() { let x = & &a; }", "let x = & &a;"),
        ("fn f() { let x = (*p).f; }", "let x = (*p).f;"),
        ("fn f() { let x = (1).0; }", "let x = (1).0;"),
        ("fn f() { let x = a ? b : (c ? d : e); }", "let x = a ? b : (c ? d : e);"),
        ("fn f() { for i in (0)..(n + 1) { } }", "for i in 0..n + 1 {"),
        ("fn f() { let y: & &u8 = x; }", "let y: & &u8 = x;"),
        ("fn f() { match v { (A | B) | C => {} } }", "(A | B) | C => {"),
    ];
    for (src, want) in cases {
        let got = canonical(src);
        assert!(got.contains(want), "{src}\nwant a line containing: {want}\ngot:\n{got}");
    }
}

#[test]
fn canonical_lexemes_and_order() {
    let got = canonical("use b.c;\nfn f() effects [trap, alloc] { let x = 0xFF + 1.5E+3; }\nuse a.d;\n");
    assert_eq!(got, "use a.d;\nuse b.c;\n\nfn f() effects [alloc, trap] {\n    let x = 0xff + 1.5e3;\n}\n");
    // `effects [trap]` is the default and is omitted, except on a closure (EFF-4, EFF-9).
    let got = canonical("fn f() effects [trap] { let g = fn () effects [trap] {\n}; }");
    assert!(got.starts_with("fn f() {\n    let g = fn () effects [trap] {"), "{got}");
    let got = canonical("fn f[effect B, effect A](g: fn() effects [A, io, B]) effects [A, B, alloc] {}");
    assert!(got.contains("(g: fn() effects [io, B, A]) effects [alloc, B, A] {"), "{got}");
}

#[test]
fn comments_stay_where_they_are_written() {
    let src = "\
//! Module docs.

/// Doc of f.
@inline
fn f(
    a: i32, // first
    // before b
    b: i32,
) {
    let x = 1; // trailing

    // leads y
    let y = 2;
    if x {
        g();
    } // after then
    else {
        // only comment
    }
    // end of body
}

// end of module
";
    let got = canonical(src);
    let want = "\
//! Module docs.

/// Doc of f.
@inline
fn f(
    a: i32, // first
    // before b
    b: i32,
) {
    let x = 1; // trailing

    // leads y
    let y = 2;
    if x {
        g();
    } // after then
    else {
        // only comment
    }
    // end of body
}

// end of module
";
    assert_eq!(got, want);
}

#[test]
fn comments_inside_expressions_move_before_their_statement() {
    let got = canonical("fn f() {\n    let x = a + // why\n        b;\n}\n");
    assert_eq!(got, "fn f() {\n    // why\n    let x = a + b;\n}\n");
}

#[test]
fn long_signatures_and_calls_break_at_their_outermost_list() {
    let got = canonical(
        "pub fn apply_all[F: FnMut(i32) -> i32](values: SpanMut[i32], callback: &mut F, extra: u64) effects [alloc] -> bool {}",
    );
    assert_eq!(
        got,
        "pub fn apply_all[F: FnMut(i32) -> i32](\n    values: SpanMut[i32],\n    callback: &mut F,\n    extra: u64,\n) effects [alloc] -> bool {\n}\n"
    );
    let got = canonical("fn f() { s.spawn(fn [a, b] () { g(); }); }");
    assert!(got.contains("    s.spawn(fn [a, b] () {\n        g();\n    });\n"), "{got}");
    let long = "fn f() { let outcome: Result[Config, ConfigError] = Result.catching(fn [text] () fails ConfigError -> Config { g(); }); }";
    let got = canonical(long);
    assert!(got.contains("Result.catching(\n        fn [text] () fails ConfigError -> Config {\n            g();\n        },\n    );"), "{got}");
}

#[test]
fn contracts_and_long_safety_clauses_go_on_their_own_lines() {
    let got = canonical("fn f(x: i32) -> i32 requires x > 0 ensures result > 0 { return x; }");
    assert_eq!(got, "fn f(x: i32) -> i32\n    requires x > 0\n    ensures result > 0\n{\n    return x;\n}\n");
    let reason = "\"the caller guarantees that the address names a mapped register block that nothing else uses\"";
    let got = canonical(&format!("unsafe fn at(base: usize) -> Uart safety {reason} {{ }}"));
    assert_eq!(got, format!("unsafe fn at(base: usize) -> Uart\n    safety {reason}\n{{\n}}\n"));
}

#[test]
fn comments_attach_to_the_nodes_the_rules_name() {
    let t = module(
        "//! docs\n// leads f\nfn f(a: i32) {\n    g(); // after g\n    let h = fn () {\n    }; // after h\n    // ends the body\n} // after f\n// ends the module\n",
    )
    .unwrap();
    assert_eq!(t.trivia.leading, ["//! docs"]);
    assert_eq!(t.trivia.end, ["// ends the module"]);
    let func = &t.list(f::FILE_ITEMS)[0];
    assert_eq!(func.trivia.leading, ["// leads f"]);
    // The outermost node that ends before the comment takes it: the function, not its body.
    assert_eq!(func.trivia.trailing.as_deref(), Some("// after f"));
    let body = func.node(f::FN_BODY).unwrap();
    assert_eq!(body.trivia.end, ["// ends the body"]);
    let stmts = body.list(f::BLOCK_STMTS);
    assert_eq!(stmts[0].trivia.trailing.as_deref(), Some("// after g"));
    // The `let`, not the closure's body, though both end on the line.
    assert_eq!(stmts[1].trivia.trailing.as_deref(), Some("// after h"));
    // Comments are normalised: one space after the marker, unless more slashes follow.
    let t = module("//x\n////y\nfn f() {\n}\n").unwrap();
    assert_eq!(t.list(f::FILE_ITEMS)[0].trivia.leading, ["// x", "////y"]);
}

// ---- generated comments ----

struct Commenter {
    rng: Rng,
    count: usize,
}

impl Commenter {
    fn comment(&mut self) -> String {
        self.count += 1;
        format!("// c{}", self.count)
    }
    /// Random leading and trailing comments and a blank-line flag.
    fn decorate(&mut self, n: &mut Node, can_blank: bool) {
        if self.rng.below(4) == 0 {
            let c = self.comment();
            n.trivia.leading.push(c);
        }
        if self.rng.below(4) == 0 {
            n.trivia.trailing = Some(self.comment());
        }
        if can_blank && self.rng.below(4) == 0 {
            n.trivia.blank_before = true;
        }
    }
    fn block(&mut self, d: u32) -> Node {
        let k = self.rng.below(4);
        let stmts: Vec<Node> = (0..k)
            .map(|i| {
                let mut s = self.stmt(d);
                self.decorate(&mut s, i > 0);
                s
            })
            .collect();
        let mut b = node(Kind::Block, vec![(f::BLOCK_STMTS, Value::List(stmts))]);
        if self.rng.below(3) == 0 {
            let c = self.comment();
            b.trivia.end.push(c);
        }
        b
    }
    fn call(&mut self, d: u32) -> Node {
        let k = self.rng.below(3);
        let args: Vec<Node> = (0..k)
            .map(|i| {
                let value = if d > 0 && self.rng.below(3) == 0 {
                    node(Kind::Closure, vec![(f::CLOSURE_BODY, one(self.block(d - 1)))])
                } else {
                    leaf(&mut self.rng)
                };
                let mut a = node(Kind::Arg, vec![(f::ARG_VALUE, one(value))]);
                self.decorate(&mut a, i > 0);
                a
            })
            .collect();
        node(Kind::Call, vec![(f::CALL_CALLEE, one(node(Kind::Name, vec![(f::NAME_NAME, txt("g"))]))), (f::CALL_ARGS, Value::List(args))])
    }
    fn stmt(&mut self, d: u32) -> Node {
        let cond = || node(Kind::Name, vec![(f::NAME_NAME, txt("c"))]);
        match if d == 0 { 0 } else { self.rng.below(5) } {
            0 => node(Kind::ExprStmt, vec![(f::EXPR_STMT_EXPR, one(self.call(d)))]),
            1 => {
                let bind = node(Kind::PatBind, vec![(f::PAT_BIND_NAME, txt("x"))]);
                node(Kind::Let, vec![(f::LET_PATTERN, one(bind)), (f::LET_INIT, one(self.call(d)))])
            }
            2 => {
                let mut then = self.block(d - 1);
                self.decorate(&mut then, false);
                let mut n = node(Kind::If, vec![(f::IF_COND, one(cond())), (f::IF_THEN, one(then))]);
                if self.rng.below(2) == 0 {
                    let mut other = self.block(d - 1);
                    self.decorate(&mut other, false);
                    n.set(f::IF_ELSE, one(other));
                }
                n
            }
            3 => {
                let k = self.rng.below(3);
                let arms: Vec<Node> = (0..k)
                    .map(|i| {
                        let body = if self.rng.below(2) == 0 { self.block(d - 1) } else { leaf(&mut self.rng) };
                        let mut a = node(Kind::Arm, vec![(f::ARM_PATTERN, one(node(Kind::PatWild, vec![]))), (f::ARM_BODY, one(body))]);
                        self.decorate(&mut a, i > 0);
                        a
                    })
                    .collect();
                let mut m = node(Kind::Match, vec![(f::MATCH_SCRUTINEE, one(cond())), (f::MATCH_ARMS, Value::List(arms))]);
                if self.rng.below(3) == 0 {
                    let c = self.comment();
                    m.trivia.end.push(c);
                }
                m
            }
            _ => node(Kind::While, vec![(f::WHILE_COND, one(cond())), (f::WHILE_BODY, one(self.block(d - 1)))]),
        }
    }
}

fn comment_texts(n: &Node, out: &mut Vec<String>) {
    out.extend(n.trivia.leading.iter().cloned());
    out.extend(n.trivia.trailing.iter().cloned());
    out.extend(n.trivia.end.iter().cloned());
    for v in &n.fields {
        match v {
            Value::Node(c) => comment_texts(c, out),
            Value::List(items) => items.iter().for_each(|c| comment_texts(c, out)),
            _ => {}
        }
    }
}

/// Comments placed anywhere the tree allows survive printing: none is lost or duplicated, and
/// after one print and parse the tree is canonical.
#[test]
fn generated_comments_survive_printing() {
    let mut g = Commenter { rng: Rng(0x2545_f491_4f6c_dd1d), count: 0 };
    let mut failures = Vec::new();
    for i in 0..3000 {
        let body = g.block(3);
        let func = node(Kind::Fn, vec![(f::FN_NAME, txt("f")), (f::FN_BODY, one(body))]);
        let t = node(Kind::File, vec![(f::FILE_ITEMS, Value::List(vec![func]))]);
        let printed = print::print(&t);
        let back = match module(&printed) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("tree {i}: the printed text does not parse: {e}\n{printed}"));
                break;
            }
        };
        let (mut want, mut got) = (Vec::new(), Vec::new());
        comment_texts(&t, &mut want);
        comment_texts(&back, &mut got);
        want.sort();
        got.sort();
        if want != got {
            failures.push(format!("tree {i}: comments changed from {want:?} to {got:?}\n{printed}"));
            break;
        }
        check_round_trip(&format!("tree {i}"), &back, &mut failures);
        if !failures.is_empty() {
            break;
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn doc_comments_must_document_something() {
    // Before the first item `//!` documents the module; anywhere else it is an error (LEX-5).
    // Without this check, sorting the `use` items could turn it into module documentation.
    let e = module("//! docs\nfn f() {\n}\n\n//! more\nuse a.b;\n").unwrap_err();
    assert!(e.starts_with("5:1: ") && e.contains("(LEX-5)"), "{e}");
    let ok = [
        "/// f\nfn f() {\n}\n",
        "@inline\n/// f\nfn f() {\n}\n",
        "struct S {\n    /// x\n    x: u8,\n}\n",
        "enum E {\n    /// a\n    a,\n}\n",
        "trait T {\n    /// f\n    fn f();\n}\n",
        "fn f() {\n    //// not a doc comment\n    g();\n}\n",
    ];
    for text in ok {
        canonical(text);
    }
    let bad = [
        ("struct S {\n    x: u8, /// x\n}\n", "2:12: "),
        ("fn f() {\n    /// g\n    g();\n}\n", "2:5: "),
        ("fn f() {\n    /// nothing\n}\n", "2:5: "),
        ("fn f() {\n}\n/// nothing\n", "3:1: "),
        ("fn f(/// a\n    a: u8) {\n}\n", "1:6: "),
    ];
    for (text, at) in bad {
        let e = module(text).unwrap_err();
        assert!(e.starts_with(at) && e.contains("(LEX-5)"), "{text}\n{e}");
    }
}
