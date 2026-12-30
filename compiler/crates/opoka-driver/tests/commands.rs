//! Each command of `opc` once, with what it says about small programs and about mistakes in how it is called.

mod common;

use common::Place;

const HELLO: &str = "use std.io;

fn main() effects [io, trap] {
    io.println(f\"hello\");
}

@test
fn adds() {
    assert(1 + 1 == 2);
}
";

#[test]
fn commands_that_show_something() {
    let p = Place::new("show");
    p.write("a.op", "@derive(Copy, Clone)\nstruct P {\n    x: u32,\n}\n\nfn f(p: P) -> u32 {\n    return p.x;\n}\n");
    p.write("broken.op", "fn f( {\n}\n");
    p.write("odd.op", "fn f() {\n    let a = \"\\q;\n}\n");
    p.write("begun.op", "fn f() {\n    let a = 1 ");
    let has = |args: &[&str], parts: &[&str]| {
        let said = p.good(".", args);
        parts.iter().for_each(|x| assert!(said.contains(x), "opc {}: no `{x}` in\n{said}", args.join(" ")));
    };
    has(&["version"], &["opc 0.", "Opoka"]);
    has(&["tokens", "a.op"], &["2:8\tIDENT\tP", "1:1\t@\t@"]);
    has(&["expand", "a.op"], &["impl Clone for P", "fn clone(&self)"]);
    has(&["explain", "TYP-36"], &["bounds"]);
    has(&["lint", "--list"], &["LNT-1", "unused_item"]);
    has(&["targets"], &["x86_64-linux", "aarch64-linux"]);
    has(&["next", "begun.op"], &[";"]);
    has(&["guide"], &["Opoka"]);
    has(&["fmt", "a.op"], &["struct P {"]);
    has(&["fmt", "--check", "a.op"], &[]);
    p.good(".", &["clean"]);
    p.bad(".", &["next", "broken.op"], &["not a valid prefix"]);
    p.bad(".", &["next", "odd.op"], &["2:13: lexical error"]);
    p.bad(".", &["expand", "broken.op"], &["broken.op:1:7"]);
    p.bad(".", &["tokens", "odd.op"], &["odd.op:2"]);
    p.bad(".", &["tokens", "gone.op"], &["gone.op"]);
    p.bad(".", &["explain", "XYZ-1"], &["XYZ-1"]);
}

#[test]
fn files_are_written_in_canonical_form() {
    let p = Place::new("canonical");
    p.write("a.op", "fn f(){let a=1;}\n");
    p.bad(".", &["fmt", "--check", "a.op"], &["a.op"]);
    assert!(p.good(".", &["fmt", "--write", "a.op"]).contains("formatted a.op"));
    p.good(".", &["fmt", "--check", "a.op"]);
    p.write("b.op", "fn f( {\n");
    p.bad(".", &["fmt", "--write", "a.op", "b.op"], &["b.op:1:7"]);
    assert_eq!(std::fs::read_to_string(p.0.join("b.op")).unwrap(), "fn f( {\n");
}

#[test]
fn wrong_calls_are_explained() {
    let p = Place::new("wrong");
    p.write("a.op", HELLO);
    p.write("lib/a.op", HELLO);
    p.write("hole.op", "fn main() {\n    todo(\"later\");\n}\n");
    p.write("plain.op", "fn f() {\n}\n");
    p.bad(".", &["check", "a.op", "lib/a.op"], &["would both be the module `a`"]);
    p.good(".", &["check", "a.op", "other=lib/a.op"]);
    p.bad(".", &["check", "--plain", "a.op"], &["features of a package"]);
    p.bad(".", &["check"], &["opoka.toml"]);
    p.bad(".", &["check", "gone.op"], &["gone.op"]);
    p.bad(".", &["build", "hole.op"], &["HOL-4", "opc call holes"]);
    // Checking says what each hole expects (HOL-2).
    p.write("part.op", "fn f(x: u32) -> u64 {\n    let y: u64 = todo(\"large\");\n    return y;\n}\n");
    assert!(p.good(".", &["check", "part.op"]).contains("part.op:2: a hole for \"large\" expects `u64`, with `effects [trap]`; there is x: u32\n0 problems and 1 hole in 1 module"));
    p.bad(".", &["build", "plain.op"], &["main"]);
    p.bad(".", &["run", "plain.op"], &["main"]);
    p.bad(".", &["emit", "--what", "a.op"], &["`opc emit` has no option `--what`"]);
    p.bad(".", &["test", "--native", "--order", "1", "a.op"], &["for the interpreter"]);
    p.bad(".", &["build", "--at", "0x1000", "a.op"], &["without an operating system"]);
    p.bad(".", &["fetch", "--what"], &["opc"]);
    p.bad(".", &["frobnicate"], &["there is no command `frobnicate`; `opc help` shows them all"]);
    p.bad(".", &["chekc", "a.op"], &["`check` is one"]);
    p.bad(".", &["next"], &["`next` is used like this", "next FILE"]);
    let help = p.good(".", &["help", "lint"]);
    assert!(help.contains("lint --list") && !help.contains("fmt FILE"), "{help}");
}

#[test]
fn tests_and_benches_are_listed_as_data() {
    let p = Place::new("lists");
    p.write("a.op", &format!("{HELLO}\n@bench\nfn quick() effects [alloc, block, io, trap] {{\n    bench.measure(\"a number\", fn () -> u32 {{\n        return 2;\n    }});\n}}\n").replace("use std.io;", "use std.bench;\nuse std.io;"));
    let tests: serde_json::Value = serde_json::from_str(&p.good(".", &["test", "--list", "--json", "a.op"])).unwrap();
    assert_eq!(tests["tests"][0], "a.adds");
    let ran: Vec<serde_json::Value> = p.good(".", &["test", "--json", "a.op"]).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(!ran.is_empty());
    let benches: serde_json::Value = serde_json::from_str(&p.good(".", &["bench", "--list", "--json", "a.op"])).unwrap();
    assert_eq!(benches["benches"][0], "a.quick");
    assert_eq!(p.good(".", &["bench", "--list", "a.op"]), "a.quick\n");
    p.good(".", &["bench", "--samples", "3", "--micros", "100", "--save", "one.json", "a.op"]);
    let again = p.good(".", &["bench", "--samples", "3", "--micros", "100", "--against", "one.json", "a.op"]);
    assert!(again.contains("a.quick"), "{again}");
}

#[test]
fn packages_say_what_they_are_as_data() {
    let p = Place::new("data");
    p.good(".", &["new", "--library", "shapes"]);
    p.good(".", &["new", "app"]);
    p.write("shapes/src/lib.op", "/// Reads a byte.\npub fn at(p: &u8) effects [] -> u8 {\n    var x: u8 = 0;\n    unsafe(\"a borrow leads to a value\") {\n        x = core.ptr.Ptr.from(p).read();\n    }\n    return x;\n}\n");
    let manifest = std::fs::read_to_string(p.0.join("shapes/opoka.toml")).unwrap();
    p.write("shapes/opoka.toml", &manifest.replace("unsafe = false", "unsafe = true"));
    p.good("app", &["add", "shapes", "--path", "../shapes"]);
    let tree: serde_json::Value = serde_json::from_str(&p.good("app", &["tree", "--json"])).unwrap();
    assert_eq!((&tree["root"], tree["packages"].as_array().unwrap().len()), (&serde_json::json!("app"), 2), "{tree}");
    assert!(p.good("app", &["tree"]).contains("shapes"));
    let audit: serde_json::Value = serde_json::from_str(&p.good("app", &["audit", "--json"])).unwrap();
    let found = audit["packages"].as_array().unwrap().iter().find(|x| x["name"] == "shapes").unwrap();
    assert_eq!(found["findings"][0]["what"], "unsafe block", "{audit}");
    assert!(p.good("app", &["audit"]).contains("a borrow leads to a value"));
    p.bad("app", &["update", "circles"], &["no dependency `circles`"]);
    p.bad("app", &["update", "--what"], &["--what"]);
    p.bad("app", &["check", "--all-targets"], &["targets"]);
    let manifest = std::fs::read_to_string(p.0.join("app/opoka.toml")).unwrap();
    p.write("app/opoka.toml", &format!("{manifest}\n[build]\ntargets = [\"x86_64-linux\", \"aarch64-linux\"]\n"));
    let both = p.good("app", &["check", "--all-targets"]);
    assert!(both.contains("for x86_64-linux:") && both.contains("for aarch64-linux:"), "{both}");
    p.good("app", &["run"]);
    // From a directory inside of the package, too.
    p.good("app/src", &["test"]);
    p.good("app", &["remove", "shapes"]);
}

#[test]
fn edits_that_do_not_fit_change_nothing() {
    let p = Place::new("edits");
    p.write("a.op", HELLO);
    let edit = |text: &str, args: &[&str]| {
        use std::io::Write;
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_opc")).args(["edit"]).args(args).arg("a.op").current_dir(&p.0).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        let out = c.wait_with_output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
    };
    let (ok, said) = edit("@@ replace-decl a.adds\nfn main() {\n}\n@@ end\n", &[]);
    assert!(!ok && said.contains("nothing was changed"), "{said}");
    let (ok, said) = edit("@@ replace-decl a.gone\nfn gone() {\n}\n@@ end\n", &[]);
    assert!(!ok && said.contains("gone"), "{said}");
    assert_eq!(std::fs::read_to_string(p.0.join("a.op")).unwrap(), HELLO);
    let (ok, said) = edit("@@ delete-decl a.adds\n", &["--dry-run"]);
    assert!(ok, "{said}");
    assert_eq!(std::fs::read_to_string(p.0.join("a.op")).unwrap(), HELLO);
    let (ok, said) = edit("@@ delete-decl a.adds\n", &[]);
    assert!(ok && !std::fs::read_to_string(p.0.join("a.op")).unwrap().contains("adds"), "{said}");
}

/// What the interpreter shows of values when a comparison fails.
#[test]
fn values_of_each_kind_are_shown() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/failing");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_opc")).args(["test", "values.op"]).current_dir(&root).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), std::fs::read_to_string(root.join("values.txt")).unwrap());
    assert!(!out.status.success());
}

/// A function that needs itself for larger and larger types would need code without end.
#[test]
fn types_that_only_grow_are_refused() {
    let p = Place::new("grow");
    for step in ["f[(T, T)]((x, x), n - 1)", "f[Option[T]](Option.some(x), n - 1)"] {
        p.write("a.op", &format!("fn f[T: Copy](x: T, n: u32) -> u32 {{\n    if n == 0 {{\n        return 0;\n    }}\n    return {step};\n}}\n\n@test\nfn t() {{\n    assert(f(1_u8, 3) == 0);\n}}\n"));
        // The interpreter makes only what runs.
        p.good(".", &["test", "a.op"]);
        p.bad(".", &["test", "--native", "a.op"], &["`a.f` is needed for a type with more than 100 levels", "TYP-36"]);
    }
    p.write("b.op", "struct Deep[T] {\n    x: T,\n    more: Option[Box[Deep[(T, T)]]],\n}\n\n@test\nfn t() {\n    let d: Deep[u8] = Deep(x: 1, more: Option.none);\n    assert(d.x == 1);\n}\n");
    p.bad(".", &["test", "--native", "b.op"], &["`b.Deep` is needed for a type", "at b:1:1"]);
}

/// A module with functions that are not worth inlining, and one that calls them.
fn many(m: usize, count: usize, factor: usize) -> String {
    let mut out = String::from("//! One of several.\n\n");
    for i in 0..count {
        let k = (m * count + i) * 2 + factor;
        out += &format!("@inline(never)\nfn f{i}(v: Span[u32]) -> u32 {{\n    var sum: u32 = {k};\n    for x in v {{\n        sum = sum.rotate_left(3) ^ (*x % {});\n        if sum % 7 == 0 {{\n            sum = sum.wrapping_mul({k});\n        }}\n    }}\n    return sum;\n}}\n\n", k + 1);
    }
    let calls: String = (0..count).map(|i| format!("    sum ^= f{i}(v);\n")).collect();
    out + &format!("pub fn run{m}(v: Span[u32]) -> u32 {{\n    var sum: u32 = 0;\n{calls}    return sum;\n}}\n")
}

#[test]
fn large_programs_are_built_in_parts_and_only_what_changed_again() {
    let p = Place::new("parts");
    let names: Vec<String> = (0..4).map(|m| format!("m{m}.op")).collect();
    names.iter().enumerate().for_each(|(m, n)| p.write(n, &many(m, 120, 1)));
    let uses: String = (0..4).map(|m| format!("use m{m}.run{m};\n")).collect();
    let calls: String = (0..4).map(|m| format!("    sum ^= run{m}(v.span());\n")).collect();
    p.write("main.op", &format!("{uses}use std.io;\n\nfn main() effects [io, trap] {{\n    let v: [u32; 3] = [1, 20, 300];\n    var sum: u32 = 0;\n{calls}    io.println(f\"{{sum}}\");\n}}\n"));
    let files: Vec<&str> = names.iter().map(String::as_str).chain(["main.op"]).collect();
    let build = |options: &[&str], out: &str| p.good(".", &[&["build", "--times", "-o", out], options, &files[..]].concat());
    let says = |out: &str| String::from_utf8(std::process::Command::new(p.0.join(out)).output().unwrap().stdout).unwrap();
    let bytes = |out: &str| std::fs::read(p.0.join(out)).unwrap();
    let interpreted = p.good(".", &[&["run"], &files[..]].concat());
    for options in [&[][..], &["--release"], &["--release", "--backend", "cranelift"]] {
        let first = build(options, "a");
        assert!(first.contains("make machine code") && says("a") == interpreted, "{options:?}: {first}");
        // Nothing has changed.
        let again = build(options, "b");
        assert!(again.contains("find what an earlier build has made") && !again.contains("lower to LIR"), "{options:?}: {again}");
        assert!(bytes("a") == bytes("b"), "{options:?} gives other bytes the second time");
    }
    // It is the same without what has been kept.
    p.good(".", &["clean"]);
    build(&["--release"], "b");
    build(&["--release", "--backend", "cranelift"], "c");
    assert!(bytes("a") == bytes("c") && says("b") == interpreted);
    // Something else in one of the files makes another program, and going back gives the first one.
    p.write("m2.op", &many(2, 120, 3));
    let changed = p.good(".", &[&["run"], &files[..]].concat());
    let other = build(&["--release"], "d");
    assert!(other.contains("lower to LIR") && changed != interpreted && says("d") == changed, "{other}");
    // Most functions are as they were, and the program is the one that a build from nothing makes.
    let line = other.lines().find(|l| l.contains("as an earlier build has optimised them")).unwrap();
    let n: Vec<usize> = line.split_whitespace().filter_map(|w| w.parse().ok()).collect();
    assert!(n[0] * 2 > n[1] && n[0] < n[1], "{line}");
    p.good(".", &["clean"]);
    build(&["--release"], "c");
    assert!(bytes("c") == bytes("d"), "what was kept has made another program");
    p.write("m2.op", &many(2, 120, 1));
    build(&["--release"], "d");
    assert!(bytes("b") == bytes("d"));
}
