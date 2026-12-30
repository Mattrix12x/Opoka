//! Runs Opoka programs in the interpreter and as machine code, and compares what they do.

use opoka_link::{runner, Tools};
use opoka_target::{System, Target, TARGETS};
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().expect("the repository")
}

/// The Opoka files and packages of a directory, sorted.
fn files(dir: &str) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(root().join(dir)).expect("the directory exists");
    let mut all: Vec<PathBuf> = entries.map(|e| e.expect("readable").path()).filter(|p| p.extension().is_some_and(|x| x == "op") || p.is_dir()).collect();
    all.sort();
    assert!(!all.is_empty(), "{dir} has no programs");
    all
}

/// What a program wrote and how it ended.
#[derive(PartialEq, Debug)]
struct Seen {
    out: String,
    err: String,
    status: i32,
}

fn opc(args: &[&str], file: &Path) -> Seen {
    opc_with("off", args, file)
}

/// Runs `opc` with a directory for what it keeps, or `off`.
fn opc_with(cache: &str, args: &[&str], file: &Path) -> Seen {
    let done = Command::new(env!("CARGO_BIN_EXE_opc")).env("OPC_CACHE", cache).args(args).arg(file).output().expect("opc runs");
    let text = |b: Vec<u8>| String::from_utf8(b).expect("UTF-8");
    // QEMU adds a line of its own when a program ends with a signal.
    let err = text(done.stderr).split_inclusive('\n').filter(|l| !l.starts_with("qemu: uncaught target signal")).collect();
    Seen { out: text(done.stdout), err, status: done.status.code().expect("a status") }
}

/// The ways to machine code: as it is, and optimised by each backend. Without a Clang, there are only two.
fn ways() -> Vec<Vec<&'static str>> {
    let mut all = vec![vec!["--native"], vec!["--release", "--backend", "cranelift"]];
    match opoka_codegen_llvm::available() {
        Ok(_) => all.push(vec!["--release", "--backend", "llvm"]),
        Err(e) => println!("LLVM is not tested: {e}"),
    }
    all
}

/// The other machines whose programs this one can link and run.
fn others() -> Vec<&'static Target> {
    TARGETS.iter().filter(|t| t.system == System::Linux && **t != *Target::host()).filter(|t| {
        let there = Tools::of(t).and_then(|_| runner(t, Path::new("")));
        there.as_ref().err().iter().for_each(|e| println!("{t} is not tested: {e}"));
        there.is_ok()
    }).collect()
}

/// The same ways for each machine.
fn everywhere() -> Vec<Vec<&'static str>> {
    let mut all = ways();
    for t in others() {
        all.extend(ways().into_iter().map(|w| [vec!["--target", t.name, "--native"], w].concat()));
    }
    all
}

/// Runs a command in the interpreter and as machine code, which must agree.
fn both(command: &str, file: &Path) -> Seen {
    let mut interpreted = opc(&[command], file);
    // It knows more about a trap than machine code does.
    let more = ["  called from ", "  left:  ", "  right: "];
    let plain = |text: &str| -> String { text.split_inclusive('\n').filter(|l| !more.iter().any(|m| l.starts_with(m) || l.strip_prefix("  ").is_some_and(|l| l.starts_with(m)))).collect() };
    (interpreted.out, interpreted.err) = (plain(&interpreted.out), plain(&interpreted.err));
    for way in everywhere() {
        let native = opc(&[&[command][..], &way].concat(), file);
        assert_eq!(interpreted, native, "the interpreter (left) and {way:?} (right) differ for {}", file.display());
    }
    interpreted
}

#[test]
fn tests_pass_both_ways() {
    let mut all = files("tests/run");
    // The example programs that need nothing this compiler lacks.
    all.extend(["concurrency", "contracts", "effects", "errors", "geometry", "ownership", "strings", "traits"].map(|n| root().join(format!("specification/examples/{n}.op"))));
    all.iter().for_each(|f| passes(f));
}

/// Every test of a program passes, in the interpreter and as machine code.
fn passes(file: &Path) {
    let seen = both("test", file);
    assert_eq!((seen.status, seen.err.as_str()), (0, ""), "{}:\n{}", file.display(), seen.out);
    assert!(seen.out.ends_with(" passed, 0 failed\n") && !seen.out.starts_with("0 passed"), "{}:\n{}", file.display(), seen.out);
}

/// The packages that come with the library.
#[test]
fn packages_do_the_same_everywhere() {
    files("tests/packages").iter().for_each(|f| passes(f));
}

/// Threads, locks, channels and tasks. The interpreter runs each test in many orders.
#[test]
fn threads_and_tasks_do_the_same_everywhere() {
    files("tests/hosted").iter().for_each(|f| passes(f));
}

/// What goes wrong between threads: the interpreter finds it, if only in some orders, and says what the comment gives.
#[test]
fn mistakes_between_threads_are_found() {
    for file in files("tests/races") {
        let expected = comments(&file);
        let seen = opc(&["test"], &file);
        let starts = ["undefined behaviour: ", "trap: ", "the program is stuck"];
        let said: Vec<&str> = seen.out.lines().map(str::trim_start).filter(|l| starts.iter().any(|s| l.starts_with(s))).collect();
        assert_eq!(said.len(), expected.len(), "{}: {}{}", file.display(), seen.out, seen.err);
        assert!(said.iter().zip(&expected).all(|(s, e)| s.starts_with(e.as_str())), "{}: {said:?}", file.display());
        // The order that it names goes wrong again.
        let named = seen.out.lines().find_map(|l| l.split_once("`--order ")?.1.split_once('`')).expect("one only goes wrong in some orders").0;
        let again = opc(&["test", "--order", named], &file);
        let test = seen.out.lines().map(str::trim_start).find(|l| l.contains("goes wrong if its threads run in another order")).and_then(|l| l.split(' ').next()).expect("its name");
        assert!(again.out.contains(&format!("test {test} ... FAILED\n")), "{}", again.out);
    }
}

/// What unsafe code must not do: the interpreter stops at each kind, and says what the comment gives.
#[test]
fn undefined_behaviour_is_noticed() {
    for file in files("tests/undefined") {
        let expected = comments(&file);
        let seen = opc(&["test"], &file);
        let said: Vec<&str> = seen.out.lines().map(str::trim_start).filter(|l| l.starts_with("undefined behaviour: ")).collect();
        assert_eq!(said, expected, "{}", seen.out);
        assert!(seen.out.contains("\n0 passed, "), "{}", seen.out);
    }
}

/// What the comments of the tests in a file say, each in the line above its test.
fn comments(file: &Path) -> Vec<String> {
    let source = std::fs::read_to_string(file).expect("readable");
    let pairs = source.lines().zip(source.lines().skip(1)).filter(|x| x.1 == "@test");
    pairs.map(|(comment, _)| comment.strip_prefix("/// ").expect("a comment says what goes wrong").to_string()).collect()
}

/// QEMU lets a store with the strongest order and a load after it trade places, which ARM does not. A C
/// program does the same in it, whichever compiler made it (`docs/TARGETS.md`).
const WRONG_IN_QEMU: &str = "test threads.accesses_have_one_order ... FAILED\n";

/// What only machine code can do, such as assembly, and threads without the library.
#[test]
fn native_tests_pass() {
    let seen = opc(&["test"], &root().join("tests/native/threads.op"));
    assert_eq!((seen.status, seen.err.as_str()), (0, ""), "{}", seen.out);
    for file in files("tests/native") {
        for way in everywhere() {
            let seen = opc(&[&["test"][..], &way].concat(), &file);
            let fine = seen.status == 0 && seen.out.contains(" 0 failed") && !seen.out.starts_with("0 passed");
            let emulator = way.contains(&"--target") && seen.out.contains(WRONG_IN_QEMU) && seen.out.ends_with("\n2 passed, 1 failed\n");
            assert!(fine || emulator, "{}: {way:?}: {seen:?}", file.display());
        }
    }
    // The specification's example for hardware has no tests, and exports a function.
    let object = scratch("hardware.o", "");
    let seen = opc(&["build", "--object", "-o", object.to_str().expect("UTF-8")], &root().join("specification/examples/hardware.op"));
    assert_eq!((seen.status, seen.err.as_str()), (0, ""));
    assert!(std::fs::read(&object).expect("made").starts_with(b"\x7fELF"));
    std::fs::remove_dir_all(object.parent().expect("its directory")).expect("removed");
}

/// What needs more memory than there is gets a message or a trap. It stops neither the compiler nor the
/// interpreter, and never leads to an address outside of what it is for.
#[test]
fn what_is_too_large_is_said() {
    let program = |start: &str, line: &str| scratch("large.op", &format!("{start}\nfn main() effects [alloc, trap] {{\n    {line}\n}}\n"));
    let gone = |file: &Path| std::fs::remove_dir_all(file.parent().expect("its directory")).expect("removed");

    let file = program("static T: [u8; 5000000000] = [0; 5000000000];\n", "assert(T[4999999999] == 0);");
    let seen = both("run", &file);
    assert_eq!(seen.status, 2);
    assert!(seen.err.starts_with("error[LIMIT]: `T` has no value: this needs more memory than the 1073741824 bytes that the interpreter has"), "{}", seen.err);
    gone(&file);

    let file = program("use alloc.vec.Vec;\n", "let v: Vec[u64] = Vec.with_capacity(1 << 40);\n    assert(v.len() == 0);");
    // Optimised, the program needs no memory, because it uses none (MEM-28).
    for way in ["run", "--native"] {
        let seen = opc(if way == "run" { &["run"] } else { &["run", "--native"] }, &file);
        assert!(seen.status == 134 && seen.err.starts_with("trap: out of memory\n"), "{seen:?}");
    }
    gone(&file);

    // A stack that is too small for its first function, and one that is used up step by step. Machine
    // code goes through a large frame page by page, so it cannot get past the page that guards the end.
    let file = program("", "let t: [u8; 5000000000] = [0; 5000000000];\n    assert(t[4999999999] == 0);");
    let seen = opc(&["run"], &file);
    assert_eq!((seen.status, seen.err.as_str()), (134, "trap: stack exhausted\n  at large.main\n"));
    let seen = opc(&["run", "--native"], &file);
    assert_eq!((seen.status, seen.err.as_str()), (2, "opc: `[u8; 5000000000]` has 5000000000 bytes, and this compiler makes values of at most 1073741824\n"));
    gone(&file);
    let file = program("", "assert(deep(1000000) > 0);");
    let text = std::fs::read_to_string(&file).expect("written");
    let deep = "\nfn deep(n: u64) effects [trap] -> u64 {\n    var room: [u8; 100000] = [1; 100000];\n    room[usize.truncate(n % 100000)] = 2;\n    if n == 0 {\n        return 0;\n    }\n    return deep(n - 1) + u64.from(room[5]);\n}\n";
    std::fs::write(&file, text + deep).expect("written");
    let seen = opc(&["run", "--native"], &file);
    assert_eq!((seen.status, seen.out.as_str()), (139, ""));
    gone(&file);
}

/// Each test in these files traps, with the text that its comment gives.
#[test]
fn traps_say_what_is_wrong() {
    for file in files("tests/traps") {
        let expected: Vec<String> = comments(&file).iter().map(|c| format!("trap: {c}")).collect();
        let seen = both("test", &file);
        let traps: Vec<&str> = seen.out.lines().map(str::trim_start).filter(|l| l.starts_with("trap: ")).collect();
        assert_eq!(traps, expected, "{}", file.display());
        assert!(seen.out.ends_with(&format!("\n0 passed, {} failed\n", expected.len())), "{}", seen.out);
    }
}

/// The example programs do what the files beside them say: standard output, standard error, status.
#[test]
fn programs_do_what_is_recorded() {
    for file in files("examples") {
        let seen = both("run", &file);
        let text = format!("{}--- standard error\n{}--- status {}\n", seen.out, seen.err, seen.status);
        let record = file.with_extension("out");
        if std::env::var("OPC_RECORD").is_ok() {
            std::fs::write(&record, &text).expect("writable");
        }
        let expected = std::fs::read_to_string(&record).unwrap_or_else(|_| panic!("{} is missing; run with OPC_RECORD=1 and check it", record.display()));
        assert_eq!(text, expected, "{}", file.display());
    }
}

/// Building twice gives the same bytes (TD-021), also when the code comes from an earlier build.
#[test]
fn builds_are_reproducible() {
    let dir = std::env::temp_dir().join(format!("opc-reproducible-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("writable");
    let cache = dir.join("cache");
    for file in files("examples") {
        let build = |name: &str, cache: &str| {
            let out = dir.join(name);
            let seen = opc_with(cache, &["build", "-o", out.to_str().expect("UTF-8")], &file);
            assert_eq!(seen, Seen { out: String::new(), err: String::new(), status: 0 });
            std::fs::read(out).expect("built")
        };
        let cache = cache.to_str().expect("UTF-8");
        let first = build("first", "off");
        for (name, cache) in [("second", "off"), ("cold", cache), ("warm", cache)] {
            assert!(build(name, cache) == first, "{} was built differently the {name} time", file.display());
        }
    }
    // Optimised builds too, whatever the result is called.
    for way in everywhere() {
        let build = |name: &str| {
            let out = dir.join(name);
            assert_eq!(opc(&[&["build"][..], &way, &["-o", out.to_str().expect("UTF-8")]].concat(), &root().join("examples/calculator.op")).status, 0);
            std::fs::read(out).expect("built")
        };
        assert!(build("one") == build("another"), "{way:?} gives another result the second time");
    }
    assert!(std::fs::read_dir(&cache).expect("something was kept").count() > 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// C calls Opoka functions, which call C functions and use C data (FFI-1 to FFI-5).
#[test]
fn c_and_opoka_call_each_other() {
    let dir = std::env::temp_dir().join(format!("opc-ffi-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("writable");
    let (object, program) = (dir.join("shapes.o"), dir.join("program"));
    for way in everywhere() {
        let seen = opc(&[&["build"][..], &way, &["--object", "-o", object.to_str().expect("UTF-8")]].concat(), &root().join("tests/ffi/shapes.op"));
        assert_eq!(seen, Seen { out: String::new(), err: String::new(), status: 0 });
        let target = if way[0] == "--target" { Target::named(way[1]).expect("known") } else { Target::host() };
        let cc = Tools::of(target).expect("a C compiler").command().arg("-o").arg(&program).arg(root().join("tests/ffi/main.c")).arg(&object).arg("-lm").output().expect("it runs");
        assert!(cc.status.success() && cc.stderr.is_empty(), "{}", String::from_utf8_lossy(&cc.stderr));
        let out = runner(target, &program).expect("an emulator").output().expect("it runs");
        // The sums, and one that leaves out the numbers that a `false` turns off.
        assert_eq!(String::from_utf8_lossy(&out.stdout), "2147483650\n1099511687915.750\n5.000\n55029\n59907 59907\n999999999802 20 42\n", "{way:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A C program uses two libraries, which share a module and show only what they export.
#[test]
fn c_uses_libraries() {
    let dir = std::env::temp_dir().join(format!("opc-library-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("writable");
    let (from, program) = (root().join("tests/ffi/library"), dir.join("program"));
    for way in everywhere() {
        let target = if way[0] == "--target" { Target::named(way[1]).expect("known") } else { Target::host() };
        for (kind, ending) in [("--shared", "so"), ("--archive", "a")] {
            let libraries = ["first", "second"].map(|name| {
                let out = dir.join(format!("lib{name}.{ending}"));
                let (parts, to) = (from.join("parts.op"), out.to_str().expect("UTF-8"));
                let seen = opc(&[&["build"][..], &way, &[kind, "-o", to, parts.to_str().expect("UTF-8")]].concat(), &from.join(format!("{name}.op")));
                assert_eq!(seen, Seen { out: String::new(), err: String::new(), status: 0 }, "{way:?} {kind} {name}");
                out
            });
            let cc = Tools::of(target).expect("a C compiler").command().arg("-o").arg(&program).arg(from.join("main.c")).args(&libraries).arg("-lm").arg(format!("-Wl,-rpath,{}", dir.display())).output().expect("it runs");
            assert!(cc.status.success() && cc.stderr.is_empty(), "{way:?} {kind}: {}", String::from_utf8_lossy(&cc.stderr));
            let out = runner(target, &program).expect("an emulator").output().expect("it runs");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "   1/0.125  -20/-2.5  300/37.5\n5\n5 3\n", "{way:?} {kind}");
        }
        let symbols = Command::new("readelf").args(["-W", "--dyn-syms"]).arg(dir.join("libfirst.so")).output().expect("binutils are installed with the C compiler");
        let text = String::from_utf8_lossy(&symbols.stdout).into_owned();
        // The number, the value, the size, the kind, who sees it, how, where it is, and its name.
        let mut shown: Vec<&str> = text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).filter(|w| w.len() == 8 && w[4] == "GLOBAL" && w[6] != "UND").map(|w| w[7]).collect();
        shown.sort();
        assert_eq!(shown, ["first_count", "first_describe"], "{way:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Debuggers find the lines and the functions of a program.
#[test]
fn debug_information_names_lines_and_functions() {
    let dir = std::env::temp_dir().join(format!("opc-debug-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("writable");
    let program = dir.join("program");
    // `return a.checked_mul(b) orelse fail Problem.too_large;` and the library's `Vec` or `Box`.
    let source = std::fs::read_to_string(root().join("examples/calculator.op")).expect("readable");
    let line = 1 + source.lines().position(|l| l.contains("a.checked_mul(b)")).expect("the line is there");
    for target in [vec![Target::host()], others()].concat() {
        opc(&["build", "--target", target.name, "-o", program.to_str().expect("UTF-8")], &root().join("examples/calculator.op"));
        let dump = |what: &str| {
            let out = Command::new("readelf").arg(what).arg(&program).output().expect("binutils are installed with the C compiler");
            assert!(out.stderr.is_empty(), "{target}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let (info, lines, frames) = (dump("--debug-dump=info"), dump("--debug-dump=decodedline"), dump("--debug-dump=frames"));
        assert!(info.contains("calculator.evaluate") && info.contains("calculator.Parser.number"));
        assert!(lines.lines().any(|l| l.contains("calculator.op") && l.split_whitespace().nth(1) == Some(&line.to_string())), "{target}: line {line} has no code");
        assert!(info.matches("DW_TAG_subprogram").count() > 30 && frames.matches("FDE").count() > 30);
        assert!(!dump("-d").contains("TEXTREL"));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Writes a file in a new directory of its own.
fn scratch(name: &str, text: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("opc-programs-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let file = dir.join(name);
    std::fs::write(&file, text).expect("a file");
    file
}

/// Whatever a program is, its LIR as text is the same program.
#[test]
fn lir_as_text_is_the_program() {
    for file in files("examples").iter().filter(|f| f.is_file()) {
        let lir = opc(&["emit"], file);
        assert_eq!((lir.status, lir.err.as_str()), (0, ""), "{}", file.display());
        let text = scratch("program.lir", &lir.out);
        assert_eq!(opc(&["emit"], &text).out, lir.out, "{} is written in another way the second time", file.display());
        assert_eq!(opc(&["check"], &text).status, 0);
        assert_eq!(opc(&["run"], &text), opc(&["run", "--native"], file), "{}", file.display());
        std::fs::remove_dir_all(text.parent().expect("its directory")).expect("removed");
    }
}

/// `opc emit … | head` ends quietly.
#[test]
fn output_that_nobody_reads_is_no_problem() {
    use std::process::Stdio;
    for command in [&["emit", "--tests"][..], &["fmt"]] {
        let mut opc = Command::new(env!("CARGO_BIN_EXE_opc"));
        opc.env("OPC_CACHE", "off").args(command).arg(root().join("tests/run/generic.op")).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = opc.spawn().expect("opc runs");
        drop(child.stdout.take());
        let done = child.wait_with_output().expect("it ends");
        assert_eq!((done.status.code(), String::from_utf8_lossy(&done.stderr).as_ref()), (Some(141), ""));
    }
}

#[test]
fn problems_in_lir_have_a_place() {
    let file = scratch("bad.lir", "lir 1\nfn @f (v0: i32) -> i64 {\nb0:\n  v1 = add i32 v0, v0\n  return v1\n}\n");
    let seen = opc(&["check"], &file);
    assert_eq!(seen.status, 1);
    assert!(seen.out.contains("bad.lir:5:3: LIR-5: these are not the results of the function"), "{seen:?}");
    std::fs::write(&file, "lir 1\nfn @f () {\nb0:\n  retrun\n}\n").expect("written");
    let seen = opc(&["run"], &file);
    assert!(seen.status == 2 && seen.err.contains("bad.lir:4:3: there is no operation `retrun`"), "{seen:?}");
    std::fs::remove_dir_all(file.parent().expect("its directory")).expect("removed");
}

#[cfg(target_arch = "x86_64")]
#[test]
fn assembly_becomes_part_of_programs() {
    let run = |text: &str, args: &[&str]| {
        let file = scratch("m.op", text);
        let seen = opc(args, &file);
        (seen, file)
    };
    let gone = |file: PathBuf| std::fs::remove_dir_all(file.parent().expect("its directory")).expect("removed");
    // What the assembler does not take is reported where it is written.
    let (seen, file) = run("fn main() effects [io] {\n    unsafe(\"a test\") {\n        asm(\"nop\\n frobnicate {0}\", in(reg) 1_u32);\n    }\n}\n", &["run", "--native"]);
    assert_eq!(seen.status, 2);
    assert!(seen.err.contains("the assembler does not take this: no such instruction: `frobnicate eax'") && seen.err.contains("m.op:3:9, in `m.main`"), "{seen:?}");
    let left: Vec<_> = std::fs::read_dir(file.parent().expect("its directory")).expect("readable").collect();
    assert_eq!(left.len(), 1, "files are left behind: {left:?}");
    if ways().len() == 3 {
        let seen = opc(&["run", "--release", "--backend", "llvm"], &file);
        assert!(seen.status == 2 && seen.err.contains("no such instruction: `frobnicate") && seen.err.contains("m.op:3:9, in `main`"), "{seen:?}");
    }
    gone(file);
    // A block that does not return: exit_group(7).
    let (seen, file) = run("fn stop(code: u32) effects [io] -> never {\n    unsafe(\"the system ends the process\") {\n        asm(\"syscall\", in(\"eax\") 231_u32, in(\"edi\") code, options(nomem, nostack, noreturn));\n    }\n}\n\nfn main() effects [io] {\n    stop(7);\n}\n", &["run", "--native"]);
    assert_eq!((seen.status, seen.err.as_str()), (7, ""));
    for way in ways() {
        assert_eq!(opc(&[&["run"][..], &way].concat(), &file).status, 7, "{way:?}");
    }
    let lir = opc(&["emit"], &file);
    assert!(lir.out.contains("asm \"syscall\" [\"eax\" in v1, \"edi\" in v0] nomem nostack noreturn"), "{}", lir.out);
    let text = scratch("m.lir", &lir.out);
    assert_eq!(opc(&["run"], &text).status, 7);
    gone(text);
    gone(file);
    // An object file holds the assembly too.
    let (_, file) = run("@export(\"twice\")\npub extern \"c\" fn twice(x: u32) effects [io] -> u32 {\n    var y: u32 = x;\n    unsafe(\"this adds a register to itself\") {\n        asm(\"add {0}, {0}\", inout(reg) y);\n    }\n    return y;\n}\n", &["check"]);
    let dir = file.parent().expect("its directory");
    let (object, main, program) = (dir.join("twice.o"), dir.join("main.c"), dir.join("program"));
    std::fs::write(&main, "unsigned twice(unsigned);\nint main(void) { return twice(21); }\n").expect("written");
    for way in ways() {
        assert_eq!(opc(&[&["build"][..], &way, &["--object", "-o", object.to_str().expect("UTF-8")]].concat(), &file).status, 0);
        assert!(Command::new("cc").args([&main, &object]).arg("-o").arg(&program).status().expect("cc runs").success());
        assert_eq!(Command::new(&program).status().expect("it runs").code(), Some(42), "{way:?}");
    }
    gone(file);
}

/// What LIR says about pointers and numbers is true while the programs run. An optimiser relies on it.
#[test]
fn facts_are_true() {
    let all = files("tests/run").into_iter().chain(files("tests/native"));
    for file in all.filter(|f| !f.ends_with("arithmetic.op")) {
        let tests = opc(&["test", "--native"], &file).out.lines().filter(|l| l.starts_with("test ")).count();
        let lir = opc(&["emit", "--test-facts", "--tests"], &file);
        assert!(lir.status == 0 && lir.out.contains("a fact is wrong"), "{}: {}", file.display(), lir.err);
        let text = scratch("facts.lir", &lir.out);
        let program = text.with_file_name("facts");
        let built = opc(&["build", "-o", program.to_str().expect("UTF-8")], &text);
        assert_eq!((built.status, built.err.as_str()), (0, ""), "{}", file.display());
        for i in 0..tests {
            let done = Command::new(&program).arg(i.to_string()).output().expect("it runs");
            assert!(done.status.success(), "{}, test {i}: {}", file.display(), String::from_utf8_lossy(&done.stderr));
        }
        std::fs::remove_dir_all(text.parent().expect("its directory")).expect("removed");
    }
}

/// Facts that are wrong are found out.
#[test]
fn wrong_facts_are_found() {
    let program = |params: &str, facts: &str, body: &str, call: &str| {
        format!("lir 1\ndata @d write align 16 = zero 32\nfn @f \"f\" ({params}) -> i64{facts} {{\nb0:\n{body}}}\nfn export @main c () -> i32 {{\nb0:\n  v0 = addr @d+1\n  v1 = int ptr 0\n  v2 = int i64 70\n  v3 = call @f({call})\n  v4 = int i32 0\n  return v4\n}}\n")
    };
    let plain = "  v1 = int i64 5\n  return v1\n";
    let writes = "  v1 = int i64 5\n  store i64 v1, @d+8\n  return v1\n";
    let loads = "  v1 = int i8 9\n  store i8 v1, @d\n  v2 = load i8 @d range 0..1\n  v3 = uext i64 v2\n  return v3\n";
    for (text, what) in [
        (program("v0: ptr nonnull", "", plain, "v0"), ""),
        (program("v0: ptr nonnull", "", plain, "v1"), "parameter 0 of `f` is null"),
        (program("v0: ptr align 8", "", plain, "v0"), "parameter 0 of `f` is not aligned to 8"),
        (program("v0: i64 range 3..69", "", plain, "v2"), "parameter 0 of `f` is outside of its range 3..69"),
        (program("v0: i64 range 71..90", "", plain, "v2"), "parameter 0 of `f` is outside of its range 71..90"),
        (program("v0: ptr noalias readonly bytes 8", "", plain, "v0"), ""),
        (program("v0: ptr noalias readonly bytes 8", "", writes, "v0"), "something has changed behind parameter 0 of `f`, which is only read"),
        (program("v0: ptr noalias bytes 8", "", writes, "v0"), ""),
        (program("v0: ptr", " range 6..7", plain, "v0"), "the result of `f` in `main` is outside of its range 6..7"),
        (program("v0: ptr", "", loads, "v0"), "what is loaded in `f` is outside of its range 0..1"),
    ] {
        let file = scratch("a.lir", &text);
        assert_eq!(opc(&["check"], &file).status, 0, "{text}");
        assert_eq!(opc(&["run"], &file).status, 0, "{text}");
        let tested = opc(&["emit", "--test-facts"], &file);
        std::fs::write(&file, &tested.out).expect("written");
        let seen = opc(&["run"], &file);
        let expected = if what.is_empty() { String::new() } else { format!("a fact is wrong: {what}\n") };
        assert_eq!((seen.status == 0, seen.err.as_str()), (what.is_empty(), expected.as_str()), "{text}");
        std::fs::remove_dir_all(file.parent().expect("its directory")).expect("removed");
    }
}
