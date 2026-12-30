//! What may be written in a shorter way, and has one canonical form (CAN-8).

use opoka_syntax::{module, print::print};

#[test]
fn jumps_in_arms_get_their_blocks() {
    let short = "fn f(x: Option[u32]) fails u32 -> u32 {\n    for i in 0..3 {\n        match x {\n            Option.some(1) => fail 7,\n            Option.some(2) => break,\n            Option.some(3) => continue,\n            Option.some(n) => return n,\n            Option.none => return x orelse 0,\n        }\n    }\n    return 0;\n}\n";
    let long = print(&module(short).unwrap());
    for jump in ["fail 7;", "break;", "continue;", "return n;", "return x orelse 0;"] {
        assert!(long.contains(&format!("=> {{\n                {jump}\n            }}\n")), "{long}");
    }
    assert_eq!(print(&module(&long).unwrap()), long);
}

#[test]
fn prefix_operators_in_interpolations_need_no_parentheses() {
    let text = "fn f(x: &u32, n: u32) effects [io] {\n    g(f\"{(*x)} {*x:04} {-(1)} {(1 + 2)} {n > 1 ? \"a\" : \"b\"} {not (n > 1):>5}\");\n}\n";
    let printed = print(&module(text).unwrap());
    assert!(printed.contains("f\"{*x} {*x:04} {-1} {1 + 2} {n > 1 ? \"a\" : \"b\"}"), "{printed}");
    assert_eq!(print(&module(&printed).unwrap()), printed);
}

#[test]
fn assignments_in_arms_get_their_blocks_and_commas_are_put_right() {
    let short = "fn f(x: Option[u32]) -> u32 {\n    var n: u32 = 0;\n    match x {\n        Option.some(1) => n = 3,\n        Option.some(m) => n += m,\n        Option.none => { n = 9; },\n    }\n    match n {\n        0 => stop(),\n        1 => {}\n        _ => go()\n    }\n    match n { 0 => {}, _ => n = 1 }\n    match n { }\n    return n;\n}\n";
    let long = print(&module(short).unwrap());
    for line in ["=> {\n            n = 3;\n        }\n", "=> {\n            n += m;\n        }\n", "=> {\n            n = 9;\n        }\n        }", "        _ => go(),\n    }", "=> {\n            n = 1;\n        }\n"] {
        assert!(long.contains(&line.replace("        }\n        }", "        }\n    }")), "{line}: {long}");
    }
    assert_eq!(print(&module(&long).unwrap()), long);
}

#[test]
fn a_handler_with_a_block_may_have_an_arrow() {
    let long = "fn f() {\n    g() catch e {\n        return;\n    };\n}\n";
    assert_eq!(print(&module(&long.replace("catch e {", "catch e => {")).unwrap()), long);
}

#[test]
fn special_words_are_names_where_their_construct_cannot_stand() {
    let text = "struct Step {\n    requires: Vec[u32],\n    internal: bool,\n    label: str,\n}\n\nfn f(s: &Step, never: u32, todo: u32) -> u32 {\n    let label: u32 = s.requires.len();\n    var fails: u32 = label;\n    fails = fails + never;\n    label outer for safety in 0..label {\n        if s.internal {\n            break outer;\n        }\n        fails += safety;\n    }\n    return fails - label - todo;\n}\n";
    assert_eq!(print(&module(text).unwrap()), text);
}

#[test]
fn conversions_with_as_are_calls_of_from() {
    let short = "fn f(x: u32, p: &u8) -> u64 {\n    let y: u64 = x as u64 + 1;\n    let z: u64 = -(x as i64) as u64 * (x + 1) as u64;\n    if x as u64 < y and *p as u32 as u64 == z {\n        return y << x as u64;\n    }\n    return g(x as usize, a: 'a' as u32);\n}\n";
    let long = "fn f(x: u32, p: &u8) -> u64 {\n    let y: u64 = u64.from(x) + 1;\n    let z: u64 = u64.from(-i64.from(x)) * u64.from(x + 1);\n    if u64.from(x) < y and u64.from(u32.from(*p)) == z {\n        return y << u64.from(x);\n    }\n    return g(usize.from(x), a: u32.from('a'));\n}\n";
    assert_eq!(print(&module(short).unwrap()), long);
    assert!(module(&short.replace("as usize", "as Size")).is_err());
}
