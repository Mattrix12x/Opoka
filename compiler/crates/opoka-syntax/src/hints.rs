//! Repair hints for foreign idioms (chapter 03 §10). A port of `parse_hint` in
//! `specification/tools/opspec.py`: each rule fires only where the failing token cannot mean
//! anything else in Opoka, and the messages are the reference's, word for word.

use crate::generated::KEYWORDS;
use crate::lexer::Token;

pub const OPERAND_END: &[&str] = &["IDENT", "INT", "FLOAT", "STRING", "BYTESTRING", "CSTRING", "CHAR", "BYTE", "FSTRING_END", "true", "false", "self", "Self", ")", "]"];
pub const COMPARISON: &[&str] = &["==", "!=", "<", "<=", ">", ">="];
const MIXING: &[&str] = &["&", "|", "^", "<<", ">>", "+", "-", "*", "/", "%"];
const BITWISE: &[&str] = &["&", "|", "^", "<<", ">>"];
const STOPS: &[&str] = &[";", "{", "}", ",", "=", ":", "?", "=>", "and", "or", "not", "return", "if", "while", "in", "orelse", "catch", "is"];

fn k(tokens: &[Token], j: usize) -> &'static str {
    tokens[j].kind_name()
}

/// The token kind that starts the operand containing position `i`, at the same nesting level.
fn stop_before(tokens: &[Token], i: usize) -> Option<&'static str> {
    let mut depth = 0;
    for j in (0..i).rev() {
        let kind = k(tokens, j);
        match kind {
            ")" | "]" => depth += 1,
            "(" | "[" => {
                if depth == 0 {
                    return Some(kind);
                }
                depth -= 1;
            }
            _ if depth == 0 && STOPS.contains(&kind) => return Some(kind),
            _ => {}
        }
    }
    None
}

/// Whether an infix operator from `ops` precedes position `i` in the same expression and level.
fn earlier_op(tokens: &[Token], i: usize, ops: &[&str]) -> bool {
    let mut depth = 0;
    for j in (0..i).rev() {
        let kind = k(tokens, j);
        match kind {
            ")" | "]" => depth += 1,
            "(" | "[" => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            _ if depth == 0 => {
                if ops.contains(&kind) && j > 0 && OPERAND_END.contains(&k(tokens, j - 1)) {
                    return true;
                }
                if STOPS.contains(&kind) {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

/// Words that start a declaration in other languages.
const FOREIGN_ITEMS: [(&[&str], &str, &str); 7] = [
    (&["class"], "SYN-3", "types are declared with `struct` or `enum`, and their methods in an `impl`"),
    (&["interface"], "SYN-3", "an interface is declared with `trait`"),
    (&["async"], "EFF-1", "a function that waits declares the effect `suspend`, as in `fn f() effects [suspend]`"),
    (&["export"], "ATT-6", "what other languages call is marked, as in `@export(\"f\") pub extern \"c\" fn f(x: u32) -> u32 { .. }`"),
    (&["public", "private"], "SYN-5", "visibility is `pub`, `internal` or, with no modifier, private to the module"),
    (&["mod", "module", "namespace", "package"], "MOD-4", "each file is one module, named by its path, so no module is declared"),
    (&["import", "from", "using"], "SYN-6", "names are imported one at a time, as in `use alloc.vec.Vec;`"),
];
/// Tokens that start an item and never a statement.
const ITEM_ONLY: &[&str] = &["pub", "internal", "struct", "enum", "union", "trait", "impl", "use", "type", "extern", "linear", "ref", "@"];

/// Whether the statement or item containing position `i` starts with `word`.
pub fn starts_with(tokens: &[Token], i: usize, word: &str) -> bool {
    let end = (0..i).rev().find(|&j| k(tokens, j) == word || [";", "{", "}"].contains(&k(tokens, j)));
    end.is_some_and(|j| k(tokens, j) == word)
}

/// Whether `i` is inside the brackets of `@cfg(..)`.
fn in_cfg(tokens: &[Token], i: usize) -> bool {
    let is = |j: usize| tokens[j].text == "cfg" && k(tokens, j) == "IDENT" && k(tokens, j - 1) == "@";
    let part = |j: usize| matches!(k(tokens, j), "IDENT" | "STRING" | "INT" | "(" | ")" | "," | "=" | "==" | "not");
    (1..i).rev().find(|&j| is(j) || !part(j)).is_some_and(is)
}

/// The innermost bracket that is open at `i`.
fn inside(tokens: &[Token], i: usize) -> Option<&'static str> {
    let mut depth = 0;
    let open = (0..i).rev().find(|&j| {
        depth += matches!(k(tokens, j), ")" | "]" | "}") as i32 - matches!(k(tokens, j), "(" | "[" | "{") as i32;
        depth < 0
    });
    open.map(|j| k(tokens, j))
}

/// Whether the `)` or `,` at `i` is in the parameters of a type of functions that stands in brackets: `f[fn(u32) -> u32]`.
fn function_type(tokens: &[Token], i: usize) -> bool {
    let open = (0..i).rev().find(|&j| k(tokens, j) == "(");
    open.is_some_and(|j| j > 1 && k(tokens, j - 1) == "fn" && matches!(k(tokens, j - 2), "[" | "," | "&"))
}

/// Whether the brace at `i` starts what Rust writes between the braces of a value.
fn holds_fields(tokens: &[Token], i: usize) -> bool {
    let at = |j: usize| tokens.get(j).map_or("", |t| t.kind_name());
    at(i + 1) == "}" || at(i + 1) == "IDENT" && matches!(at(i + 2), ":" | "," | "}")
}

/// Hints for whole constructs of other languages, by what the parser expected instead.
fn habit(tokens: &[Token], i: usize, expected: &[&str]) -> Option<(&'static str, &'static str)> {
    let kind = k(tokens, i);
    let pk = i.checked_sub(1).map(|j| k(tokens, j));
    let before = i.checked_sub(2).map(|j| k(tokens, j));
    let after = tokens.get(i + 1).unwrap_or(&tokens[i]);
    let word = i.checked_sub(1).map(|j| &tokens[j]).filter(|t| t.kind_name() == "IDENT").map_or("", |t| t.text.as_str());
    let is = |names: &[&str]| names.contains(&kind);
    let wants = |names: &[&str]| names.iter().all(|n| expected.contains(n));
    // The previous token is a name that starts a statement.
    let first = pk == Some("IDENT") && matches!(before, Some(";" | "{" | "}")) && wants(&[";"]);
    let (expression, statement, item) = (wants(&["FSTRING_START"]), wants(&["defer"]), wants(&["struct"]));
    let range = |k: Option<&str>| matches!(k, Some(".." | "..="));
    if kind == "EOF" && wants(&["}"]) {
        return Some(("SYN-1", "a `}` is missing"));
    }
    if statement && is(ITEM_ONLY) {
        return Some(("SYN-1", "a `}` is probably missing before this item"));
    }
    if statement && is(&["const", "static"]) {
        return Some(("SYN-8", "constants and statics are declared outside functions; use `let` here"));
    }
    if item && is(&["let", "var"]) {
        return Some(("SYN-8", "a module's data is declared with `const` or `static`"));
    }
    if item && kind == "IDENT"
        && let Some((_, rule, hint)) = FOREIGN_ITEMS.iter().find(|x| x.0.contains(&tokens[i].text.as_str())) {
            return Some((rule, hint));
        }
    if kind == "IDENT" && pk == Some("fn") && wants(&["["]) {
        return Some(("SYN-1", "functions are not declared inside functions; if this is a new item, a `}` is missing before it"));
    }
    if kind == "_" && statement {
        return Some(("ERR-9", "a value is discarded with `let _ = ..;`"));
    }
    if kind == ":" && pk == Some("self") && wants(&[")"]) && !expected.contains(&"and") {
        return Some(("SYN-12", "a receiver has no type; it is written `self`, `&self` or `&mut self`"));
    }
    if kind == "." && after.kind_name() == "IDENT" && (expression || wants(&["_", "IDENT"])) {
        return Some(("TYP-16", "a variant is written with its type, as in `Color.red`"));
    }
    if kind == "_" && wants(&["IDENT", "self"]) && !expression {
        return Some(("SYN-1", "a parameter has a name; one that is not used starts with `_`, as in `_x: u32`"));
    }
    if expression && (kind == "%" && matches!(pk, Some("+" | "-" | "*")) || is(&["+", "-", "*"]) && pk == Some("&")) {
        return Some(("SYN-1", "arithmetic that wraps around is a method, as in `a.wrapping_add(b)`"));
    }
    if is(&["+", "-", "*", "/", "%", "<<", ">>", "("]) && wants(&["]"]) && expected.iter().all(|e| ["]", ".", ","].contains(e)) {
        return Some(("SYN-45", "a calculation that says how many is in braces, as in `[u8; {N * 2}]`"));
    }
    // Behind a name in an expression, brackets hold what an index could be (SYN-36).
    let named = "in an expression, brackets hold plain types; give this one a name with `type Name = ..;`, and write the name";
    if expression && (kind == "IDENT" && tokens[i].text == "dyn" || kind == "dyn") && pk == Some("&") || (is(&[")", ","]) && wants(&[":"]) || kind == "]" && pk == Some(")") && wants(&["->"])) && function_type(tokens, i) {
        return Some(("SYN-36", named));
    }
    let capital = i > 1 && tokens[i - 2].text.starts_with(|c: char| c.is_ascii_uppercase());
    if expression && kind == "{" && pk == Some("[") && before == Some("IDENT") && capital {
        return Some(("SYN-36", named));
    }
    if kind == "]" && pk == Some("[") && before == Some("fn") {
        return Some(("SYN-37", "a closure that takes nothing with it has no brackets, as in `fn (x: u32) -> u32 { return x + 1; }`"));
    }
    if expression && kind == "if" {
        return Some(("SYN-31", "`if` is a statement and has no value; choose between values with `condition ? a : b`"));
    }
    let operand = matches!(pk, Some("if" | "while" | "in" | "match")) || pk == Some("(") && wants(&[")"]);
    if expression && (kind == "unsafe" || is(&["{", "loop", "while", "for"]) && !operand) {
        return Some(("SYN-15", "a block has no value; declare a `var` before it and assign the variable inside"));
    }
    if kind == ":" && wants(&["{"]) && after.line > tokens[i].line {
        return Some(("SYN-15", "a body is a block in braces, as in `if x { ... }`"));
    }
    if kind == ":" && wants(&["->"]) {
        return Some(("SYN-9", "the result type follows `->`, as in `fn f(x: u32) -> u32`"));
    }
    if kind == "IDENT" && tokens[i].text == "fails" && wants(&["fails"]) || pk == Some("fails") && is(&["(", "[", "&", "fn"]) {
        return Some(("SYN-10", "a function fails with a type that has a name, as in `fails ParseError`; put anything else into a struct or an enum"));
    }
    if is(&["fails", "effects"]) && wants(&["{"]) && starts_with(tokens, i, "fn") {
        return Some(("SYN-9", "the parts of a signature come in this order: the parameters, `fails E`, `effects [..]`, `-> T`"));
    }
    if kind == "mut" && matches!(pk, Some("(" | ",")) && wants(&["self"]) && !expression {
        return Some(("SYN-12", "a parameter is not reassigned; copy it into a variable, as in `var n: u32 = count;`"));
    }
    if kind == "mut" && pk == Some("static") {
        return Some(("SYN-8", "a mutable static is declared with `static var`"));
    }
    if kind == "(" && pk == Some("var") {
        return Some(("SYN-16", "`var` declares one variable; write one for each, or take the parts with `let (a, b) = ..;`"));
    }
    if before == Some("struct") && kind == "(" {
        return Some(("SYN-7", "the fields of a struct are named, as in `struct Meters { value: f64 }`"));
    }
    if before == Some("struct") && kind == ";" {
        return Some(("SYN-7", "a struct without fields is written `struct Marker { }`"));
    }
    if kind == "=" && wants(&[",", "}", "("]) {
        return Some(("SYN-7", "a variant's number is written before it, as in `@discriminant(1)`"));
    }
    if kind == "=" && wants(&[",", "}"]) {
        return Some(("SYN-7", "a field has no default value; give it one where the value is constructed"));
    }
    if kind == ";" && wants(&[",", "}"]) && !expected.contains(&"and") && !expected.contains(&"_") {
        return Some(("SYN-7", "fields are separated by `,`"));
    }
    if kind == ";" && wants(&[","]) && !expected.contains(&")") && !expected.contains(&"]") {
        return Some(("SYN-19", "an arm that is an expression ends with `,`"));
    }
    if kind == ";" && wants(&["="]) && starts_with(tokens, i, "let") {
        return Some(("SYN-16", "a `let` has a value; a `var` may get its value later, as in `var x: u32;`"));
    }
    if kind == "]" && wants(&[";"]) && inside(tokens, i) == Some("[") {
        return Some(("SYN-44", "a view of a sequence is `Span[T]` or `SpanMut[T]`, and an array is `[T; N]`"));
    }
    if kind == "impl" && wants(&["dyn"]) {
        return Some(("SYN-44", "a parameter of any type with a trait is generic, as in `fn f[T: Shape](x: T)`"));
    }
    if first && ["throw", "raise"].contains(&word) {
        return Some(("SYN-22", "a function fails with `fail e;`"));
    }
    if first && word == "assert" {
        return Some(("SYN-1", "`assert` is a function, as in `assert(a == b);`"));
    }
    if first && (kind == ":" || kind == "IDENT" && matches!(after.kind_name(), "=" | ";")) {
        return Some(("SYN-16", "a variable is declared with `let` or `var`, as in `let x: i32 = 5;`"));
    }
    if word == "new" && kind == "IDENT" {
        return Some(("SYN-35", "there is no `new`; a value is constructed by its type, as in `Point(x: 1, y: 2)`"));
    }
    if kind == "else" && wants(&[";"]) {
        return Some(("SYN-32", "there is no `let .. else`; unwrap with `orelse`, as in `let x: T = option orelse return;`"));
    }
    if kind == "await" && pk == Some(".") {
        return Some(("SYN-33", "`await` is a prefix, as in `await task`"));
    }
    if kind == "->" && wants(&["and"]) {
        return Some(("SYN-1", "members are reached with `.`, also through a borrow"));
    }
    if kind == "=" && wants(&["==", "{"]) {
        return Some(("SYN-17", "an assignment is a statement; compare with `==`"));
    }
    if expression && (range(Some(kind)) || range(pk)) {
        return Some(("SYN-1", "a range has both ends, as in `0..n`"));
    }
    None
}

/// The hint, with the rule that the likely mistake breaks (chapter 03 §10).
pub fn parse_hint(tokens: &[Token], i: usize, expected: &[&str]) -> Option<(&'static str, String)> {
    let tok = &tokens[i];
    let kind = tok.kind_name();
    let prev = i.checked_sub(1).map(|j| &tokens[j]);
    let pk = prev.map(Token::kind_name);
    let after_operand = pk.is_some_and(|p| OPERAND_END.contains(&p));
    let is = |names: &[&str]| names.contains(&kind);
    let cmp_or_range = is(COMPARISON) || kind == ".." || kind == "..=";
    let h = |rule: &'static str, s: &str| Some((rule, s.to_string()));

    if kind == "not" && in_cfg(tokens, i) {
        return h("CMP-7", "the opposite of a predicate is `none(..)`, as in `@cfg(none(os(\"windows\")))`");
    }
    if is(&["=", "=="]) && in_cfg(tokens, i) {
        return h("CMP-7", "a predicate takes its value in parentheses, as in `os(\"linux\")` and `arch(\"aarch64\")`");
    }
    if is(&["and", "or"]) && in_cfg(tokens, i) {
        return h("CMP-7", "predicates are joined with `all(a, b)` and `any(a, b)`");
    }
    let named = matches!(tokens.get(i + 1).map(|t| t.kind_name()), Some(":" | "," | ")" | "=" | "." | "]" | "+=" | "-="))
        || matches!(pk, Some("fn" | "struct" | "enum" | "trait" | "const" | "static"));
    if expected.contains(&"IDENT") && named && KEYWORDS.contains(&kind) && !is(&["self", "Self", "true", "false", "in", "mut", "_"]) {
        return Some(("LEX-8", format!("`{kind}` is a reserved word, so nothing can have this name; choose another one")));
    }
    if pk == Some("?") && is(&[";", ")", ",", "}", "]", "."]) {
        return h("SYN-33", "failures propagate with a `try` prefix, as in `try parse(x)`; `?` is only the conditional operator");
    }
    if is(&["{", "*"]) && pk == Some(".") && starts_with(tokens, i, "use") {
        return h("SYN-6", "`use` imports one item; write one `use` for each, as in `use alloc.vec.Vec;`");
    }
    if kind == "{" && matches!(pk, Some("IDENT" | "Self")) && expected.contains(&"and") && holds_fields(tokens, i) {
        return h("SYN-35", "values are constructed with named arguments, as in `Point(x: 1, y: 2)`");
    }
    if kind == "{" && pk == Some("IDENT") && expected.contains(&"(") && expected.contains(&"}") {
        return h("SYN-7", "a variant's payload is written in parentheses, as in `circle(radius: f32)`");
    }
    if kind == ">" && pk == Some("IDENT") && i >= 2 && k(tokens, i - 2) == "<" && k(tokens, i + 1) == "(" {
        return h("SYN-36", "explicit type arguments are written in brackets, as in `max[i32](a, b)`");
    }
    if kind == "not" && pk == Some("is") {
        return h("SYN-47", "the whole test is negated: write `not (x is Option.none)`");
    }
    if kind == "is" && stop_before(tokens, i) == Some("not") {
        return h("SYN-28", "`not` applies only to the operand after it; write `not (x is Option.none)`");
    }
    if cmp_or_range && stop_before(tokens, i) == Some("not") {
        return h("SYN-28", "`not` applies only to the operand after it; write `not (a == b)`, or `a != b`");
    }
    if cmp_or_range && earlier_op(tokens, i, BITWISE) {
        return h("SYN-30", "C and Rust read `a & b == c` in opposite ways, so Opoka requires parentheses: `(a & b) == c`");
    }
    if is(BITWISE) && after_operand && earlier_op(tokens, i, COMPARISON) {
        return h("SYN-30", "a bitwise operand of a comparison needs parentheses: `x == (a & b)`");
    }
    if is(COMPARISON) && earlier_op(tokens, i, COMPARISON) {
        return h("SYN-27", "comparisons do not chain; write `a < b and b < c`");
    }
    if kind == "..." && matches!(pk, Some("IDENT" | ":")) {
        return h("FFI-7", "what a variadic function of C takes besides has no name: `fn printf(format: Ptr[u8], ...) -> i32;`");
    }
    if kind == "<" && matches!(pk, Some("impl" | "fn" | "IDENT")) {
        return h("SYN-44", "generic parameters and type arguments are written in brackets, as in `Vec[u8]` and `fn max[T: Ord](a: T, b: T) -> T`");
    }
    if kind == "not" && pk.is_some_and(|p| COMPARISON.contains(&p)) {
        return h("SYN-28", "`not` as an operand of a comparison needs parentheses: write `a == (not b)`");
    }
    if is(&["and", "or"]) && after_operand {
        return h("SYN-29", "`and` and `or` do not mix without parentheses; write `(a and b) or c`");
    }
    if is(MIXING) && after_operand && expected.contains(&"and") {
        return h("SYN-30", "bitwise operators and shifts do not mix with each other or with arithmetic without parentheses; write `(a & b) | c` or `(a << 2) + 1`");
    }
    if kind == "|" && !after_operand {
        return h("SYN-37", "closures are written `fn [captures] (params) -> T { ... }`");
    }
    if kind == "as" {
        return h("SYN-26", "`x as T` is short for `T.from(x)` and stands behind a value, as in `(a + b) as u64`");
    }
    if pk == Some("let") && kind == "mut" {
        return h("SYN-16", "mutable bindings are declared with `var`, as in `var count: u32 = 0;`");
    }
    if pk == Some("pub") && kind == "(" {
        return h("SYN-5", "visibility is `pub`, `internal` or, with no modifier, private to the module");
    }
    if kind == "IDENT" && tok.text == "where" {
        return h("SYN-9", "bounds are written in the generic parameter list, as in `fn f[T: Ord](x: T)`");
    }
    if kind == "match" {
        return h("SYN-20", "`match` gives a value only as an initialiser, an assigned value or a returned value (SYN-20); bind it with `let` first");
    }
    if pk == Some(".") && i >= 2 && k(tokens, i - 2) == "INT" && !is(&["IDENT", "INT"]) {
        return h("LEX-11", "float literals have digits on both sides of the point, as in `1.0`");
    }
    if pk == Some("unsafe") && kind == "{" {
        return h("SYN-24", "an unsafe block states why it is sound: `unsafe(\"reason\") { ... }`");
    }
    if kind == "{" && pk == Some("STRING") && i >= 3 && tokens[i - 2].kind_name() == "extern" && tokens[i - 3].kind_name() == "unsafe" {
        return h("FFI-4", "a block of foreign declarations is not marked `unsafe`: each call of them is unsafe");
    }
    if pk == Some("unsafe") && kind == "impl" {
        return h("UNS-9", "an unsafe implementation states why it is sound: `unsafe(\"reason\") impl ...`");
    }
    if matches!(pk, Some("if" | "while")) && kind == "let" {
        let text = format!("Opoka has no `{} let`; use `match`, or `let x: T = value orelse ...;`", pk.unwrap());
        return Some(("SYN-18", text));
    }
    if kind == "IDENT" && ["def", "func", "function", "fun"].contains(&tok.text.as_str()) {
        return h("SYN-3", "functions are declared with `fn`");
    }
    if pk == Some("IDENT") && ["elif", "elsif", "elseif"].contains(&prev.unwrap().text.as_str()) {
        return h("SYN-18", "write `else if`");
    }
    let lowest = i.saturating_sub(7);
    for j in (lowest..i).rev() {
        if k(tokens, j) == "in" {
            break;
        }
        if k(tokens, j) == "for" && k(tokens, j + 1) == "(" {
            return h("SYN-21", "`for` iterates over a range or a collection, as in `for i in 0..n { ... }`");
        }
    }
    if kind == ";" && pk == Some("}") && (expected.contains(&"defer") || expected.contains(&"struct")) {
        return h("SYN-3", "remove this `;`: items and block statements do not end with `;`");
    }
    if let Some((rule, hint)) = habit(tokens, i, expected) {
        return h(rule, hint);
    }
    if expected.contains(&";") && expected.contains(&"and") && kind == "}" {
        if arm_with_a_value(tokens, i) {
            return h("SYN-15", "an arm of a `match` that gives a value is one expression; for several steps, declare `var x: T;` before the `match`, and write `x = ..;` in each arm");
        }
        return h("SYN-15", "a block's last expression is not its value: return with `return expr;`, or end the statement with `;`");
    }
    if expected.contains(&";") && prev.is_some_and(|p| tok.line > p.line) {
        return h("SYN-1", "a `;` is probably missing at the end of the previous line");
    }
    None
}

/// Whether the `}` at `i` ends the block of an arm, in a `match` that a variable, an assignment or a `return` takes its value from.
fn arm_with_a_value(tokens: &[Token], i: usize) -> bool {
    // The bracket that is open at a place.
    let opening = |from: usize| {
        let mut depth = 0;
        (0..from).rev().find(|&k| {
            depth += matches!(tokens[k].kind_name(), ")" | "]" | "}") as i32 - matches!(tokens[k].kind_name(), "(" | "[" | "{") as i32;
            depth < 0
        })
    };
    let Some(block) = opening(i).filter(|&b| b > 0 && tokens[b].kind_name() == "{" && tokens[b - 1].kind_name() == "=>") else { return false };
    let Some(body) = opening(block) else { return false };
    let start = (0..body).rev().find(|&k| matches!(tokens[k].kind_name(), "match" | ";"));
    start.is_some_and(|k| k > 0 && tokens[k].kind_name() == "match" && matches!(tokens[k - 1].kind_name(), "=" | "return"))
}
