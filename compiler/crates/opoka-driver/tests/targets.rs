//! Programs for a machine that is named, which may be another one than this.

use opoka_target::Target;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Runs `opc` in a directory. Returns its status and what it wrote, errors first.
fn opc(dir: &Path, args: &[&str]) -> (i32, String) {
    let done = Command::new(env!("CARGO_BIN_EXE_opc")).env("OPC_CACHE", "off").current_dir(dir).args(args).output().expect("opc runs");
    (done.status.code().expect("a status"), String::from_utf8([done.stderr, done.stdout].concat()).expect("UTF-8"))
}

/// A directory of its own with some files.
fn dir(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("opc-targets-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("writable");
    for (file, text) in files {
        std::fs::write(dir.join(file), text).expect("writable");
    }
    dir
}

const WHAT: &str = r#"use std.io;

@cfg(arch("x86_64"))
const NAME: static str = "x86-64";

@cfg(arch("aarch64"))
const NAME: static str = "AArch64";

@cfg(target_feature("sse4.2"))
const HAS: static str = "with SSE 4.2";

@cfg(target_feature("lse"))
const HAS: static str = "with LSE";

@cfg(none(target_feature("sse4.2"), target_feature("lse")))
const HAS: static str = "as usual";

@cfg(all(os("linux"), pointer_width(64)))
const SYSTEM: static str = "Linux";

@cfg(any(os("macos"), os("windows")))
const SYSTEM: static str = "another system";

fn main() effects [io] {
    io.println(f"{NAME} {HAS}, {SYSTEM}");
}
"#;

/// `@cfg` chooses by the machine that a program is for, and not by the one that the compiler runs on.
#[test]
fn programs_are_for_the_machine_that_is_named() {
    let dir = dir("cfg", &[("what.op", WHAT)]);
    for (options, want) in [
        (&["--target", "x86_64-linux"][..], "x86-64 as usual, Linux\n"),
        (&["--target", "aarch64-linux"], "AArch64 as usual, Linux\n"),
        (&["--target", "x86_64-linux", "--features", "bmi1,avx"], "x86-64 with SSE 4.2, Linux\n"),
        (&["--features", "lse", "--target", "aarch64-linux"], "AArch64 with LSE, Linux\n"),
        (&["--target", "aarch64-macos"], "AArch64 as usual, another system\n"),
        (&["--target", "x86_64-windows"], "x86-64 as usual, another system\n"),
    ] {
        assert_eq!(opc(&dir, &[&["run"], options, &["what.op"]].concat()), (0, want.to_string()), "{options:?}");
    }
    let (status, said) = opc(&dir, &["run", "--target", "x86_64-windows", "--native", "what.op"]);
    assert!(status == 2 && said.contains("this compiler makes no machine code for x86_64-windows, only for x86_64-linux, aarch64-linux"), "{said}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn names_that_are_not_known_are_refused() {
    let dir = dir("names", &[("what.op", WHAT)]);
    for (options, want) in [
        (&["--target", "arm"][..], "there is no target `arm`; there are x86_64-linux, aarch64-linux,"),
        (&["--target", "aarch64-linux", "--features", "avx2"], "aarch64 has no feature `avx2`; it can have lse,"),
        (&["--target", "x86_64-linux", "--features", "avx2,"], "x86_64 has no feature ``; it can have sse3,"),
    ] {
        let (status, said) = opc(&dir, &[&["check"], options, &["what.op"]].concat());
        assert!(status == 2 && said.contains(want), "{options:?}: {said}");
    }
    assert_eq!(opc(&dir, &["check", "what.op", "--target"]), (2, "opc: `--target` needs a value\n".to_string()));
    let (status, said) = opc(&dir, &["targets"]);
    assert!(status == 0 && said.lines().count() == opoka_target::TARGETS.len());
    assert!(said.lines().any(|l| l.starts_with(Target::host().name) && l.ends_with("which is this machine")), "{said}");
    let _ = std::fs::remove_dir_all(dir);
}

/// LIR says which machine it is for. Nothing else is made of it.
#[test]
fn lir_is_for_one_machine() {
    let dir = dir("lir", &[("f.op", "@export(\"twice\")\nextern \"c\" fn twice(x: i32) -> i32 {\n    return x.wrapping_add(x);\n}\n")]);
    for (target, features, machine) in [("x86_64-linux", "sse3,ssse3", 62), ("aarch64-linux", "lse", 183)] {
        let (status, text) = opc(&dir, &["emit", "--object", "--target", target, "--features", features, "f.op"]);
        assert!(status == 0 && text.starts_with(&format!("lir 1\ntarget \"{target}\" with \"{features}\"\n")), "{text}");
        std::fs::write(dir.join("f.lir"), &text).expect("writable");
        for backend in [&["--backend", "cranelift"][..], &["--backend", "llvm"]] {
            if backend[1] == "llvm" && opoka_codegen_llvm::available().is_err() {
                continue;
            }
            assert_eq!(opc(&dir, &[&["build"], backend, &["--object", "-o", "f.o", "f.lir"]].concat()), (0, String::new()));
            // Two bytes of the header of an ELF file say what processor it is for.
            assert_eq!(std::fs::read(dir.join("f.o")).expect("made")[18..20], [machine, 0], "{target} {backend:?}");
        }
        let (status, said) = opc(&dir, &["check", "--target", target, "f.lir"]);
        assert!(status == 2 && said.contains(&format!("f.lir is for {target} with {features}, as its second line says")), "{said}");
        // A text that does not say it is for the machine that the command names.
        std::fs::write(dir.join("g.lir"), text.replacen(&format!("target \"{target}\" with \"{features}\"\n"), "", 1)).expect("writable");
        let (status, said) = opc(&dir, &["emit", "--target", target, "g.lir"]);
        assert!(status == 0 && said.starts_with(&format!("lir 1\ntarget \"{target}\"\n")), "{said}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
