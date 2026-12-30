//! Every message that the compiler can give is seen by a test. The codes are read out of the compiler's own source,
//! so a new message without a program that gets it is noticed here.

use opoka_query::{Build, Input};
use opoka_syntax::check::check_for;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn found(text: &str) -> Vec<opoka_diag::Diagnostic> {
    let build = Build::host(true);
    let checked = check_for("example", text, &build);
    let mut all = checked.diagnostics;
    let input = [Input { path: "example", text, tree: &checked.tree }];
    all.extend(opoka_query::check(&input, &build, |_| true, None).problems.remove("example").unwrap_or_default());
    opoka_types::drop_explained(&mut all);
    all
}
/// The codes that a program gets, each with its message.
fn codes(text: &str) -> Vec<(String, String)> {
    found(text).iter().map(|d| (d.code.to_string(), d.message.clone())).collect()
}

fn cases() -> Vec<(String, String)> {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/codes.txt")).unwrap();
    let text = text.replace("<CR>", "\r").replace("<BOM>", "\u{feff}").replace("<ZWSP>", "\u{200b}").replace("<BIDI>", "\u{202e}");
    text.split("\n== ").skip(1).map(|c| c.split_once('\n').unwrap()).map(|(a, b)| (a.to_string(), b.trim_end().to_string() + "\n")).collect()
}

#[test]
fn each_program_gets_its_code() {
    let mut wrong = Vec::new();
    for (code, text) in cases() {
        let got = codes(&text);
        if got.is_empty() || got.iter().any(|g| g.0 != code) {
            wrong.push(format!("{code}: {got:#?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Those that no program can show here, and where they are tested.
const ELSEWHERE: &[(&str, &str)] = &[("HOL-4", "opoka-driver/tests/cli.rs")];

/// Every `"ABC-1"` in a text.
fn quoted(text: &str) -> BTreeSet<String> {
    text.split('"').filter(|w| w.split_once('-').is_some_and(|(a, b)| (2..=4).contains(&a.len()) && a.bytes().all(|c| c.is_ascii_uppercase()) && !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit()))).map(String::from).collect()
}

fn files(dir: &Path, ending: &str, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if e.is_dir() {
            files(&e, ending, out);
        } else if e.extension().is_some_and(|x| x == ending) {
            out.push(e);
        }
    }
}

#[test]
fn every_message_has_a_program() {
    let read = |p: &PathBuf| std::fs::read_to_string(p).unwrap();
    let mut sources = Vec::new();
    ["opoka-syntax", "opoka-types", "opoka-own", "opoka-query", "opoka-interp", "opoka-package", "opoka-driver"].iter().for_each(|c| files(&root().join("compiler/crates").join(c).join("src"), "rs", &mut sources));
    // What stands in the tests of a file itself is no message.
    let given: BTreeSet<String> = sources.iter().flat_map(|p| quoted(read(p).split("#[cfg(test)]").next().unwrap())).filter(|c| !c.starts_with("LNT-")).collect();
    let mut seen: BTreeSet<String> = cases().into_iter().map(|c| c.0).collect();
    let mut chapters = Vec::new();
    files(&root().join("specification"), "md", &mut chapters);
    seen.extend(chapters.iter().flat_map(|p| read(p).lines().filter_map(|l| l.strip_prefix("// rejects: ")).map(|l| l.trim().to_string()).collect::<Vec<_>>()));
    let mut tests = Vec::new();
    for c in ["opoka-syntax", "opoka-query", "opoka-driver", "opoka-protocol"] {
        files(&root().join("compiler/crates").join(c).join("tests"), "rs", &mut tests);
        files(&root().join("compiler/crates").join(c).join("tests"), "txt", &mut tests);
    }
    let words = |t: String| -> BTreeSet<String> { quoted(&t.replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "\"")) };
    seen.extend(tests.iter().flat_map(|p| words(read(p))));
    seen.extend(ELSEWHERE.iter().map(|e| e.0.to_string()));
    let missing: Vec<&String> = given.difference(&seen).collect();
    assert!(missing.is_empty(), "no program in a test gets {missing:?}; add one to codes.txt");
}

/// Each message of `messages.txt` is given for its program.
#[test]
fn each_program_gets_its_message() {
    let mut wrong = Vec::new();
    for case in include_str!("messages.txt").split("\n== ").skip(1) {
        let (head, text) = case.split_once('\n').expect("a program follows");
        let (code, part) = head.split_once(": ").expect("a part of the message follows the code");
        let text = format!("{}\n", text.trim_end());
        let got = found(&text);
        let has = got.iter().any(|d| match part.strip_prefix("? ") {
            Some(hint) => d.hint.as_deref().is_some_and(|h| h.contains(hint)),
            None => d.message.contains(part),
        });
        if !has || got.iter().any(|d| d.code != code) {
            let got: Vec<String> = got.iter().map(|d| format!("{}: {} ? {}", d.code, d.message, d.hint.as_deref().unwrap_or(""))).collect();
            wrong.push(format!("== {head}\n    {}", got.join("\n    ")));
        }
    }
    assert!(wrong.is_empty(), "{} are wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Programs with a circle of any kind, and constants that need wrong functions, one in each line: the compiler comes to an end, and has a reason for what it
/// refuses. A circle that is followed for ever ends this test with a full stack.
#[test]
fn circles_come_to_an_end() {
    for text in include_str!("circles.txt").lines() {
        let got = found(&format!("{text}\n"));
        assert!(got.iter().all(|d| !d.message.contains("please report it") && !d.message.contains("mistake in the compiler")), "{text}: {got:?}");
    }
}

/// What is checked again at each level takes twice as long for each. With 30 levels, that is for ever.
#[test]
fn nested_calls_take_no_longer() {
    for (open, close) in [("iter.once(", ").sum[u32]()"), ("iter.once(", ").map(fn (y: u32) -> u32 { return y; }).sum[u32]()"), ("Option.some(", ")"), ("Box.new(", ")"), ("(true ? ", " : 1)")] {
        let text = format!("use core.iter;\n\nfn f(x: u32) effects [alloc, trap] {{\n    let z = {}x{};\n}}\n", open.repeat(30), close.repeat(30));
        assert!(found(&text).iter().all(|d| d.code == "SYN-37"), "{open}{close}: {:?}", found(&text));
    }
    let unknown = format!("fn f() {{\n    let z = {}Vec.new(){};\n}}\n", "Option.some(".repeat(30), ")".repeat(30));
    assert_eq!(found(&unknown).iter().map(|d| d.code).collect::<Vec<_>>(), ["TYP-47"]);
}
