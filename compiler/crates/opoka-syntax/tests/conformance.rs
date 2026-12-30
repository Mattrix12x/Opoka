//! Conformance with the reference implementation in `specification/tools/opspec.py`.
//!
//! The reference tool is the executable form of the specification (TD-046). These tests run it
//! and require the Rust implementation to agree exactly, on every example file and every code
//! block in the specification's chapters. They need `python3` on the PATH.

mod common;

use opoka_syntax::generated::TERMINALS;
use opoka_syntax::lexer;
use opoka_syntax::parser::{self, Prefix, MAX_BRACKETS};
use common::{reference, reference_on, Rng};
use serde_json::{json, Value};

/// The Rust implementation's answer to `opspec.py next`.
fn next_message(text: &str) -> String {
    match parser::check_prefix("file", text) {
        Prefix::Valid { next, .. } => format!("valid prefix; may continue with: {}", parser::grammar().describe_expected(&next)),
        Prefix::LexError(e) => e.to_string(),
        Prefix::SyntaxError(e) => format!("not a valid prefix: {e}"),
    }
}

/// Compares the parser with one entry of `opspec.py parse-json`.
fn compare_parse(name: &str, text: &str, entry: &Value, failures: &mut Vec<String>) {
    if let Some(want) = entry["next"].as_str() {
        let got = next_message(text);
        if got != want {
            failures.push(format!("{name}: prefix\n  reference: {want}\n  rust:      {got}"));
        }
    }
    if let Some(want) = entry.get("error") {
        let parsed = parser::parse(text);
        let got = parsed.first_error();
        if got.as_deref() != want.as_str() {
            failures.push(format!("{name}:\n  reference: {want}\n  rust:      {got:?}"));
        }
        if want.is_null() && !parsed.is_ok() {
            failures.push(format!("{name}: accepted but not ok"));
        }
    }
}

/// Compares the lexer with one entry of `opspec.py tokens-json`.
fn compare_tokens(name: &str, text: &str, entry: &Value, failures: &mut Vec<String>) {
    let got = match lexer::lex(text) {
        Ok(lexed) => json!(lexed.tokens.iter().map(|t| json!([t.kind_name(), t.text, t.line, t.col])).collect::<Vec<_>>()),
        Err(e) => json!(e.to_string()),
    };
    let want = if entry["error"].is_null() { &entry["tokens"] } else { &entry["error"] };
    if got != *want {
        let first = |v: &Value, other: &Value| match (v.as_array(), other.as_array()) {
            (Some(a), Some(b)) => {
                let i = (0..a.len()).find(|&i| b.get(i) != a.get(i)).unwrap_or(a.len());
                format!("token {i}: {:?}", a.get(i))
            }
            _ => v.to_string(),
        };
        failures.push(format!("{name}: tokens\n  reference: {}\n  rust:      {}", first(want, &got), first(&got, want)));
    }
}

fn report(failures: Vec<String>, total: usize) {
    let shown = failures.iter().take(10).cloned().collect::<Vec<_>>().join("\n");
    assert!(failures.is_empty(), "{} of {total} sources differ:\n{shown}", failures.len());
}

#[test]
fn parser_agrees_with_the_reference_on_every_example() {
    let entries = reference("parse-json");
    let entries = entries.as_array().unwrap();
    let mut failures = Vec::new();
    for e in entries {
        compare_parse(e["name"].as_str().unwrap(), e["text"].as_str().unwrap(), e, &mut failures);
    }
    report(failures, entries.len());
}

#[test]
fn lexer_agrees_with_the_reference_on_every_example() {
    let entries = reference("tokens-json");
    let entries = entries.as_array().unwrap();
    assert!(entries.len() >= 100, "expected at least 100 sources, got {}", entries.len());
    let mut failures = Vec::new();
    for e in entries {
        compare_tokens(e["name"].as_str().unwrap(), e["text"].as_str().unwrap(), e, &mut failures);
    }
    report(failures, entries.len());
}

/// Damages a program: deletes, repeats, swaps or replaces tokens, inserts stray characters, or
/// cuts it short.
fn damage(text: &str, r: &mut Rng) -> String {
    const STRAY: &[&str] = &[
        "'", "\"", "\\", "#", "$", "`", "\u{e9}", "\t", "\r", "\r\n", "\0", "\u{202e}", "\u{feff}", "\u{a0}", "0x", "1e5", "1.", ".5",
        "0b102", "1_", "'ab'", "'\\u{110000}'", "\"\\q\"", "f\"{", "f\"a{b:>8}c\"", "b\"\\xff\"", "/*", "//", "///", "&&", "||", "::", "->",
        "=>", "++", "!", "x!", "<", ">", ";", ",", "@", "?", "..=", "...", "0o7", "1u8", "7_i32", "r\"\"", "}", "{", "(", ")", "[", "]",
    ];
    let Ok(lexed) = lexer::lex(text) else { return text.to_string() };
    let t: Vec<(usize, usize)> = lexed.tokens.iter().filter(|t| t.end > t.start).map(|t| (t.start, t.end)).collect();
    if t.len() < 2 {
        return format!("{text}{}", r.pick(STRAY));
    }
    let i = r.below(t.len() - 1);
    let (a, b) = t[i];
    let (c, d) = t[i + 1];
    match r.below(8) {
        0 => format!("{}{}", &text[..a], &text[t[(i + 1 + r.below(3)).min(t.len() - 1)].0..]),
        1 => format!("{} {}", &text[..b], &text[a..]),
        2 => format!("{}{}{}{}{}", &text[..a], &text[c..d], &text[b..c], &text[a..b], &text[d..]),
        3 | 4 => format!("{}{}{}", &text[..a], r.pick(TERMINALS), &text[b..]),
        5 => format!("{}{}{}", &text[..a], r.pick(STRAY), &text[a..]),
        6 => format!("{}{}{}", &text[..b], r.pick(STRAY), &text[b..]),
        _ => text[..b].to_string(),
    }
}

/// Damaged programs get the same first diagnostic, the same tokens and the same set of possible
/// next tokens as from the reference. `OPOKA_FUZZ=N` compares N programs instead of the default.
#[test]
fn damaged_programs_get_the_same_diagnostics() {
    let count = std::env::var("OPOKA_FUZZ").ok().and_then(|n| n.parse().ok()).unwrap_or(1500);
    let examples = reference("parse-json");
    let sources: Vec<&str> = examples.as_array().unwrap().iter().map(|e| e["text"].as_str().unwrap()).collect();
    let mut r = Rng(0xa076_1d64_78bd_642f);
    let texts: Vec<String> = (0..count)
        .map(|_| {
            let mut text = sources[r.below(sources.len())].to_string();
            for _ in 0..1 + r.below(2) {
                text = damage(&text, &mut r);
            }
            text
        })
        .collect();
    let parsed = reference_on("parse-json", &texts);
    let tokens = reference_on("tokens-json", &texts);
    let mut failures = Vec::new();
    let mut errors = 0;
    for (i, text) in texts.iter().enumerate() {
        errors += parsed[i]["error"].is_string() as usize;
        compare_parse(&format!("program {i}\n{text}\n"), text, &parsed[i], &mut failures);
        compare_tokens(&format!("program {i}\n{text}\n"), text, &tokens[i], &mut failures);
    }
    assert!(errors * 2 > count, "most damaged programs should have errors, but only {errors} of {count} do");
    report(failures, count);
}

#[test]
fn brackets_nest_as_deep_as_the_reference_allows() {
    let nested = |n: usize| format!("fn f() {{\n    let x = {}a{};\n}}\n", "(".repeat(n), ")".repeat(n));
    let mut texts: Vec<String> = [MAX_BRACKETS - 1, MAX_BRACKETS, MAX_BRACKETS + 1].map(nested).to_vec();
    texts.push(format!("fn f() {{\n    g({}", "[".repeat(MAX_BRACKETS - 2)));
    let entries = reference_on("parse-json", &texts);
    assert!(entries[0]["error"].is_null(), "the block and {} parentheses are within the limit", MAX_BRACKETS - 1);
    assert!(entries[1]["error"].as_str().unwrap().contains("REP-20"));
    // At the limit no opening bracket may follow.
    assert!(!entries[3]["next"].as_str().unwrap().contains("an expression"));
    let mut failures = Vec::new();
    for (i, text) in texts.iter().enumerate() {
        compare_parse(&format!("nesting {i}"), text, &entries[i], &mut failures);
    }
    report(failures, texts.len());
}
