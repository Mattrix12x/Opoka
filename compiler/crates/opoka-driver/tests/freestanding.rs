//! Programs that need no operating system, on two machines that QEMU emulates: a PC, and `virt` for ARM. What they
//! write to the serial port and how they end is compared with what they should.

use opoka_link::Tools;
use opoka_target::Target;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Runs programs for one kind of processor.
struct Machine {
    target: &'static str,
    emulator: &'static str,
    /// What the emulator's status is if the program ends with 0.
    fine: i32,
}

const ARM: &str = "qemu-system-aarch64 -M virt -cpu cortex-a57 -semihosting";
const PC: &str = "qemu-system-x86_64 -device isa-debug-exit,iobase=0xf4,iosize=4";
const MACHINES: [Machine; 2] = [Machine { target: "aarch64-none", emulator: ARM, fine: 0 }, Machine { target: "x86_64-none", emulator: PC, fine: 1 }];
/// The same machines, for code that leaves floats and vectors alone.
const KERNELS: [Machine; 2] = [Machine { target: "aarch64-kernel", emulator: ARM, fine: 0 }, Machine { target: "x86_64-kernel", emulator: PC, fine: 1 }];
const QUIET: &str = "-display none -monitor none -serial stdio -no-reboot -kernel";

/// The machines that can be tested here.
fn machines() -> Vec<&'static Machine> {
    there(&MACHINES)
}
fn there(all: &'static [Machine]) -> Vec<&'static Machine> {
    all.iter().filter(|m| {
        let program = m.emulator.split(' ').next().expect("a name");
        let there = Command::new(program).arg("--version").output().is_ok() && Tools::of(Target::named(m.target).expect("it is known")).is_ok();
        if !there {
            println!("{} is not tested: `{program}` or a C compiler for it is missing", m.target);
        }
        there
    }).collect()
}

fn ways() -> Vec<&'static [&'static str]> {
    let mut all: Vec<&[&str]> = vec![&[], &["--release", "--backend", "cranelift"]];
    if opoka_codegen_llvm::available().is_ok() {
        all.push(&["--release", "--backend", "llvm"]);
    }
    all
}

fn programs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/freestanding").canonicalize().expect("the repository")
}

fn opc(emulator: &str, args: &[&str]) -> (i32, String) {
    opc_with("", emulator, args)
}
/// The same with another C compiler, which brings its own assembler and linker.
fn opc_with(cc: &str, emulator: &str, args: &[&str]) -> (i32, String) {
    let done = Command::new("timeout").arg("400").arg(env!("CARGO_BIN_EXE_opc")).env("OPC_CACHE", "off").env("OPC_CC", cc).env("OPC_RUNNER", emulator).current_dir(programs()).args(args).output().expect("opc runs");
    (done.status.code().expect("a status"), String::from_utf8([done.stderr, done.stdout].concat()).expect("UTF-8"))
}

/// Runs a program on a machine in every way, with more options for the emulator and for `opc`.
fn check(m: &Machine, more: &str, options: &[&str], files: &[&str], want: &str) {
    for way in ways() {
        let seen = opc(&format!("{} {more} {QUIET}", m.emulator), &[&["run", "--target", m.target], way, options, files].concat());
        assert_eq!(seen, (m.fine, want.to_string()), "{} {way:?} {options:?} {files:?}", m.target);
    }
}

#[test]
fn a_program_says_something_and_traps() {
    for m in machines() {
        let want = "hello from nowhere\nsum 10\n253\n254\n255\ntrap: addition overflows at hello:16:9\n";
        check(m, "", &[], &["board.op", "hello.op"], want);
        // Somewhere else in memory, and with less of it for the stack.
        let at = if m.target.starts_with("x86") { "0x400000" } else { "0x41000000" };
        check(m, "", &["--at", at, "--stack", "4096"], &["board.op", "hello.op"], want);
    }
}

#[test]
fn a_program_brings_its_own_heap() {
    let want = "0 times 0 is 0\n1 times 1 is 1\n2 times 2 is 4\n3 times 3 is 9\n4 times 4 is 16\n0.3333333333333333 48611766702991209066196372490252601636 636\n\
        1024\n2048\n4096\n8192\n16384\n32768\n65536\n131072\ntrap: out of memory\n";
    for m in machines() {
        check(m, "", &[], &["board.op", "bump.op", "heap.op"], want);
    }
}

/// Formats, compression, hashes, mathematics, Unicode and maps need no operating system.
#[test]
fn the_library_works_without_a_system() {
    let want = "{\"name\":\"żaba\",\"values\":[1.0,2.5]}\nŻABA\ntrue 900\nba7816bf8f01cfea\n2.6852288201653356 2001-09-09T01:46:40Z\n[6, 14, 23]\nthe end\n";
    for m in machines() {
        check(m, "", &[], &["board.op", "bump.op", "library.op"], want);
    }
}

#[test]
fn handlers_of_interrupts_leave_everything_as_it_was() {
    for m in machines() {
        let want = "registers: right\ntwo handlers: right\nchanged on purpose: right\nwork: right\n";
        check(m, "", &[], &["board.op", "interrupts.op"], want);
        if m.target.starts_with("aarch64") {
            // The machine starts programs with the rights of a hypervisor.
            check(m, "-M virtualization=on", &[], &["board.op", "interrupts.op"], want);
        }
    }
}

/// Its own first instructions, a linker script, a text in the assembler's language, a library, and data in a
/// section of its own.
#[test]
fn a_program_has_parts_from_elsewhere() {
    let dir = std::env::temp_dir().join(format!("opc-parts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("writable");
    let library = dir.join("half.a");
    let library = library.to_str().expect("UTF-8");
    for m in machines() {
        let made = opc("", &["build", "--target", m.target, "--archive", "-o", library, "parts/half.op"]);
        assert_eq!(made, (0, String::new()), "{}", m.target);
        let arch = Target::named(m.target).expect("it is known").arch;
        let (script, twice) = (format!("parts/{arch}.ld"), format!("parts/twice.{arch}.s"));
        let files = ["board.op", "parts/parts.op", &twice, library];
        check(m, "", &["--script", &script], &files, "42 42 5 7 8 own\n");
        // The tools of LLVM take the same scripts and the same assembly as those of GNU.
        if ["clang", "ld.lld"].iter().all(|p| Command::new(p).arg("--version").output().is_ok_and(|o| o.status.success())) {
            let cc = format!("clang --target={arch}-unknown-none-elf -fuse-ld=lld");
            for (options, files, want) in [(&["--script", &script[..]][..], &files[..], "42 42 5 7 8 own\n"), (&[], &["board.op", "bump.op", "interrupts.op"], "registers: right\ntwo handlers: right\nchanged on purpose: right\nwork: right\n")] {
                let seen = opc_with(&cc, &format!("{} {QUIET}", m.emulator), &[&["run", "--target", m.target, "--native"], options, files].concat());
                assert_eq!(seen, (m.fine, want.to_string()), "{} {cc} {files:?}", m.target);
            }
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The interpreter runs tests for any machine, and checks the program for that one.
#[test]
fn single_tests_run_in_the_interpreter() {
    let dir = std::env::temp_dir().join(format!("opc-single-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("writable");
    let file = dir.join("t.op");
    std::fs::write(&file, "@cfg(os(\"none\"))\nconst WHERE: u32 = 1;\n\n@cfg(os(\"linux\"))\nconst WHERE: u32 = 2;\n\n@test\nfn nothing_is_there() {\n    assert(WHERE == 1);\n}\n").expect("writable");
    let file = file.to_str().expect("UTF-8");
    let (status, said) = opc("", &["test", "--target", "aarch64-none", file]);
    assert_eq!(status, 0, "{said}");
    assert_eq!(opc("", &["test", "--target", "x86_64-linux", file]).0, 1);
    let (status, said) = opc("", &["test", "--native", "--target", "aarch64-none", file]);
    assert!(status == 2 && said.contains("nothing on aarch64-none can run single tests"), "{said}");
    let _ = std::fs::remove_dir_all(dir);
}

/// The usual tests of the language and the library, as one program that says which test runs: its files, in a new
/// directory, and what it writes. Kernels get those whose text has nothing about floats.
fn everything(kernel: bool) -> (PathBuf, Vec<String>, String) {
    let dir = std::env::temp_dir().join(format!("opc-freestanding-{kernel}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("writable");
    let mut tests: Vec<(String, String)> = Vec::new();
    let mut files = vec!["board.op".to_string(), "bump.op".to_string()];
    let mut all: Vec<PathBuf> = std::fs::read_dir(programs().join("../run")).expect("the tests").map(|e| e.expect("readable").path()).collect();
    all.sort();
    for path in all {
        let module = path.file_stem().and_then(|s| s.to_str()).expect("a name").to_string();
        let text = std::fs::read_to_string(&path).expect("readable");
        let float = |w: &str| w.starts_with("f32") || w.starts_with("f64") || w.split_once('.').is_some_and(|(a, b)| !a.is_empty() && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()));
        if kernel && text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')).any(float) {
            continue;
        }
        tests.extend(text.split("@test\nfn ").skip(1).map(|t| (module.clone(), t.split('(').next().expect("a name").to_string())));
        let copy = dir.join(format!("{module}.op"));
        std::fs::write(&copy, text.replace("@test\nfn ", "pub fn ")).expect("writable");
        files.push(copy.to_string_lossy().into_owned());
    }
    assert!(tests.len() > if kernel { 30 } else { 100 }, "only {} tests were found", tests.len());
    let mut main = String::from("use board;\nuse bump;\nuse core.trap.TrapReport;\n\n@entry\nfn start() effects [alloc, io, trap] -> never {\n    board.be_strict();\n");
    let mut want = String::new();
    for (module, name) in &tests {
        let _ = writeln!(main, "    board.write(\"{module}.{name}\\n\");\n    {module}.{name}();");
        let _ = writeln!(want, "{module}.{name}");
    }
    main.push_str("    board.leave(0);\n}\n\n@trap_handler\nfn trapped(report: &TrapReport) effects [io] -> never {\n    board.write(report.what);\n    board.write(report.place);\n    board.leave(3);\n}\n");
    std::fs::write(dir.join("whole.op"), main).expect("writable");
    files.push(dir.join("whole.op").to_string_lossy().into_owned());
    (dir, files, want)
}

#[test]
fn everything_works_without_a_system() {
    let (dir, files, want) = everything(false);
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    for m in machines() {
        check(m, "", &[], &files, &want);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Code for a kernel does the same with general registers alone. No instruction names another one.
#[test]
fn code_for_a_kernel_leaves_floats_and_vectors_alone() {
    let (dir, files, want) = everything(true);
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let program = dir.join("program");
    for m in there(&KERNELS) {
        check(m, "", &[], &["board.op", "bump.op", "kernel.op"], "work: right\nhandler: right\nvectors: untouched\n");
        check(m, "", &[], &files, &want);
        let tools = Tools::of(Target::named(m.target).expect("it is known")).expect("they are there");
        let said = |c: &mut Command| String::from_utf8(c.output().expect("it runs").stdout).expect("UTF-8");
        let objdump = said(tools.command().arg("-print-prog-name=objdump"));
        for way in ways() {
            assert_eq!(opc("", &[&["build", "--target", m.target, "-o", program.to_str().expect("UTF-8")], way, &files[..]].concat()), (0, String::new()));
            let text = said(Command::new(objdump.trim()).args(["-d", "--no-show-raw-insn"]).arg(&program));
            assert!(text.lines().count() > 5000, "{}", text.lines().count());
            for line in text.lines() {
                // `401000: movups %xmm0,(%rax)`, or on ARM `ldr q0, [x1]`. What stands in `<..>` is the name of a place.
                let Some((_, code)) = line.split_once(":\t") else { continue };
                let code = code.split('<').next().expect("something");
                let operands = code.split_once(['\t', ' ']).map_or("", |c| c.1);
                let vector = |w: &str| ["xmm", "ymm", "zmm", "mm", "st", "v", "q", "d", "s"].iter().any(|r| w.strip_prefix(r).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())));
                let place = m.target.starts_with("aarch64") && code.trim_end() != code;
                let words = operands.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !place || w.starts_with(['v', 'q']));
                assert!(!words.into_iter().any(vector), "{} {way:?}: {line}", m.target);
            }
        }
    }
    // An object file for a module of Linux asks for what the text names, and for nothing else.
    for way in ways() {
        let object = dir.join("code.o");
        assert_eq!(opc("", &[&["build", "--target", "x86_64-kernel", "--object", "-o", object.to_str().expect("UTF-8")], way, &["linux/code.op"]].concat()), (0, String::new()));
        let asks: Vec<String> = opoka_link::missing(&[&object]).expect("an object file").into_iter().collect();
        assert_eq!(asks, ["op_alloc", "op_free", "op_print", "op_trap"], "{way:?}");
    }
    let floats = dir.join("floats.op");
    std::fs::write(&floats, "@export(\"half\")\npub extern \"c\" fn half(n: u32) effects [] -> bool {\n    let x: f64 = f64.from(n) * 0.5;\n    return x > 100.0;\n}\n").expect("writable");
    let floats = floats.to_str().expect("UTF-8");
    for m in KERNELS {
        let want = format!("opc: `floats.half` uses floats, and their registers belong to the programs that a kernel runs, so code for {} leaves them alone\n  at {floats}:3:18\n", m.target);
        assert_eq!(opc("", &["build", "--target", m.target, "--object", "-o", program.to_str().expect("UTF-8"), floats]), (2, want));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// What is missing or does not belong there is said in words.
#[test]
fn programs_without_a_system_need_a_start_and_an_end() {
    let dir = std::env::temp_dir().join(format!("opc-roles-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("writable");
    let entry = "@entry\nfn start() effects [] -> never {\n    loop {\n    }\n}\n";
    let handler = "\n@trap_handler\nfn trapped(report: &core.trap.TrapReport) effects [] -> never {\n    loop {\n    }\n}\n";
    let heap = "\nfn more() effects [alloc, trap] -> usize {\n    let v: Vec[u8] = Vec.with_capacity(3);\n    return v.capacity();\n}\n";
    let uses = entry.replace("effects []", "effects [alloc, trap]").replace("    loop {", "    let _ = more();\n    loop {");
    for (target, text, want) in [
        ("aarch64-none", handler.to_string(), "a program for aarch64-none has a function marked `@entry`, of the type `fn() -> never` (ATT-8)"),
        ("aarch64-none", entry.to_string(), "has a function marked `@trap_handler`, of the type `fn(report: &core.trap.TrapReport) effects [io] -> never` (ATT-8)"),
        ("x86_64-none", format!("{uses}{handler}{heap}"), "nothing in this program is marked `@global_allocator`, and it uses memory of `Global` (ATT-8)"),
        ("x86_64-linux", format!("{entry}{handler}"), "`@entry` is for programs without an operating system, and this one is for x86_64-linux"),
        ("x86_64-none", format!("use std.io;\n\n{entry}{handler}"), "`std` needs an operating system, and this program is for x86_64-none"),
    ] {
        let file = dir.join("p.op");
        std::fs::write(&file, text).expect("writable");
        let out = dir.join("p");
        let (status, said) = opc("", &["build", "--target", target, "-o", out.to_str().expect("UTF-8"), file.to_str().expect("UTF-8")]);
        assert!(status != 0 && said.contains(want), "{target}: {want}\n{said}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
