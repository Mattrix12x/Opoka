//! Programs for WebAssembly with 64-bit addresses, as browsers run them. Node stands in for the browser. What they
//! write and how they end is what the same programs do elsewhere.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().expect("the repository")
}
fn node(script: &str) -> String {
    format!("node --experimental-wasm-memory64 {}", root().join("tests/browser").join(script).display())
}

/// Whether Node, and what links WebAssembly, are here.
fn is_there() -> bool {
    let has = |p: &str, a: &[&str]| Command::new(p).args(a).output().is_ok_and(|o| o.status.success());
    let there = has("node", &["--experimental-wasm-memory64", "--version"]) && has("wasm-ld", &["--version"]) && opoka_codegen_llvm::available().is_ok();
    if !there {
        println!("WebAssembly is not tested: Node with 64-bit addresses, `clang` or `wasm-ld` is missing");
    }
    there
}

fn opc(args: &[&str]) -> (i32, String) {
    let done = Command::new("timeout").arg("400").arg(env!("CARGO_BIN_EXE_opc")).env("OPC_CACHE", "off").env("OPC_RUNNER", node("host.mjs")).current_dir(root().join("tests")).args(args).output().expect("opc runs");
    (done.status.code().expect("a status"), String::from_utf8([done.stderr, done.stdout].concat()).expect("UTF-8"))
}

/// A directory for the files of one test.
struct Place(PathBuf);
impl Place {
    fn new(name: &str) -> Place {
        let dir = std::env::temp_dir().join(format!("opc-browser-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("writable");
        Place(dir)
    }
    fn name(&self, file: &str) -> String {
        self.0.join(file).to_str().expect("UTF-8").into()
    }
    fn write(&self, file: &str, text: &str) -> String {
        std::fs::write(self.0.join(file), text).expect("writable");
        self.name(file)
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const WAYS: [&[&str]; 2] = [&["--native"], &["--release"]];

#[test]
fn programs_without_a_system_run_in_a_browser() {
    if !is_there() {
        return;
    }
    let all: [(&[&str], &str); 3] = [
        (&["hello.op"], "hello from nowhere\nsum 10\n253\n254\n255\ntrap: addition overflows at hello:16:9\n"),
        (&["bump.op", "heap.op"], "0 times 0 is 0\n1 times 1 is 1\n2 times 2 is 4\n3 times 3 is 9\n4 times 4 is 16\n0.3333333333333333 48611766702991209066196372490252601636 636\n1024\n2048\n4096\n8192\n16384\n32768\n65536\n131072\ntrap: out of memory\n"),
        (&["bump.op", "library.op"], "{\"name\":\"żaba\",\"values\":[1.0,2.5]}\nŻABA\ntrue 900\nba7816bf8f01cfea\n2.6852288201653356 2001-09-09T01:46:40Z\n[6, 14, 23]\nthe end\n"),
    ];
    for (files, want) in all {
        for way in WAYS {
            let files: Vec<String> = std::iter::once(&"board.op").chain(files).map(|f| format!("freestanding/{f}")).collect();
            let args: Vec<&str> = ["run", "--target", "wasm64-none"].into_iter().chain(way.iter().copied()).chain(files.iter().map(String::as_str)).collect();
            assert_eq!(opc(&args), (0, want.to_string()), "{way:?} {files:?}");
        }
    }
}

/// Every test of the language in `tests/run`, all of a file in one program.
#[test]
fn the_tests_of_the_language_pass() {
    if !is_there() {
        return;
    }
    let place = Place::new("run");
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join("tests/run")).expect("there").flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "op")).collect();
    files.sort();
    let mut count = 0;
    let programs: Vec<(String, usize)> = files.iter().map(|path| {
        let (path, tests) = (path.file_name().expect("a name").to_str().expect("UTF-8"), one_program(&std::fs::read_to_string(path).expect("a text")));
        count += tests.1;
        (place.write(path, &tests.0), tests.1)
    }).collect();
    assert!(count > 300, "only {count} tests");
    let wrong: Vec<String> = opoka_target::together(programs, |_, (file, tests)| {
        WAYS.iter().filter_map(|way| {
            let seen = opc(&[&["run", "--target", "wasm64-none"], *way, &["freestanding/board.op", "freestanding/bump.op", &file]].concat());
            (seen != (0, format!("{tests} tests\n"))).then(|| format!("{file} {way:?}: {seen:?}"))
        }).collect::<Vec<_>>()
    }).into_iter().flatten().collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A program that calls each test of a file, and how many there are.
fn one_program(text: &str) -> (String, usize) {
    let lines: Vec<&str> = text.lines().collect();
    let mut calls = Vec::new();
    for (i, _) in lines.iter().enumerate().filter(|l| *l.1 == "@test") {
        let head = lines[i..].iter().find_map(|l| l.trim_start_matches("pub ").strip_prefix("fn ")).expect("a test is a function");
        let name = head.split('(').next().expect("a name");
        let fails = if head.contains(" fails ") { " catch _ => { tell(\"it failed\\n\"); leave_all(1); }" } else { "" };
        calls.push(format!("    {name}(){fails};\n"));
    }
    let after_comment = lines.iter().take_while(|l| l.starts_with("//!") || l.is_empty()).count();
    let (first, uses): (Vec<&str>, Vec<&str>) = (lines[..after_comment].to_vec(), vec!["use board.leave as leave_all;", "use board.write as tell;"]);
    let first_use = lines.get(after_comment).is_some_and(|l| l.starts_with("use "));
    let mut out = [first, uses, if first_use { vec![] } else { vec![""] }, lines[after_comment..].to_vec()].concat().join("\n").replace("\n@test\n", "\n@allow(unused_item, \"it is a test\")\n");
    out += &format!("\n\n@trap_handler\nfn trapped_here(report: &core.trap.TrapReport) effects [io] -> never {{\n    tell(report.what);\n    tell(\" at \");\n    tell(report.place);\n    leave_all(1);\n}}\n\n@entry\nfn begin_all() effects [alloc, block, io, trap] -> never {{\n{}    tell(\"{} tests\\n\");\n    leave_all(0);\n}}\n", calls.concat(), calls.len());
    (out, calls.len())
}

#[test]
fn values_travel_to_c_and_back() {
    if !is_there() {
        return;
    }
    let place = Place::new("values");
    for level in ["-O0", "-O2"] {
        let object = place.name("values.o");
        let c = Command::new("clang").args(["--target=wasm64", level, "-c", "-o", &object]).arg(root().join("tests/ffi/values/values.c")).output().expect("clang runs");
        assert!(c.status.success(), "{}", String::from_utf8_lossy(&c.stderr));
        let want: String = ["one", "nested", "pair", "mixed", "large", "either", "whole", "wide", "three", "both", "point", "short", "not", "many", "calls", "c asks"].iter().map(|n| format!("{n}: right\n")).collect();
        for way in WAYS {
            let seen = opc(&[&["run", "--target", "wasm64-none"], way, &["freestanding/board.op", "ffi/values/values.op", &object]].concat());
            assert_eq!(seen, (0, want.clone()), "{level} {way:?}");
        }
    }
}

#[test]
fn hints_work_without_assembly() {
    if is_there() {
        for way in WAYS {
            assert_eq!(opc(&[&["run", "--target", "wasm64-none"], way, &["freestanding/board.op", "browser/hint.op"]].concat()), (0, "499500 right\n".to_string()));
        }
    }
}

/// A module has no start. The page calls what it exports, and one that calls itself without an end only ends itself.
#[test]
fn a_page_loads_a_module() {
    if !is_there() {
        return;
    }
    let place = Place::new("module");
    let out = place.name("module.wasm");
    for way in [&[][..], &["--release"]] {
        assert_eq!(opc(&[&["build", "--shared", "--target", "wasm64-none", "-o", &out], way, &["browser/module.op"]].concat()), (0, String::new()));
        let words = node("page.mjs");
        let mut words = words.split(' ');
        let done = Command::new(words.next().expect("node")).args(words).arg(&out).output().expect("node runs");
        let said = String::from_utf8([done.stdout, done.stderr].concat()).expect("UTF-8");
        assert_eq!(said, "memory frame deep\nshown 0.5\nshown 1\nshown 1.5\ntoo deep\n", "{way:?}");
    }
    // The same source makes the same bytes.
    let first = std::fs::read(&out).expect("made");
    opc(&["build", "--shared", "--target", "wasm64-none", "--release", "-o", &out, "browser/module.op"]);
    assert!(first == std::fs::read(&out).expect("made"));
}

/// The package `page` of `web/`, with Node in the place of `web/host.js`: memory, keys, what is kept, and a mistake at the end. And the
/// example is right.
#[test]
fn the_package_for_pages_works() {
    if !is_there() {
        return;
    }
    let place = Place::new("page");
    let out = place.name("memory.wasm");
    let want = "0 numbers are wrong\nnothing is kept\nżaba 42\nmemory is used again\n\
        1 after 0.25: true true false, the mouse at 30.0 40.0 went 11.0, the last key false, typed  again\n\
        2 after 0.25: false false true, the mouse at 30.0 40.0 went 0.0, the last key true, typed \n\
        3 after 0.25: false false false, the mouse at 30.0 40.0 went 0.0, the last key true, typed ż🐍\n\
        4 after 0.25: true true false, the mouse at 30.0 40.0 went 0.0, the last key true, typed  again\n\
        index out of bounds at alloc.vec:";
    for way in [&[][..], &["--release"]] {
        assert_eq!(opc(&[&["build", "--shared", "--target", "wasm64-none", "-o", &out], way, &["browser/memory"]].concat()), (0, String::new()));
        let script = node("memory.mjs");
        let mut words = script.split(' ');
        let done = Command::new(words.next().expect("node")).args(words).arg(&out).arg(root().join("web/host.js")).output().expect("node runs");
        let said = String::from_utf8([done.stdout, done.stderr].concat()).expect("UTF-8");
        assert!(said.starts_with(want), "{way:?}\n{said}");
    }
    for example in ["../web/waves", "../web/heap", "../web/tones"] {
        let (status, said) = opc(&["build", "--shared", "--target", "wasm64-none", "--release", "-o", &out, example]);
        assert_eq!((status, said.as_str()), (0, ""));
    }
}

/// `web/solid` and `web/flat` for the machine of the tests. In `windows.rs`, they have to calculate the same numbers.
#[test]
fn letters_and_solid_things_are_as_they_should_be() {
    if !is_there() {
        return;
    }
    for (package, count) in [("../web/solid", 12), ("../web/flat", 3), ("../web/tone", 10)] {
        let done = Command::new(env!("CARGO_BIN_EXE_opc")).env("OPC_CACHE", "off").current_dir(root().join("tests")).args(["test", "--release", package]).output().expect("opc runs");
        let said = String::from_utf8_lossy(&done.stdout);
        assert!(done.status.success() && said.ends_with(&format!("\n{count} passed, 0 failed\n")), "{said}");
    }
}

/// The compiler in Opoka runs inside of a module (`opc.live`), with the stack that a browser has: texts are checked and run, and no text ends
/// it.
#[test]
fn opoka_runs_inside_of_a_page() {
    if !is_there() {
        return;
    }
    let place = Place::new("live");
    let out = place.name("live.wasm");
    assert_eq!(opc(&["build", "--shared", "--target", "wasm64-none", "--release", "--stack", "33554432", "-o", &out, "browser/live"]), (0, String::new()));
    let script = node("live.mjs");
    let mut words = script.split(' ');
    let done = Command::new(words.next().expect("node")).args(words).arg(&out).output().expect("node runs");
    let said = String::from_utf8([done.stdout, done.stderr].concat()).expect("UTF-8");
    let want = std::fs::read_to_string(root().join("tests/browser/live.txt")).expect("there");
    assert_eq!(said, want);
}

#[test]
fn what_webassembly_does_not_have_is_refused() {
    let place = Place::new("refused");
    let handler = "\n@trap_handler\nfn trapped(report: &core.trap.TrapReport) effects [io] -> never {\n    loop {\n    }\n}\n";
    let entry = "\n@entry\nfn begin() -> never {\n    loop {\n    }\n}\n";
    let plain = format!("{handler}{entry}");
    let cases: Vec<(&[&str], String, &str)> = vec![
        (&["--shared"], "@export(\"f\")\nextern \"c\" fn f() effects [] {\n}\n".into(), "a program for wasm64-none has a function marked `@trap_handler`, of the type `fn(report: &core.trap.TrapReport) effects [io] -> never` (ATT-8)"),
        (&[], format!("fn f() effects [io] {{\n    unsafe(\"it does nothing\") {{\n        asm(\"nop\");\n    }}\n}}\n{plain}").replace("fn begin() -> never {\n", "fn begin() effects [io] -> never {\n    f();\n"), "WebAssembly has no registers, and this compiler takes no assembly for it"),
        (&[], format!("@interrupt\nfn tick() effects [] {{\n}}\n{plain}"), "nothing interrupts a program on wasm64-none"),
        (&[], format!("use std.io;\n{plain}"), "`std` needs an operating system, and this program is for wasm64-none"),
        (&["--backend", "cranelift"], plain.clone(), "Cranelift makes no code for wasm64-none; LLVM does"),
        (&["--at", "4096"], plain.clone(), "a program for wasm64-none has a memory of its own, so `--at` and `--script` have no meaning for it; `--stack` has"),
    ];
    for (options, text, want) in cases {
        let file = place.write("p.op", &text);
        let (status, said) = opc(&[&["build", "--target", "wasm64-none", "-o", &place.name("p.wasm")], options, &[&file]].concat());
        assert!(status != 0 && said.contains(want), "{options:?} {text}\n{said}");
    }
}
