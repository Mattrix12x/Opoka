//! The tools around the compiler, from the outside: `lint`, and problems in the forms that other tools read.

mod common;

use common::Place;
use serde_json::Value;

fn json(said: &str) -> Value {
    serde_json::from_str(said).unwrap_or_else(|e| panic!("{e}: {said}"))
}

#[test]
fn lints_follow_the_manifest_and_fix_what_is_certain() {
    let p = Place::new("lint");
    p.write("a/opoka.toml", "[package]\nname = \"a\"\nversion = \"1.0.0\"\nlanguage = \"0.1\"\nkind = \"executable\"\nunsafe = false\n\n[lints]\nneedless_var = \"error\"\nunused_item = \"off\"\n");
    p.write("a/src/main.op", "use a.other.half;\nuse core.cmp.Ordering;\n\nfn main() {\n    var n: u32 = half(4);\n    assert(n == 2);\n}\n\nfn left_over() {\n}\n");
    p.write("a/src/other.op", "internal fn half(n: u32) -> u32 {\n    return n / 2;\n}\n");
    p.bad("a", &["lint"], &["warning[LNT-1]", "error[LNT-3]", "src/main.op:5:9", "1 error and 1 warning in 2 modules"]);
    p.good("a", &["lint", "--warning", "needless_var"]);
    p.bad("a", &["lint", "--strict", "--off", "needless_var"], &["0 errors and 1 warning"]);
    p.bad("a", &["lint", "--off", "nothing"], &["there is no lint `nothing`"]);
    let found = json(&p.opc("a", &["lint", "--json"]).1);
    assert_eq!((found["errors"].as_u64(), found["warnings"].as_u64()), (Some(1), Some(1)));
    assert_eq!(found["diagnostics"][0]["file"], "src/main.op");
    let said = p.good("a", &["lint", "--fix"]);
    assert!(said.contains("src/main.op:2: remove it") && said.contains("0 errors and 0 warnings"), "{said}");
    assert_eq!(std::fs::read_to_string(p.0.join("a/src/main.op")).unwrap(), "use a.other.half;\n\nfn main() {\n    let n: u32 = half(4);\n    assert(n == 2);\n}\n\nfn left_over() {\n}\n");
    p.write("a/opoka.toml", "[package]\nname = \"a\"\nversion = \"1.0.0\"\nlanguage = \"0.1\"\nkind = \"executable\"\nunsafe = false\n\n[lints]\nnothing = \"error\"\n");
    p.bad("a", &["lint"], &["there is no lint `nothing`"]);
}

#[test]
fn a_program_with_errors_gets_no_remarks() {
    let p = Place::new("lint-errors");
    p.write("m.op", "use core.cmp.Ordering;\n\nfn main() {\n    let n: u32 = true;\n}\n");
    p.bad(".", &["lint", "m.op"], &["error[TYP-", "1 problem in 1 module"]);
    let found = json(&p.opc(".", &["lint", "--json", "m.op"]).1);
    assert!(found["diagnostics"].as_array().unwrap().iter().all(|d| d["severity"] == "error"), "{found}");
}

#[test]
fn problems_come_as_sarif_and_with_explanations() {
    let p = Place::new("sarif");
    p.write("m.op", "fn main() {\n    let n: u32 = 1;\n    assert(n && n == 1);\n}\n");
    let log = json(&p.opc(".", &["check", "--sarif", "m.op"]).1);
    let run = &log["runs"][0];
    let first = &run["results"][0];
    assert_eq!((log["version"].as_str(), run["tool"]["driver"]["name"].as_str()), (Some("2.1.0"), Some("opc")));
    assert_eq!((first["ruleId"].as_str(), first["level"].as_str()), (Some("LEX-18"), Some("error")));
    let place = &first["locations"][0]["physicalLocation"];
    assert_eq!((place["artifactLocation"]["uri"].as_str(), place["region"]["startLine"].as_u64(), place["region"]["startColumn"].as_u64()), (Some("m.op"), Some(3), Some(14)));
    assert_eq!(first["fixes"][0]["artifactChanges"][0]["replacements"][0]["insertedContent"]["text"], "and");
    assert!(run["tool"]["driver"]["rules"][0]["fullDescription"]["text"].as_str().unwrap().contains("LEX-18"));
    // `--explain` alone means the form for tools.
    let told = json(&p.opc(".", &["check", "--explain", "m.op"]).1);
    let d = &told["diagnostics"][0];
    assert!(d["explanation"].as_str().unwrap().contains("LEX-18") && d["category"] == "lexical" && d["context"]["lines"].is_array(), "{told}");
    p.bad(".", &["check", "--json", "--sarif", "m.op"], &["two forms"]);
}

const TESTS: &str = "use std.io;

@test
fn adds() {
    assert(1_u32 + 1 == 2);
}

@test
fn wrong() effects [io, trap] {
    io.println(\"before it\");
    assert(1_u32 + 1 == 3);
}

@test
fn quiet() effects [io] {
    io.println(\"nobody sees this\");
}

@test
fn endless() {
    loop {
    }
}
";

#[test]
fn tests_are_chosen_and_told_in_order() {
    let p = Place::new("tests");
    p.write("m.op", TESTS);
    assert_eq!(p.good(".", &["test", "--list", "m.op"]), "m.adds\nm.wrong\nm.quiet\nm.endless\n");
    for native in [&[][..], &["--native"]] {
        let run = |more: &[&str]| p.opc(".", &[&["test", "--timeout", "1", "m.op"], native, more].concat());
        let (ok, said) = run(&[]);
        let lines: Vec<&str> = said.lines().filter(|l| !l.starts_with("  ")).collect();
        assert_eq!(lines, ["test m.adds ... ok", "test m.wrong ... FAILED", "test m.quiet ... ok", "test m.endless ... FAILED", "2 passed, 2 failed"], "{said}");
        assert!(!ok && said.contains("  before it\n  trap: assertion failed") && !said.contains("nobody sees"), "{said}");
        let (ok, said) = run(&["--only", "adds", "--only", "quiet", "--show"]);
        assert!(ok && said.contains("  nobody sees this") && said.ends_with("2 passed, 0 failed, 2 left out\n"), "{said}");
        let found = json(&run(&["--json", "--only", "wrong"]).1);
        assert_eq!((found["passed"].as_u64(), found["failed"].as_u64(), found["left_out"].as_u64()), (Some(0), Some(1), Some(3)));
        let one = &found["tests"][0];
        assert!(one["name"] == "m.wrong" && one["ok"] == false && one["output"].as_str().unwrap().contains("trap: assertion failed"), "{found}");
    }
    // As many workers as anybody wants, and every test is run once.
    let many: String = (0..40).map(|i| format!("@test\nfn t{i}() {{\n    var n: u32 = 0;\n    for i in 0_u32..20000 {{\n        n += i & 1;\n    }}\n    assert(n == 10000);\n}}\n")).collect();
    p.write("many.op", &many);
    let said = p.good(".", &["test", "--jobs", "4", "many.op"]);
    assert!(said.ends_with("40 passed, 0 failed\n") && said.matches(" ... ok").count() == 40, "{said}");
}

#[test]
fn measurements_are_kept_and_compared() {
    let p = Place::new("bench");
    let program = |rounds: u32| format!("use std.bench;\n\n@bench\nfn work() effects [alloc, block, io, trap] {{\n    let n: u32 = core.hint.black_box({rounds}_u32);\n    bench.measure(\"rounds\", fn [n] () -> u32 {{\n        var x: u32 = 1;\n        for i in 0..n {{\n            x = x.wrapping_mul(31) ^ i;\n        }}\n        return x;\n    }});\n}}\n\n@bench\nfn idle() effects [] {{\n}}\n");
    p.write("m.op", &program(1000));
    let quick = ["--samples", "30", "--micros", "200", "--only", "work"];
    let said = p.good(".", &[&["bench", "--save", "old.json", "m.op"], &quick[..]].concat());
    assert!(said.contains("m.work: rounds") && said.contains("1 piece measured, 30 samples each"), "{said}");
    p.write("m.op", &program(30000));
    let found = json(&p.good(".", &[&["bench", "--json", "--against", "old.json", "m.op"], &quick[..]].concat()));
    let one = &found["measured"][0];
    assert!(one["change"]["verdict"] == "slower" && one["change"]["factor"].as_f64().unwrap() > 1.5, "{found}");
    assert!(one["low_ns"].as_f64().unwrap() <= one["median_ns"].as_f64().unwrap() && one["samples"] == 30, "{found}");
    p.bad(".", &["bench", "--only", "idle", "m.op"], &["`m.idle` measures nothing"]);
    p.bad(".", &["bench", "--only", "other", "m.op"], &["nothing to measure"]);
    // The work is run once where nobody measures.
    p.write("t.op", "use std.bench;\n\n@test\nfn once() effects [alloc, block, io, trap] {\n    var count: u32 = 0;\n    bench.measure(\"count\", fn [&mut count] () {\n        *count += 1;\n    });\n    assert(count == 1);\n}\n");
    p.good(".", &["test", "t.op"]);
}

#[test]
fn documentation_is_made_and_its_examples_are_tried() {
    let p = Place::new("doc");
    p.write("sums/opoka.toml", "[package]\nname = \"sums\"\nversion = \"1.2.0\"\nlanguage = \"0.1\"\nkind = \"library\"\nunsafe = false\n");
    p.write("sums/src/lib.op", "//! Sums. See `Total`.\n\n/// Counts <things>.\npub struct Total {\n    n: u32,\n}\n\nimpl Total {\n    /// An empty one.\n    ///\n    /// ```opoka\n    /// var t: Total = Total.new();\n    /// t.add(2);\n    /// assert(t.value() == 2);\n    /// ```\n    pub fn new() -> Total {\n        return Total(n: 0);\n    }\n\n    pub fn add(&mut self, n: u32) {\n        self.n += n;\n    }\n\n    pub fn value(&self) -> u32 {\n        return self.n;\n    }\n\n    fn secret(&self) {\n    }\n}\n\nfn private() {\n}\n");
    let said = p.good("sums", &["doc"]);
    assert!(said.contains("build/doc/index.html: 1 module"), "{said}");
    let page = std::fs::read_to_string(p.0.join("sums/build/doc/sums.html")).unwrap();
    for wanted in ["<title>sums</title>", "Counts &lt;things&gt;.", "id=\"Total.add\"", "<a href=\"sums.html#Total\"><code>Total</code></a>"] {
        assert!(page.contains(wanted), "{wanted} is missing in {page}");
    }
    assert!(!page.contains("secret") && !page.contains("private()"), "{page}");
    let found = json(&p.good("sums", &["doc", "--json"]));
    let total = &found["modules"][0]["items"][0];
    assert_eq!((found["title"].as_str(), total["path"].as_str(), total["kind"].as_str(), total["line"].as_u64()), (Some("sums 1.2.0"), Some("sums.Total"), Some("struct"), Some(4)));
    assert_eq!(total["members"][1]["signature"], "pub fn add(&mut self, n: u32);");
    assert!(p.good("sums", &["doc", "--text"]).contains("module sums\n\n//! Sums."));
    assert_eq!(p.good("sums", &["doc", "--test"]), "sums.Total.new example 1 ... ok\n1 passed, 0 failed\n");
    // Examples that are wrong, or do not even compile.
    p.write("m.op", "/// Half.\n///\n/// ```opoka\n/// assert(half(3) == 2);\n/// ```\n///\n/// ```opoka\n/// assert(half(\"3\") == 2);\n/// ```\n///\n/// ```opoka check\n/// trap(\"nobody runs this\");\n/// ```\npub fn half(n: u32) -> u32 {\n    return n / 2;\n}\n");
    p.bad(".", &["doc", "--test", "m.op"], &["m.half example 1 ... FAILED\n  trap: assertion failed", "m.half example 2 ... FAILED\nerror[TYP-3]", "1 passed, 2 failed"]);
}

#[test]
fn every_link_in_the_documentation_of_the_library_leads_somewhere() {
    let p = Place::new("doc-library");
    p.good(".", &["doc", "--library", "-o", "out"]);
    let pages: std::collections::BTreeMap<String, String> = std::fs::read_dir(p.0.join("out")).unwrap().map(|e| e.unwrap()).map(|e| (e.file_name().into_string().unwrap(), std::fs::read_to_string(e.path()).unwrap())).collect();
    let mut count = 0;
    for (name, text) in pages.iter().filter(|p| p.0.ends_with(".html")) {
        for link in text.split("href=\"").skip(1).map(|l| l.split('"').next().unwrap()).filter(|l| !l.starts_with("http")) {
            let (file, place) = link.split_once('#').unwrap_or((link, ""));
            let page = pages.get(if file.is_empty() { name.as_str() } else { file }).unwrap_or_else(|| panic!("{name}: {link}"));
            assert!(place.is_empty() || page.contains(&format!("id=\"{place}\"")), "{name}: {link}");
            count += 1;
        }
    }
    assert!(pages.contains_key("alloc.vec.html") && !pages.contains_key("std.sys.html") && count > 5000, "{count}");
}

#[test]
fn the_guide_to_the_tools_is_right() {
    let p = Place::new("guide-tools");
    let text = include_str!("../../../../docs/TOOLS.md");
    assert_eq!(p.good(".", &["guide", "tools"]), text);
    let block = |kind: &str| text.split(&format!("```{kind}\n")).nth(1).unwrap().split("```").next().unwrap();
    let manifest = opoka_package::manifest::read(block("toml")).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!((manifest.name.as_str(), manifest.dependencies.len(), manifest.lints.len()), ("shop", 2, 1));
    p.write("b.op", block("opoka"));
    p.good(".", &["fmt", "--check", "b.op"]);
    assert!(p.good(".", &["bench", "--samples", "6", "--micros", "100", "b.op"]).contains("sort 1000 numbers"));
    // Every command that it names is one.
    let usage = p.opc(".", &["help"]).1;
    for line in text.split("`opc ").skip(1).chain(text.lines().filter_map(|l| l.strip_prefix("opc "))) {
        let word = line.split(|c: char| !c.is_ascii_lowercase()).next().unwrap();
        assert!(word.is_empty() || usage.contains(&format!("\n  {word}")), "there is no `opc {word}`");
    }
}
